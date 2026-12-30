//! Progress notifications follow presented frames. A skipped frame never advances the display.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;

#[derive(Default)]
pub(super) struct Progress {
  second: Option<u64>,
  pub skipped: u64,
}

pub(super) enum Frame {
  Shown(u64),
  Late,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Notice {
  Rows,
}

impl EffectDependencies for Notice {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Panels])
  }
}

pub(super) struct Playback;

#[doc = "Owner = Video presentation worker"]
#[doc = "Lifetime = 1 playback request"]
#[doc = "Cost = 1 notification at most per presented frame"]
#[doc = "Failure = Late frames count as skipped and do not advance the displayed position."]
#[doc = "Recovery = The next shown frame can advance the displayed second."]
#[doc = "Late events = The worker owns its progress and drops it before the next request."]
#[doc = "Authorize Initialize by playback worker -> none"]
#[doc = "Authorize Shown by frame presenter -> Rows"]
#[doc = "Authorize Late by playback clock -> none"]
impl SingleEffectMachine for Playback {
  type Input = ();
  type State = Progress;
  type Request = Frame;
  type Effect = Notice;

  fn initialize(
    _: &(),
    _: Option<Progress>,
  ) -> Result<SingleTransition<Progress, Notice>, Never> {
    Ok(SingleTransition {
      state: Progress {
        second: None,
        skipped: 0,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Progress,
    frame: Frame,
  ) -> Result<SingleTransition<Progress, Notice>, Never> {
    let effect = match frame {
      Frame::Late => {
        state.skipped = state.skipped.within_limits_add(1);
        None
      }
      Frame::Shown(second) => {
        let previous = state.second.replace(second);

        match previous.cmp(&Some(second)) {
          Ordering::Equal => None,
          Ordering::Less | Ordering::Greater => Some(Notice::Rows),
        }
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn skipped_frames_do_not_suppress_the_next_second_or_repeat_a_notice() {
    let Ok(initial) = Playback::initialize(&(), None);
    let Ok(first) = Playback::handle(initial.state, Frame::Shown(0));
    let Ok(skipped) = Playback::handle(first.state, Frame::Late);
    let Ok(same) = Playback::handle(skipped.state, Frame::Shown(0));
    let Ok(next) = Playback::handle(same.state, Frame::Shown(1));
    assert_eq!(first.effect, Some(Notice::Rows));
    assert_eq!(skipped.effect, None);
    assert_eq!(same.effect, None);
    assert_eq!(next.effect, Some(Notice::Rows));
    assert_eq!(next.state.skipped, 1);
    assert_eq!(next.state.second, Some(1));
  }
}
