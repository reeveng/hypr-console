//! Feed the bar's battery samples and child exits to `console_core_battery::watch`.
//! The protection command runs separately so its countdown never blocks the bar.

use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::process::Stdio;

use console_core_battery::watch::{Completion, Request, Watch, Work};
use console_core_battery::{Action, Cable, Charge, Levels};
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, portable::Effect};
use console_notifications_client::saying::StatePath;
use console_program_lifetime::{Detached, LocalChildren, let_go};

pub const SAID: &str = "battery-said";

pub const DOES: &str = "console-battery";

const NEAR_EMPTY: i32 = 5;
const QUICK_POLL: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Watching {
  state: Watch,
  doing: Option<Detached>,
  reading: Charge,
}

impl Watching {
  #[must_use = "this effect does nothing until it is run"]
  pub fn record(reading: Charge, levels: Levels) -> impl Effect<(), Never, Self> {
    move |watch: &mut Self| watch.record_with(reading, levels)
  }

  fn record_with(&mut self, reading: Charge, levels: Levels) -> Result<(), Never> {
    let Ok(completed) = self.reap();
    self.reading = reading;
    let kept = reading.percent.map(|_| {
      let Ok(kept) = console_device_locations::LocalPlaces::run(StatePath::new(SAID));
      kept
    });
    let read = kept.as_ref().and_then(|path| {
      let Ok(read) = console_operating_system_atomic_writes::LocalFiles::run(path.read());
      read
    });
    let request = Request::Reading(reading, levels, read, completed);
    let Ok(work) = self.state.observe(request);
    let effect = match work {
      Some(Work::Start(action)) => {
        let Ok(reply) = self.launch(action);
        let Ok(next) = self.state.observe(reply);
        next
      }
      other @ (None | Some(Work::Remember(_))) => other,
    };

    match (effect, kept) {
      (Some(Work::Remember(number)), Some(path)) => {
        console_operating_system_atomic_writes::LocalFiles::run(path.write(number))
      }
      _ => Ok(()),
    }
  }

  pub fn quick_poll(&self) -> Result<Option<Duration>, Never> {
    let Ok(cable) = self.reading.filling.cable();

    Ok(match cable {
      Cable::Connected => None,
      Cable::Disconnected => self
        .reading
        .percent
        .reject(|percent| *percent > NEAR_EMPTY)
        .map(|_| QUICK_POLL),
    })
  }

  fn launch(&mut self, action: Action) -> Result<Request, Never> {
    let Ok(started) = run(action);
    Ok(match started {
      Some(child) => {
        self.doing = Some(child);
        Request::Started
      }
      None => Request::Failed,
    })
  }

  fn reap(&mut self) -> Result<Completion, Never> {
    let mut child = match self.doing.take() {
      Some(child) => child,
      None => return Ok(Completion::Ended),
    };

    match LocalChildren::run(child.try_wait()) {
      Ok(None) => {
        self.doing = Some(child);
        Ok(Completion::Pending)
      }
      Ok(Some(status)) => completion(status.code()),
      Err(_unavailable) => self.collect_after_error(child),
    }
  }

  fn collect_after_error(&self, mut child: Detached) -> Result<Completion, Never> {
    match self.state {
      Watch::Running(Action::Emergency) => {}
      Watch::Idle | Watch::Starting(_) | Watch::Running(Action::Configured(_)) => {
        return Ok(Completion::Ended);
      }
    }

    match LocalChildren::run(child.wait()) {
      Ok(status) => completion(status.code()),
      Err(fault) => {
        console_core_logging::warn!("could not collect the emergency battery action: {fault}");
        Ok(Completion::Ended)
      }
    }
  }
}

fn completion(code: Option<i32>) -> Result<Completion, Never> {
  Ok(match code {
    Some(0) => Completion::Succeeded,
    Some(_) | None => Completion::Ended,
  })
}

fn run(action: Action) -> Result<Option<Detached>, Never> {
  let word = action.word()?;
  let Ok(mut starting) = console_device_external_programs::command_for(DOES);

  starting
    .arg(word)
    .stdout(Stdio::null())
    .stderr(Stdio::null());

  Ok(
    match console_program_lifetime::Effect::run(let_go(), &mut starting) {
      Ok(child) => Some(child),
      Err(fault) => {
        console_core_logging::warn!("{DOES} would not start for {word}: {fault}");
        None
      }
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_emergency_canceled_by_the_command_can_be_retried() {
    let Ok(charge) = Charge::of("1 unplugged Discharging");
    let retry = (
      Watch::Starting(Action::Emergency),
      Some(Work::Start(Action::Emergency)),
    );
    let saved = (Watch::Idle, Some(Work::Remember(4)));

    for (code, expected) in [
      (Some(0), saved),
      (Some(3), retry),
      (Some(1), retry),
      (None, retry),
    ] {
      let mut watch = Watch::Running(Action::Emergency);
      let Ok(exit) = completion(code);
      let request = Request::Reading(charge, Levels::default(), None, exit);
      let Ok(work) = watch.observe(request);
      assert_eq!((watch, work), expected, "{code:?}");
    }
  }

  #[test]
  fn a_machine_with_no_battery_is_left_alone() {
    let mut watching = Watching::default();
    let Ok(()) = Watching::record(Charge::default(), Levels::default()).run(&mut watching);
    assert!(watching.doing.is_none());
  }

  #[test]
  fn every_step_is_asked_for_by_its_own_word() {
    for step in console_core_battery::EVERY {
      let Ok(word) = Action::Configured(step).word();

      assert!(!word.is_empty());
    }

    assert_eq!(Action::Emergency.word(), Ok("emergency"));
    assert_eq!(DOES, "console-battery");
  }

  #[test]
  fn only_an_unplugged_battery_near_empty_is_polled_faster() {
    for (said, expected) in [
      ("", None),
      ("6 unplugged Discharging", None),
      ("5 unplugged Discharging", Some(QUICK_POLL)),
      ("1 plugged Not charging", None),
    ] {
      let Ok(reading) = Charge::of(said);
      let watching = Watching {
        reading,
        ..Watching::default()
      };

      assert_eq!(watching.quick_poll(), Ok(expected));
    }
  }
}
