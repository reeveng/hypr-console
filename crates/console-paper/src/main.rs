//! Run the background layer or send one request to the session's renderer.

mod decoder;
mod display;
mod picture;
mod play;

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use console_concurrency::{Failed, HostWorkers, Workers};
use console_core_filesystem_contract::NonblockingFiles;
use console_core_iteration::{Step, iterate};
use console_core_state_machine::Machine;
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system_linux::files::LocalFileDescriptors;
use console_operating_system_linux::{Effect, run_shared};
use console_paper::{LocalWallpaper, Motion, Request, Socket, WallpaperServices};
use console_readiness::{LocalServiceManager, ServiceManager};
use console_waiting::clock::SystemMonotonicClock;
use console_wayland::memory::{LocalSharedMemory, SharedMemory};
use console_wayland::{Connections, LocalWayland};

use decoder::Decoder;
use display::Wall;
use picture::Drawing;
use play::{Decoded, Event, Paper, State};

enum Command {
  Serve([u8; 3]),
  Ask(Request),
}

fn main() -> ExitCode {
  let words: Vec<OsString> = std::env::args_os().skip(1).collect();

  match command(&words).and_then(run) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("console-paper: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn command(words: &[OsString]) -> io::Result<Command> {
  let verb = words.first().and_then(|word| word.to_str());

  match (verb, words.get(1..)) {
    (Some("query"), Some([])) => Ok(Command::Ask(Request::Query)),
    (Some("quit"), Some([])) => Ok(Command::Ask(Request::Quit)),
    (Some("serve"), Some([color])) => parse_color(color).map(Command::Serve),
    (Some("clear"), Some([color])) => {
      parse_color(color).map(|rgb| Command::Ask(Request::Clear(rgb)))
    }
    (Some("img"), Some([path])) => {
      let full = std::path::absolute(PathBuf::from(path))?;
      Ok(Command::Ask(Request::Show(full, Motion::Play)))
    }
    _ => Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "usage: console-paper serve RRGGBB | img FILE.webp | clear RRGGBB | query | quit",
    )),
  }
}

fn parse_color(color: &std::ffi::OsStr) -> io::Result<[u8; 3]> {
  let checked_value = color
    .to_str()
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected an RGB color"))?;
  console_paper::color(checked_value)
}

fn run(command: Command) -> io::Result<()> {
  match command {
    Command::Ask(request) => {
      let reply = LocalWallpaper::run(console_paper::ask(&request))?;
      io::stdout().lock().write_all(reply.as_bytes())
    }
    Command::Serve(color) => {
      let Ok(wallpaper) = LocalWallpaper::new();
      let host = RenderHost {
        wayland: LocalWayland,
        workers: HostWorkers,
        manager: LocalServiceManager,
        memory: LocalSharedMemory,
        clock: SystemMonotonicClock,
      };

      render(color, LocalFileDescriptors).run(&mut (wallpaper, host))
    }
  }
}

struct RenderHost<Wayland, Executor, Manager, Memory, Time> {
  wayland: Wayland,
  workers: Executor,
  manager: Manager,
  memory: Memory,
  clock: Time,
}

#[must_use = "this effect does nothing until it is run"]
fn render<Transport, Wayland, Executor, Manager, Memory, Time>(
  color: [u8; 3],
  files: impl NonblockingFiles + Send + 'static,
) -> impl Effect<
  (),
  io::Error,
  (
    Transport,
    RenderHost<Wayland, Executor, Manager, Memory, Time>,
  ),
>
where
  Transport: WallpaperServices,
  Wayland: Connections,
  Executor: Workers<StartError = io::Error>,
  Manager: ServiceManager,
  Memory: SharedMemory,
  Time: MonotonicClock<Instant = Instant>,
{
  move |services: &mut (
    Transport,
    RenderHost<Wayland, Executor, Manager, Memory, Time>,
  )| {
    let (_, host) = services;
    let wall = Wall::open().run(&mut host.wayland)?;

    Socket::scoped::<Transport, RenderHost<Wayland, Executor, Manager, Memory, Time>>(
      move |transport, rendering, socket| {
        let decoder =
          Decoder::start(files).run(&mut (transport.sockets(), &mut rendering.workers))?;
        let Ok(drawing) = Drawing::new(color);
        let Ok(initial) = Paper::initial_transition(&(), None);
        let mut desktop = Desktop {
          wall,
          socket,
          decoder,
          drawing,
          state: Some(initial.state),
          clock: &rendering.clock,
          memory: &mut rendering.memory,
        };
        let served = match console_readiness::ready().run(&mut rendering.manager) {
          Ok(()) => desktop.serve(),
          Err(fault) => Err(fault),
        };

        match desktop.decoder.close().run(&mut rendering.workers) {
          Ok(()) => {}
          Err(Failed) => console_core_logging::warn!("wallpaper decoder panicked"),
        }

        served
      },
    )
    .run(services)
  }
}

struct Desktop<'host, Time, Memory> {
  wall: Wall,
  socket: &'host Socket,
  decoder: Decoder,
  drawing: Drawing,
  state: Option<State<SocketAddr>>,
  clock: &'host Time,
  memory: &'host mut Memory,
}

enum Turn {
  Next,
  Stop,
  Report(Event<SocketAddr>),
}

enum Running {
  Wait,
  Stop,
}

impl<Time: MonotonicClock<Instant = Instant>, Memory: SharedMemory> Desktop<'_, Time, Memory> {
  fn serve(&mut self) -> io::Result<()> {
    match iterate(self, |desktop| {
      Ok(match desktop.turn() {
        Ok(Running::Wait) => Step::Again(desktop),
        Ok(Running::Stop) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    }) {
      Ok(result) => result,
      Err(fault) => Err(io::Error::other(fault)),
    }
  }

  fn turn(&mut self) -> io::Result<Running> {
    let received = run_shared(Socket::receive(), self.socket)?;

    match received {
      Some((peer, request)) => {
        let handling = self.respond(Event::Command(peer, request))?;

        match handling {
          Turn::Stop => return Ok(Running::Stop),
          Turn::Next | Turn::Report(_) => {}
        }
      }
      None => {}
    }

    let loaded = Decoder::receive().run(&mut self.decoder)?;

    match loaded {
      Some(decoded) => {
        let handling = self.respond(Event::Decoded(decoded))?;

        match handling {
          Turn::Stop => return Ok(Running::Stop),
          Turn::Next | Turn::Report(_) => {}
        }
      }
      None => {}
    }

    let Ok(display) = self.wall.observe(&self.drawing);
    let Ok(woke) = run_shared(monotonic_time(), self.clock);
    let handling = self.respond(Event::Woke(woke, display))?;

    match handling {
      Turn::Stop => return Ok(Running::Stop),
      Turn::Next | Turn::Report(_) => {}
    }

    let Ok(availability) = self.wall.observe(&self.drawing);
    let Ok(sample) = run_shared(monotonic_time(), self.clock);
    let state = self
      .state
      .as_ref()
      .ok_or_else(|| io::Error::other("wallpaper state is already in use"))?;
    let Ok(wait) = state.wait(availability, sample);
    let Ok(decoded) = self.decoder.descriptor();
    self.wall.wait(&[self.socket.as_fd(), decoded], wait)?;
    Ok(Running::Wait)
  }

  fn respond(&mut self, event: Event<SocketAddr>) -> io::Result<Turn> {
    let mut next = event;

    for _ in 0..3 {
      let state = self
        .state
        .take()
        .ok_or_else(|| io::Error::other("wallpaper state is already in use"))?;
      let Ok(step) = Paper::transition(state, next);
      self.state = Some(step.state);
      let mut report = None;

      for action in step.effects {
        let result = self.effect(action)?;

        match result {
          Turn::Next => {}
          Turn::Stop => return Ok(Turn::Stop),
          Turn::Report(event_2) => report = Some(event_2),
        }
      }

      match report {
        Some(event_3) => next = event_3,
        None => return Ok(Turn::Next),
      }
    }

    Err(io::Error::other("wallpaper effect did not settle"))
  }

  fn effect(&mut self, effect: play::Effect<SocketAddr>) -> io::Result<Turn> {
    match effect {
      play::Effect::Decode(ticket, path, motion) => {
        let Ok(input) = self.drawing.decoding(path, motion);

        match Decoder::schedule(ticket, input).run(&mut self.decoder) {
          Ok(()) => {}
          Err(fault) => {
            return Ok(Turn::Report(Event::Decoded(Decoded {
              ticket,
              result: Err(fault),
            })));
          }
        }
      }
      play::Effect::Install(peer, prepared) => {
        let Ok(activation) = self.drawing.install(prepared);
        let Ok(sample) = run_shared(monotonic_time(), self.clock);

        return Ok(Turn::Report(Event::Activated(peer, activation, sample)));
      }
      play::Effect::Cancel => {
        let Ok(()) = Decoder::cancel().run(&mut self.decoder);
      }
      play::Effect::Clear(color) => {
        let Ok(()) = self.drawing.clear(color);
      }
      play::Effect::Present => self.wall.present(&self.drawing, self.memory)?,
      play::Effect::Advance => {
        let Ok(timing) = self.drawing.advance();
        let Ok(sample) = run_shared(monotonic_time(), self.clock);
        return Ok(Turn::Report(Event::Advanced(timing, sample)));
      }
      play::Effect::ReadStatus(peer) => {
        let Ok(status) = self.wall.status();
        let Ok(()) = run_shared(Socket::reply(&peer, Ok(&status)), self.socket);
      }
      play::Effect::Reply(peer, Ok(())) => {
        let Ok(()) = run_shared(Socket::reply(&peer, Ok("")), self.socket);
      }
      play::Effect::Reply(peer, Err(fault)) => {
        let Ok(()) = run_shared(Socket::reply(&peer, Err(&fault.to_string())), self.socket);
      }
      play::Effect::Stop => return Ok(Turn::Stop),
    }

    Ok(Turn::Next)
  }
}
