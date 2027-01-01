//! Legion left, held, while Game Mode has the screen.  Everything it decides is
//! in `console_input_controller::returning`, where a second of holding a button
//! can be pressed in no time and a machine that went to sleep with a thumb on
//! it can be pressed at all. What is here is a real pad, and the pad going away
//! and coming back, which a profile switch does every time.  It is a program of
//! its own because the desktop's own daemon is not there to do it. Game Mode
//! stops `console.target` behind it, and what is left running is this, started
//! by the Game Mode session and stopped with it.  A missing pad is looked for
//! once a second and not more often, and finding one is said out loud where not
//! finding one is not: a profile switch destroys the pad and builds another, so
//! an empty moment is the ordinary state of things rather than a fault.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::process::ExitCode;

use console_core_never::Never;
use console_core_state_machine::Queued;
use console_input_controller::finding::{self, DeviceInfo};
use console_input_controller::reading::{From, path_from_environment};
use console_input_controller::returning::{Return, ReturningEvent};
use console_input_controller::turning::HUNT_SECONDS;
use console_input_event_devices::InputEvent;
use console_operating_system::input::Device;
use console_operating_system::input::{LocalInput, run_shared};
use console_operating_system::program_runtime::{Clock, Interpreter};
use console_program_contract::{Elapsed, Event, Timer};

fn main() -> ExitCode {
  use console_operating_system::Effect;

  let Ok(code) =
    console_operating_system::program_runtime::run::<Queued<Return>, Pad>("controller-game", &())
      .provide_default()
      .run(&mut ());

  code
}

#[derive(Default)]
struct Pad {
  held: Option<(String, Device)>,
  hunted: Option<Elapsed>,
}

impl Interpreter for Pad {
  type Event = ReturningEvent;
  type Effect = Never;
  type Error = Never;

  fn interpret(
    &mut self,
    acts: &Never,
    _clock: &Clock,
  ) -> Result<Vec<Event<ReturningEvent>>, Never> {
    match *acts {}
  }

  fn tick(
    &mut self,
    _timer: &Timer,
    since: Elapsed,
  ) -> Result<Vec<Event<ReturningEvent>>, Never> {
    let Ok(()) = self.find(since);

    self.drain_events(since)
  }
}

fn again() -> Result<Duration, Never> {
  Ok(Duration::from_secs_f64(HUNT_SECONDS))
}

impl Pad {
  fn find(&mut self, since: Elapsed) -> Result<(), Never> {
    let Ok(again) = again();

    let since_hunt = self
      .hunted
      .map(|was| since.within_limits_subtract(was).cmp(&again));

    match (&self.held, since_hunt) {
      (Some(_), _) | (None, Some(core::cmp::Ordering::Less)) => return Ok(()),
      (None, Some(core::cmp::Ordering::Equal | core::cmp::Ordering::Greater) | None) => {}
    }

    self.hunted = Some(since);

    let Ok(found) = find_pad();

    self.held = found;

    match &self.held {
      Some((path, _)) => eprintln!("controller-game: reading the pad at {path}"),
      None => {}
    }

    Ok(())
  }

  fn drain_events(&mut self, since: Elapsed) -> Result<Vec<Event<ReturningEvent>>, Never> {
    let (path, device) = match self.held.as_mut() {
      Some((path, device)) => (path, device),
      None => return Ok(Vec::new()),
    };

    Ok(match drain(device) {
      Ok(arrived) => arrived
        .into_iter()
        .map(|event| {
          Event::Custom(ReturningEvent::Saw {
            kind: event.kind,
            code: event.code,
            value: event.value,
            at: since,
          })
        })
        .collect(),
      Err(Closed) => {
        eprintln!("controller-game: the pad at {path} has gone");
        self.held = None;

        vec![Event::Custom(ReturningEvent::Closed)]
      }
    })
  }
}

struct Closed;

fn find_pad() -> Result<Option<(String, Device)>, Never> {
  let Ok(told) = console_device_locations::LocalPlaces::run(path_from_environment(From::Pad));

  let Ok(path) = pad_path(told);

  let path_3 = match path {
    Some(path_2) => path_2,
    None => return Ok(None),
  };
  let opened = LocalInput::run(Device::open(std::path::Path::new(&path_3))).and_then(|device| {
    run_shared(Device::nonblocking(), &device)?;
    Ok(device)
  });

  Ok(match opened {
    Ok(device) => Some((path_3, device)),
    Err(fault) => {
      eprintln!("controller-game: {path}: {fault}", path = path_3);
      None
    }
  })
}

fn pad_path(told: Option<String>) -> Result<Option<String>, Never> {
  match told {
    Some(told_2) => Ok(Some(told_2)),
    None => hunted_pad(),
  }
}

fn hunted_pad() -> Result<Option<String>, Never> {
  let Ok(devices) = LocalInput::run(Device::every());
  let every: Vec<DeviceInfo> = devices
    .iter()
    .map(|device| {
      let Ok(information) = describe(&device.path.display().to_string(), device);

      information
    })
    .collect();
  let Ok(gamepad) = finding::gamepad(&every);

  Ok(gamepad.map(|found| found.path.clone()))
}

fn describe(path: &str, device: &Device) -> Result<DeviceInfo, Never> {
  console_input_gamepad::finding::describe(path, device)
}

fn drain(device: &mut Device) -> Result<Vec<InputEvent>, Closed> {
  match console_operating_system::Effect::run(Device::read_events(), device) {
    Ok(arrived) => Ok(arrived),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
      ::core::cmp::Ordering::Equal => Ok(Vec::new()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Closed),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_hunt_is_the_daemons_own_timer() {
    let Ok(again) = again();

    assert_eq!(again, Duration::from_secs(1));
    assert_eq!(again.as_secs_f64(), HUNT_SECONDS);
  }
}
