//! Run the background layer or send one request to the session's renderer.

mod decoder;
mod display;
mod picture;
mod play;
mod unix;

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use console_operating_system_waiting::clock::Instant;

use console_operating_system_workers::{Failed, HostWorkers, Workers};
use console_core_filesystem_contract::NonblockingFiles;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::MultiEffectMachine;
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system::files::LocalFileDescriptors;
use console_operating_system::wayland::memory::{LocalSharedMemory, SharedMemory};
use console_operating_system::wayland::{Connections, LocalWayland};
use console_operating_system::{Effect, run_shared};
use console_wallpaper_client::{LocalWallpaper, Motion, Request};
use console_operating_system::systemd::readiness::{LocalServiceManager, ServiceManager};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use unix::{Listener, LocalListener, Socket};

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
  match words {
    [verb] => command_without_argument(verb.to_str()),
    [verb, argument] => command_with_argument(verb.to_str(), argument),
    _ => usage(),
  }
}

fn command_without_argument(verb: Option<&str>) -> io::Result<Command> {
  match verb {
    Some("query") => Ok(Command::Ask(Request::Query)),
    Some("quit") => Ok(Command::Ask(Request::Quit)),
    Some(_) | None => usage(),
  }
}

fn usage() -> io::Result<Command> {
  Err(io::Error::new(
    io::ErrorKind::InvalidInput,
    "usage: console-paper serve RRGGBB | img FILE.webp | clear RRGGBB | query | quit",
  ))
}

fn served(color: &std::ffi::OsStr) -> io::Result<Command> {
  let rgb = parse_color(color)?;
  let Ok(night) = worn_night(rgb);

  Ok(Command::Serve(night))
}

fn command_with_argument(verb: Option<&str>, argument: &std::ffi::OsStr) -> io::Result<Command> {
  match verb {
    Some("serve") => served(argument),
    Some("clear") => parse_color(argument).map(|rgb| Command::Ask(Request::Clear(rgb))),
    Some("img") => show_image(argument),
    Some(_) | None => usage(),
  }
}

fn show_image(path: &std::ffi::OsStr) -> io::Result<Command> {
  let full = std::path::absolute(PathBuf::from(path))?;

  Ok(Command::Ask(Request::Show(full, Motion::Play)))
}

fn worn_night(argv: [u8; 3]) -> Result<[u8; 3], Never> {
  match console_operating_system_palette::LocalPalette::run(console_device_palette::current()) {
    Ok(wearing) => {
      let Ok(code) = console_core_color::hexcode(wearing.night);

      match console_wallpaper_client::color(&code) {
        Ok(color) => Ok(color),
        Err(_invalid) => Ok(argv),
      }
    }
    Err(_unread) => Ok(argv),
  }
}

fn parse_color(color: &std::ffi::OsStr) -> io::Result<[u8; 3]> {
  let checked_value = color
    .to_str()
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected an RGB color"))?;
  console_wallpaper_client::color(checked_value)
}

fn run(command: Command) -> io::Result<()> {
  match command {
    Command::Ask(request) => {
      let reply = LocalWallpaper::run(console_wallpaper_client::ask(&request))?;
      io::stdout().lock().write_all(reply.as_bytes())
    }
    Command::Serve(color) => {
      let host = RenderHost {
        wayland: LocalWayland,
        workers: HostWorkers::default(),
        manager: LocalServiceManager,
        memory: LocalSharedMemory,
        clock: SystemMonotonicClock,
      };

      render(color, LocalFileDescriptors)
        .provide_with(
          LocalWallpaper::acquire().map(move |wallpaper| (LocalListener::from(wallpaper), host)),
        )
        .run(&mut ())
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
  Transport: Listener,
  Wayland: Connections,
  Executor: Workers<StartError = io::Error>,
  Manager: ServiceManager,
  Memory: SharedMemory,
  Time: MonotonicClock<Instant = Instant>,
{
  move |services: &mut (
    Transport,
    RenderHost<Wayland, Executor, Manager, Memory, Time>,
  )| { open_desktop(color, files, services) }
}

fn open_desktop<Transport, Wayland, Executor, Manager, Memory, Time>(
  color: [u8; 3],
  files: impl NonblockingFiles + Send + 'static,
  services: &mut (
    Transport,
    RenderHost<Wayland, Executor, Manager, Memory, Time>,
  ),
) -> io::Result<()>
where
  Transport: Listener,
  Wayland: Connections,
  Executor: Workers<StartError = io::Error>,
  Manager: ServiceManager,
  Memory: SharedMemory,
  Time: MonotonicClock<Instant = Instant>,
{
  let (_, host) = services;
  let wall = Wall::open().run(&mut host.wayland)?;
  let start = DesktopStart { color, files, wall };

  Socket::scoped::<Transport, RenderHost<Wayland, Executor, Manager, Memory, Time>>(
    move |transport, rendering, socket| hosted(start, transport, rendering, socket),
  )
  .run(services)
}

struct DesktopStart<Files> {
  color: [u8; 3],
  files: Files,
  wall: Wall,
}

fn hosted<Transport, Wayland, Executor, Manager, Memory, Time, Files>(
  start: DesktopStart<Files>,
  transport: &mut Transport,
  rendering: &mut RenderHost<Wayland, Executor, Manager, Memory, Time>,
  socket: &Socket,
) -> io::Result<()>
where
  Transport: Listener,
  Wayland: Connections,
  Executor: Workers<StartError = io::Error>,
  Manager: ServiceManager,
  Memory: SharedMemory,
  Time: MonotonicClock<Instant = Instant>,
  Files: NonblockingFiles + Send + 'static,
{
  let decoder =
    Decoder::start(start.files).run(&mut (transport.sockets(), &mut rendering.workers))?;
  let Ok(drawing) = Drawing::new(start.color);
  let Ok(initial) = Paper::initial_transition(&(), None);
  let mut desktop = Desktop {
    wall: start.wall,
    socket,
    decoder,
    drawing,
    state: Some(initial.state),
    clock: &rendering.clock,
    memory: &mut rendering.memory,
  };
  let served = match console_operating_system::systemd::readiness::ready().run(&mut rendering.manager) {
    Ok(()) => desktop.serve(),
    Err(fault) => Err(fault),
  };

  match desktop.decoder.close().run(&mut rendering.workers) {
    Ok(()) => {}
    Err(Failed) => console_core_logging::warn!("wallpaper decoder panicked"),
  }

  served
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

enum Continued {
  Keep,
  Stop,
}

enum Settled {
  Done(Turn),
  Again(Event<SocketAddr>),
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
    let commanded = self.commanded(received)?;

    match commanded {
      Continued::Stop => Ok(Running::Stop),
      Continued::Keep => self.after_command(),
    }
  }

  fn commanded(&mut self, received: Option<(SocketAddr, Request)>) -> io::Result<Continued> {
    match received {
      Some((peer, request)) => {
        let handling = self.respond(Event::Command(peer, request))?;

        continued(handling)
      }
      None => Ok(Continued::Keep),
    }
  }

  fn after_command(&mut self) -> io::Result<Running> {
    let loaded = Decoder::receive().run(&mut self.decoder)?;
    let decoded = self.decoded(loaded)?;

    match decoded {
      Continued::Stop => Ok(Running::Stop),
      Continued::Keep => self.after_decode(),
    }
  }

  fn decoded(&mut self, loaded: Option<Decoded>) -> io::Result<Continued> {
    match loaded {
      Some(picture) => {
        let handling = self.respond(Event::Decoded(picture))?;

        continued(handling)
      }
      None => Ok(Continued::Keep),
    }
  }

  fn after_decode(&mut self) -> io::Result<Running> {
    let Ok(display) = self.wall.observe(&self.drawing);
    let Ok(woke) = run_shared(monotonic_time(), self.clock);
    let handling = self.respond(Event::Woke(woke, display))?;
    let continued = continued(handling)?;

    match continued {
      Continued::Stop => Ok(Running::Stop),
      Continued::Keep => self.wait_for_input(),
    }
  }

  fn wait_for_input(&mut self) -> io::Result<Running> {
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
    let mut next = Some(event);

    for _ in 0..3 {
      let current = next
        .take()
        .ok_or_else(|| io::Error::other("wallpaper effect did not settle"))?;
      let settled = self.settle(current)?;

      match settled {
        Settled::Done(turn) => return Ok(turn),
        Settled::Again(event_2) => next = Some(event_2),
      }
    }

    Err(io::Error::other("wallpaper effect did not settle"))
  }

  fn settle(&mut self, event: Event<SocketAddr>) -> io::Result<Settled> {
    let state = self
      .state
      .take()
      .ok_or_else(|| io::Error::other("wallpaper state is already in use"))?;
    let Ok(step) = Paper::transition(state, event);

    self.state = Some(step.state);
    self.apply_effects(step.effects)
  }

  fn apply_effects(
    &mut self,
    effects: impl IntoIterator<Item = play::Effect<SocketAddr>>,
  ) -> io::Result<Settled> {
    let mut report = None;

    for action in effects {
      let continued = self.note_effect(action, &mut report)?;

      match continued {
        Continued::Stop => return Ok(Settled::Done(Turn::Stop)),
        Continued::Keep => {}
      }
    }

    let Ok(answer) = reported(report);

    Ok(answer)
  }

  fn note_effect(
    &mut self,
    action: play::Effect<SocketAddr>,
    report: &mut Option<Event<SocketAddr>>,
  ) -> io::Result<Continued> {
    let result = self.effect(action)?;

    match result {
      Turn::Next => Ok(Continued::Keep),
      Turn::Stop => Ok(Continued::Stop),
      Turn::Report(event_2) => {
        *report = Some(event_2);

        Ok(Continued::Keep)
      }
    }
  }

  fn effect(&mut self, effect: play::Effect<SocketAddr>) -> io::Result<Turn> {
    match effect {
      play::Effect::Decode(ticket, path, motion) => self.decode_effect(ticket, path, motion),
      play::Effect::Cancel => self.cancel_effect(),
      play::Effect::Display(action) => self.display_effect(action),
      play::Effect::Reply(peer, result) => self.reply_effect(peer, result),
      play::Effect::Stop => Ok(Turn::Stop),
    }
  }

  fn display_effect(&mut self, action: play::DisplayEffect<SocketAddr>) -> io::Result<Turn> {
    use play::DisplayEffect;

    match action {
      DisplayEffect::Install(peer, prepared) => self.install_effect(peer, prepared),
      DisplayEffect::Frame(play::Frame::Present) => self.present_effect(),
      DisplayEffect::Frame(play::Frame::Advance) => self.advance_effect(),
      DisplayEffect::Clear(color) => self.clear_effect(color),
      DisplayEffect::ReadStatus(peer) => self.status_effect(peer),
    }
  }

  fn decode_effect(
    &mut self,
    ticket: play::Ticket,
    path: PathBuf,
    motion: Motion,
  ) -> io::Result<Turn> {
    let Ok(input) = self.drawing.decoding(path, motion);

    match Decoder::schedule(ticket, input).run(&mut self.decoder) {
      Ok(()) => Ok(Turn::Next),
      Err(fault) => Ok(Turn::Report(Event::Decoded(Decoded {
        ticket,
        result: Err(fault),
      }))),
    }
  }

  fn install_effect(
    &mut self,
    peer: SocketAddr,
    prepared: picture::Prepared,
  ) -> io::Result<Turn> {
    let Ok(activation) = self.drawing.install(prepared);
    let Ok(sample) = run_shared(monotonic_time(), self.clock);

    Ok(Turn::Report(Event::Activated(peer, activation, sample)))
  }

  fn cancel_effect(&mut self) -> io::Result<Turn> {
    let Ok(()) = Decoder::cancel().run(&mut self.decoder);

    Ok(Turn::Next)
  }

  fn clear_effect(&mut self, color: [u8; 3]) -> io::Result<Turn> {
    let Ok(()) = self.drawing.clear(color);

    Ok(Turn::Next)
  }

  fn present_effect(&mut self) -> io::Result<Turn> {
    self.wall.present(&self.drawing, self.memory)?;

    Ok(Turn::Next)
  }

  fn advance_effect(&mut self) -> io::Result<Turn> {
    let Ok(timing) = self.drawing.advance();
    let Ok(sample) = run_shared(monotonic_time(), self.clock);

    Ok(Turn::Report(Event::Advanced(timing, sample)))
  }

  fn status_effect(&mut self, peer: SocketAddr) -> io::Result<Turn> {
    let Ok(status) = self.wall.status();
    let Ok(()) = run_shared(Socket::reply(&peer, Ok(&status)), self.socket);

    Ok(Turn::Next)
  }

  fn reply_effect(
    &mut self,
    peer: SocketAddr,
    result: Result<(), play::LoadFault>,
  ) -> io::Result<Turn> {
    match result {
      Ok(()) => {
        let Ok(()) = run_shared(Socket::reply(&peer, Ok("")), self.socket);
      }
      Err(fault) => {
        let Ok(()) = run_shared(Socket::reply(&peer, Err(&fault.to_string())), self.socket);
      }
    }

    Ok(Turn::Next)
  }
}

fn continued(handling: Turn) -> io::Result<Continued> {
  match handling {
    Turn::Stop => Ok(Continued::Stop),
    Turn::Next | Turn::Report(_) => Ok(Continued::Keep),
  }
}

fn reported(report: Option<Event<SocketAddr>>) -> Result<Settled, Never> {
  Ok(match report {
    Some(event) => Settled::Again(event),
    None => Settled::Done(Turn::Next),
  })
}
