//! Watching the battery, which is the one reading that moves while no one is
//! pressing anything.  udev says when a supply changed and `watch::tick` sits
//! under that as the net; the reading either of them wakes is taken here, for
//! the icon this bar draws, and it is the only reading on the machine.
//! Anything else wanting to know how full the battery is would be a second
//! program on a second clock, and two clocks reading one battery is two
//! machines' worth of opinions about when it crossed something.  So the
//! crossing is noticed here, where the reading already happens. What a crossing
//! is is `console_battery`, which can be asked without a
//! machine; what is done about one is `console-battery`, which is a program of
//! its own because the protection steps can stop the machine and a bar module is
//! not a thing that should be holding still for that.

use console_core_time::Duration;
use std::process::Stdio;

use console_battery::{Action, Cable, Charge, Levels, alert};
use console_core_never::Never;
use console_notifications::saying::StatePath;
use console_program_lifetime::{Detached, Still, let_go};

#[doc = "Uses no services."]
mod protection;
use console_core_state_machine::{SingleEffectMachine, portable::Effect};
use protection::{Completion, Protection, Request, State, Work};
pub const SAID: &str = "battery-said";

pub const DOES: &str = "console-battery";

const NEAR_EMPTY: i32 = 5;
const QUICK_POLL: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Watching {
  state: State,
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
      let Ok(kept) = console_core_places::LocalPlaces::run(StatePath::new(SAID));
      kept
    });
    let read = kept.as_ref().and_then(|path| {
      let Ok(read) = console_core_atomic_writes::LocalFiles::run(path.read());
      read
    });
    let Ok(turn) = Protection::handle(
      self.state,
      Request::Reading(reading, levels, read, completed),
    );
    self.state = turn.state;
    let effect = match turn.effect {
      Some(Work::Start(action)) => {
        let Ok(started) = run(action);
        let reply = match started {
          Some(child) => {
            self.doing = Some(child);
            Request::Started
          }
          None => Request::Failed,
        };
        let Ok(next) = Protection::handle(self.state, reply);
        self.state = next.state;
        next.effect
      }
      other @ (None | Some(Work::Remember(_))) => other,
    };

    match (effect, kept) {
      (Some(Work::Remember(number)), Some(path)) => {
        console_core_atomic_writes::LocalFiles::run(path.write(number))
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
        .filter(|percent| *percent <= NEAR_EMPTY)
        .map(|_| QUICK_POLL),
    })
  }

  fn reap(&mut self) -> Result<Completion, Never> {
    let mut child = match self.doing.take() {
      Some(child) => child,
      None => return Ok(Completion::Ended),
    };
    let Ok(still) = console_program_lifetime::LocalChildren::run(child.still());
    Ok(match (still, self.state) {
      (Still::Running, _) => {
        self.doing = Some(child);
        Completion::Pending
      }
      (Still::Ended, State::Running(Action::Emergency)) => {
        match console_program_lifetime::LocalChildren::run(child.wait()) {
          Ok(status) => match status.code() {
            Some(0) => Completion::EmergencySucceeded,
            Some(_) | None => Completion::Ended,
          },
          Err(fault) => {
            console_core_logging::warn!(
              "could not collect the emergency battery action: {fault}"
            );
            Completion::Ended
          }
        }
      }
      (Still::Ended, _) => Completion::Ended,
    })
  }
}

fn run(action: Action) -> Result<Option<Detached>, Never> {
  let word = action.word()?;
  let Ok(mut starting) = console_core_external_programs::command_for(DOES);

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
  fn a_machine_with_no_battery_is_left_alone() {
    let mut watching = Watching::default();
    let Ok(()) = Watching::record(Charge::default(), Levels::default()).run(&mut watching);
    assert!(watching.doing.is_none());
  }

  #[test]
  fn every_step_is_asked_for_by_its_own_word() {
    for step in console_battery::EVERY {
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
