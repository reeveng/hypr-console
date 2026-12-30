//! The bar samples before dispatch. The command samples again at startup,
//! throughout the countdown and before each stop attempt.
//!
//! | Reading | Configured protection | Emergency request | During countdown or configured stop | During emergency stop |
//! | --- | --- | --- | --- | --- |
//! | Connected | Countdown if known | Cancel | Cancel | Cancel |
//! | Unplugged at 1% or less | Immediate | Immediate | Escalate | Continue |
//! | Unplugged above 1% | Countdown | Cancel | Continue | Continue |
//! | Unplugged, unknown charge | Unavailable | Cancel | Continue | Continue |
//!
//! Explicit low and lower requests only warn and require a percentage.
//! A cable cancels a stop even when the percentage cannot be read.

use crate::{Action, Cable, Charge, EMERGENCY_PERCENT, Never, Step};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Condition {
  Connected,
  Unplugged,
  Emergency(i32),
}

impl Charge {
  pub(super) fn condition(self) -> Result<Condition, Never> {
    let Ok(cable) = self.filling.cable();
    Ok(match (cable, self.percent) {
      (Cable::Connected, _) => Condition::Connected,
      (Cable::Disconnected, Some(percent @ ..=EMERGENCY_PERCENT)) => {
        Condition::Emergency(percent)
      }
      (Cable::Disconnected, Some(_) | None) => Condition::Unplugged,
    })
  }

  pub fn emergency(self) -> Result<Option<i32>, Never> {
    let Ok(condition) = self.condition();
    Ok(match condition {
      Condition::Emergency(percent) => Some(percent),
      Condition::Connected | Condition::Unplugged => None,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Response {
  Unavailable,
  Canceled,
  Warn(Step, i32),
  Stop(Safeguard, i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Safeguard {
  Countdown,
  Immediate,
}

impl Action {
  pub fn response(self, reading: Charge) -> Result<Response, Never> {
    use Action::{Configured, Emergency};
    use Step::{Low, Lower, Protect};

    let Ok(critical) = reading.emergency();
    Ok(match (self, critical, reading.percent) {
      (Configured(Protect) | Emergency, Some(percent), _) => {
        Response::Stop(Safeguard::Immediate, percent)
      }
      (Emergency, None, _) => Response::Canceled,
      (Configured(Protect), None, Some(percent)) => Response::Stop(Safeguard::Countdown, percent),
      (Configured(step @ (Low | Lower)), _, Some(percent)) => Response::Warn(step, percent),
      (Configured(_), _, None) => Response::Unavailable,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interruption {
  PluggedIn(Option<i32>),
  Escalate(i32),
}

impl Safeguard {
  pub fn action(self) -> Result<Action, Never> {
    Ok(match self {
      Self::Countdown => Action::Configured(Step::Protect),
      Self::Immediate => Action::Emergency,
    })
  }

  pub fn recheck(self, reading: Charge) -> Result<Option<Interruption>, Never> {
    let Ok(condition) = reading.condition();
    Ok(match (self, condition) {
      (_, Condition::Connected) => Some(Interruption::PluggedIn(reading.percent)),
      (Self::Countdown, Condition::Emergency(percent)) => Some(Interruption::Escalate(percent)),
      (_, Condition::Unplugged) | (Self::Immediate, Condition::Emergency(_)) => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::watch::{Completion, Request, Watch, Work};
  use crate::{Filling, Levels};
  use console_core_iteration::RejectSome;
  use console_core_state_machine::SingleEffectMachine;

  fn readings() -> Result<impl Iterator<Item = Charge>, Never> {
    Ok(
      [Filling::No, Filling::Charged, Filling::Yes]
        .into_iter()
        .flat_map(|filling| {
          (0..=100)
            .map(Some)
            .chain([None, Some(i32::MIN), Some(i32::MAX)])
            .map(move |percent| Charge { percent, filling })
        }),
    )
  }

  #[test]
  fn each_command_and_fresh_reading_authorize_exactly_one_response() {
    let Ok(actions) = Action::variants();

    for action in actions {
      let Ok(samples) = readings();

      for reading in samples {
        let Ok(response) = action.response(reading);
        let expected = match (reading.percent, action) {
          (Some(percent), _) => {
            let Ok(allowed) = known_responses(action, reading.filling, percent);
            let mut matching = allowed.into_iter().flatten();
            let chosen = matching.next();
            assert_eq!(matching.next(), None, "{action:?} {reading:?}");
            chosen
          }
          (None, Action::Emergency) => Some(Response::Canceled),
          (None, Action::Configured(_)) => Some(Response::Unavailable),
        };
        assert_eq!(expected, Some(response), "{action:?} {reading:?}");
      }
    }
  }

  fn known_responses(
    action: Action,
    filling: Filling,
    percent: i32,
  ) -> Result<[Option<Response>; 5], Never> {
    use Action::{Configured, Emergency};
    use Response::{Canceled, Stop, Warn};
    use Safeguard::{Countdown, Immediate};
    use Step::{Low, Lower, Protect};

    let critical = matches!((filling, percent), (Filling::No, ..=1));

    Ok([
      (matches!((action, critical), (Emergency, false))).then_some(Canceled),
      (action == Configured(Low)).then_some(Warn(Low, percent)),
      (action == Configured(Lower)).then_some(Warn(Lower, percent)),
      (matches!((action, critical), (Configured(Protect), false)))
        .then_some(Stop(Countdown, percent)),
      (matches!((action, critical), (Configured(Protect) | Emergency, true)))
        .then_some(Stop(Immediate, percent)),
    ])
  }

  #[test]
  fn only_reconnection_or_a_new_emergency_interrupts_an_attempt() {
    use Interruption::{Escalate, PluggedIn};
    use Safeguard::{Countdown, Immediate};

    let Ok(samples) = readings();

    for reading in samples {
      let connected = reading.filling != Filling::No;
      let emergency = reading.percent.reject(|_| connected).reject(|p| *p > 1);
      assert_eq!(reading.emergency(), Ok(emergency));

      let cancel = connected.then_some(PluggedIn(reading.percent));
      let escalate = emergency.map(Escalate);
      assert!(!matches!((&cancel, &escalate), (Some(_), Some(_))));
      assert_eq!(
        Countdown.recheck(reading),
        Ok(cancel.or(escalate)),
        "{reading:?}"
      );
      assert_eq!(Immediate.recheck(reading), Ok(cancel), "{reading:?}");
    }
  }

  #[test]
  fn dispatch_and_startup_agree_when_the_reading_has_not_changed() {
    let disabled = Levels {
      low: 0,
      lower: 0,
      protect: 0,
    };
    let tied = Levels {
      low: 10,
      lower: 10,
      protect: 10,
    };

    for levels in [Levels::default(), disabled, tied] {
      let Ok(samples) = readings();

      for reading in samples {
        let Ok(expected) = permitted(levels, reading);
        let request = Request::Reading(reading, levels, Some(0), Completion::Ended);
        let Ok(turn) = Watch::handle(Watch::Idle, request);
        let state = expected.map_or(Watch::Idle, Watch::Starting);
        assert_eq!(turn.state, state, "{levels:?} {reading:?}");
        assert_eq!(
          turn.effect,
          expected.map(Work::Start),
          "{levels:?} {reading:?}"
        );

        for action in expected.into_iter() {
          let Ok(response) = action.response(reading);
          let Ok(actual) = announced(response);
          assert_eq!(actual, reading.percent.map(|p| (action, p)));
        }
      }
    }
  }

  fn announced(response: Response) -> Result<Option<(Action, i32)>, Never> {
    Ok(match response {
      Response::Warn(step, left) => Some((Action::Configured(step), left)),
      Response::Stop(mode, left) => {
        let Ok(action) = mode.action();
        Some((action, left))
      }
      Response::Canceled | Response::Unavailable => None,
    })
  }

  fn permitted(levels: Levels, reading: Charge) -> Result<Option<Action>, Never> {
    let percent = match (reading.filling, reading.percent) {
      (Filling::No, Some(percent)) => percent,
      (Filling::Charged | Filling::Yes, _) | (Filling::No, None) => return Ok(None),
    };
    let rules = [
      (percent <= 1, Action::Emergency),
      (
        (2..=levels.protect).contains(&percent),
        Action::Configured(Step::Protect),
      ),
      (
        matches!(
          (percent, percent > levels.protect, percent <= levels.lower),
          (2.., true, true)
        ),
        Action::Configured(Step::Lower),
      ),
      (
        matches!(
          (percent, percent > levels.lower, percent <= levels.low),
          (2.., true, true)
        ),
        Action::Configured(Step::Low),
      ),
    ];
    let mut matching = rules
      .into_iter()
      .flat_map(|(applies, action)| applies.then_some(action));
    let chosen = matching.next();
    assert_eq!(matching.next(), None, "{levels:?} {reading:?}");
    Ok(chosen)
  }
}
