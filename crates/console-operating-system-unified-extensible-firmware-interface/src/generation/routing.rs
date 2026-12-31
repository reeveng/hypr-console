//! Poll hotplug before checking the seat. The first owner to consume an
//! input finishes this turn. Pending keyboard and tablet input goes straight
//! to the focused application. Only an unclaimed idle turn runs the worker.

use console_core_state_machine::{Never, portable::Effect};

use console_operating_system_consoleos::input::Turn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
  Display,
  Seat,
  Playback,
  Panels,
  Worker,
}

pub(super) trait Desktop {
  type Action;

  fn intercept(&mut self, stage: Stage, turn: &Turn) -> Result<Option<Self::Action>, Never>;

  fn deliver(&mut self, turn: Turn) -> Result<Self::Action, Never>;
}

#[must_use = "run on the session that owns these input handlers"]
pub(super) fn dispatch<Provider: Desktop>(
  turn: Turn,
) -> impl Effect<Provider::Action, Never, Provider> {
  use Stage::{Display, Panels, Playback, Seat, Worker};

  move |session: &mut Provider| {
    let stages = match &turn {
      Turn::Key { .. } | Turn::Tap(_) => [Display, Seat, Playback, Panels].as_slice(),
      Turn::Idle => &[Display, Seat, Playback, Panels, Worker],
    };

    for &stage in stages {
      let Ok(action) = session.intercept(stage, &turn);

      match action {
        Some(handled) => return Ok(handled),
        None => {}
      }
    }

    session.deliver(turn)
  }
}

/// Idle turns already visit Worker. After four consecutive interactive frames
/// with local work, lend one short APIC slice after publishing the fourth.
#[derive(Default)]
pub(super) enum Progress {
  #[default]
  Fresh,
  First,
  Second,
  Third,
}

impl Progress {
  pub(super) fn after_frame(&mut self, local_work: Option<()>) -> Result<Option<()>, Never> {
    let (next, slice) = match (&*self, local_work) {
      (_, None) => (Self::Fresh, None),
      (Self::Fresh, Some(())) => (Self::First, None),
      (Self::First, Some(())) => (Self::Second, None),
      (Self::Second, Some(())) => (Self::Third, None),
      (Self::Third, Some(())) => (Self::Fresh, Some(())),
    };
    *self = next;
    Ok(slice)
  }
}
