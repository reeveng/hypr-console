//! The half of recovery that touches the machine: every event node, the text
//! console, and systemd's own socket to say the menu is up.
//!
//! The pad is `console_input_event_devices`'s, which watches for one plugged in after
//! this started. It is waited on by a thread of its own that hands every press
//! to the runtime's loop, which is the only loop here: no timer, because
//! nothing here happens unless somebody presses something.
//!
//! Ready is said once the menu is on the screen, which is the only claim this
//! rung makes. A menu that could not be written is not said to be up, so a
//! unit that never hears it gives up on it, and the next rung down is
//! whatever its `OnFailure=` names.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::process::ExitCode;

use console_operating_system_workers::{Effect, HostWorkers, Worker, Workers};
use console_core_iteration::Step;
use console_core_never::Never;
use console_input_event_devices::presses::ButtonPress;
use console_operating_system::input::LocalInput;
use console_operating_system::input::device::INPUT;
use console_operating_system::input::devices::{Devices, Ready};
use console_operating_system::latch::{self, Latch, LocalWakeups};
use console_operating_system::program_runtime::{
  Clock, Delivery, Interpreter, Subscribed, Tell, run,
};
use console_program_contract::{Event, Exit};
use console_application_recovery::menu::{Menu, Recovery, Screen, screen};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readiness {
  Ready,
  NotYet,
}

struct Console {
  devices: Option<Devices>,
  listener: Option<Listener>,
  said: Readiness,
}

struct Listener {
  stop: File,
  worker: Worker,
}

impl Interpreter for Console {
  type Event = ButtonPress;
  type Effect = Screen;
  type Error = io::Error;

  fn interpret(
    &mut self,
    effect: &Screen,
    _clock: &Clock,
  ) -> io::Result<Vec<Event<ButtonPress>>> {
    match effect {
      Screen::Show(menu) => {
        let Ok(()) = self.show(menu);
      }
    }

    Ok(Vec::new())
  }

  fn listen(&mut self, tell: Tell<ButtonPress>) -> io::Result<Subscribed> {
    let devices = match self.devices.take() {
      Some(devices) => devices,
      None => return Ok(Subscribed::No),
    };

    let active = HostWorkers::run(listening(devices, tell))?;
    self.listener = Some(active);

    Ok(Subscribed::Yes)
  }

  fn finish(&mut self) -> io::Result<()> {
    match self.listener.take() {
      Some(Listener { stop, worker }) => {
        drop(stop);
        worker
          .join()
          .map_err(|_failed| io::Error::other("the recovery input worker panicked"))
      }
      None => Ok(()),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn listening<Dependency: Workers<StartError = io::Error>>(
  devices: Devices,
  tell: Tell<ButtonPress>,
) -> impl Effect<Listener, io::Error, Dependency> {
  move |workers: &mut Dependency| {
    let Latch { waiting, saying } = LocalWakeups::run(latch::pipe())?;
    let worker = workers.start("recovery input".to_owned(), move || {
      let Ok(()) = forward_presses(devices, waiting, &tell);
    })?;

    Ok(Listener {
      stop: saying,
      worker,
    })
  }
}

fn forward_presses(
  devices: Devices,
  stop: OwnedFd,
  tell: &Tell<ButtonPress>,
) -> Result<(), Never> {
  let _ended = console_core_iteration::iterate(devices, |mut devices_2| {
    let woke = match console_operating_system::Effect::run(
      Devices::wait(Some(stop.as_fd()), None),
      &mut devices_2,
    ) {
      Ok(woke) => woke,
      Err(why) => {
        let Ok(_delivery) = tell.end(Exit::Failure(format!("cannot wait for a press: {why}")));

        return Ok(Step::Halt(()));
      }
    };

    match woke.also {
      Ready::Yes => return Ok(Step::Halt(())),
      Ready::No => {}
    }

    let gone = woke.presses.into_iter().find_map(|press| {
      let Ok(heard) = tell.tell(press);

      match heard {
        Delivery::Yes => None,
        Delivery::Gone => Some(Delivery::Gone),
      }
    });

    Ok(match gone {
      Some(_gone) => Step::Halt(()),
      None => Step::Again(devices_2),
    })
  });

  Ok(())
}

impl Console {
  fn show(&mut self, menu: &Menu) -> Result<(), Never> {
    match draw(menu) {
      Ok(()) => {}
      Err(why) => {
        eprintln!("recovery: cannot write to the console: {why}");

        return Ok(());
      }
    }

    match self.said {
      Readiness::Ready => {}
      Readiness::NotYet => {
        let Ok(()) = self.show_not_yet();
      }
    }

    Ok(())
  }

  fn show_not_yet(&mut self) -> Result<(), Never> {
    match console_operating_system::systemd::readiness::LocalServiceManager::run(console_operating_system::systemd::readiness::ready()) {
      Ok(()) => self.said = Readiness::Ready,
      Err(why) => eprintln!("recovery: cannot tell systemd the menu is up: {why}"),
    }

    Ok(())
  }
}

fn main() -> ExitCode {
  let devices = match LocalInput::run(Devices::open()) {
    Ok(devices) => devices,
    Err(why) => {
      eprintln!("recovery: cannot watch {INPUT}: {why}");

      return ExitCode::FAILURE;
    }
  };

  let console = Console {
    devices: Some(devices),
    listener: None,
    said: Readiness::NotYet,
  };
  let Ok(ended) = run::<Recovery, Console>("recovery", &())
    .provide(console)
    .run(&mut ());

  ended
}

fn draw(menu: &Menu) -> io::Result<()> {
  let Ok(shown) = screen(menu);
  let mut console = io::stdout().lock();

  console.write_all(shown.as_bytes())?;
  console.flush()?;

  Ok(())
}
