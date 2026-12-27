//! Own the writable buffer on each controller until the kernel completes its flip.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::Duration;
use drm::control::crtc;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
  First,
  Second,
}

impl Slot {
  pub(super) const fn other(self) -> Result<Self, Never> {
    Ok(match self {
      Self::First => Self::Second,
      Self::Second => Self::First,
    })
  }
}

enum Presentation {
  Ready(Slot),
  Queued { next_writable: Slot },
}

struct Controller {
  buffer: Presentation,
  sequence: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Flip {
  pub(super) controller: crtc::Handle,
  pub(super) timestamp: Duration,
  pub(super) sequence: u64,
}

pub(super) enum Progress {
  Ready,
  Waiting,
}

#[derive(Default)]
enum Batch {
  #[default]
  Idle,
  Submitted(Vec<Flip>),
  Aborted,
}

#[derive(Default)]
pub(super) struct Presentations {
  slots: BTreeMap<u32, Controller>,
  batch: Batch,
}

impl Presentations {
  pub(super) fn add(&mut self, controller: crtc::Handle) -> Result<(), Never> {
    let _previous = self.slots.insert(
      u32::from(controller),
      Controller {
        buffer: Presentation::Ready(Slot::Second),
        sequence: None,
      },
    );

    Ok(())
  }

  pub(super) fn writable(&self, controller: crtc::Handle) -> Result<Option<Slot>, Never> {
    Ok(
      match self
        .slots
        .get(&u32::from(controller))
        .map(|display| &display.buffer)
      {
        Some(Presentation::Ready(slot)) => Some(*slot),
        Some(Presentation::Queued { .. }) | None => None,
      },
    )
  }

  pub(super) fn modeset(&mut self, controller: crtc::Handle, visible: Slot) -> Result<(), Never> {
    let Ok(next) = visible.other();
    let output = self
      .slots
      .entry(u32::from(controller))
      .or_insert(Controller {
        buffer: Presentation::Ready(next),
        sequence: None,
      });
    output.buffer = Presentation::Ready(next);

    Ok(())
  }

  pub(super) fn queued(&mut self, controller: crtc::Handle, slot: Slot) -> Result<(), Never> {
    let Ok(next) = slot.other();

    self.queue_with_next_writable(controller, next)
  }

  pub(super) fn queue_with_next_writable(
    &mut self,
    controller: crtc::Handle,
    next_writable: Slot,
  ) -> Result<(), Never> {
    let presentation = match self.slots.get_mut(&u32::from(controller)) {
      Some(presentation) => presentation,
      None => return Ok(()),
    };
    presentation.buffer = Presentation::Queued { next_writable };

    match self.batch {
      Batch::Idle | Batch::Aborted => self.batch = Batch::Submitted(Vec::new()),
      Batch::Submitted(_) => {}
    }

    Ok(())
  }

  pub(super) fn abort_batch(&mut self) -> Result<(), Never> {
    self.batch = Batch::Aborted;

    Ok(())
  }

  pub(super) fn complete(
    &mut self,
    controller: crtc::Handle,
    time: Duration,
    frame: u32,
  ) -> Result<(), Never> {
    let updated = self.slots.get_mut(&u32::from(controller));
    let presentation = match updated {
      Some(presentation) => presentation,
      None => return Ok(()),
    };
    let next = match presentation.buffer {
      Presentation::Queued { next_writable } => next_writable,
      Presentation::Ready(_) => return Ok(()),
    };
    presentation.buffer = Presentation::Ready(next);
    let sequence = match presentation.sequence {
      Some(previous) => {
        let Ok(low) = fitted::<u64, u32>(previous & u64::from(u32::MAX));

        previous.within_limits_add(u64::from(frame.wrapping_sub(low)))
      }
      None => u64::from(frame),
    };
    presentation.sequence = Some(sequence);

    match &mut self.batch {
      Batch::Submitted(completed) => completed.push(Flip {
        controller,
        timestamp: time,
        sequence,
      }),
      Batch::Idle | Batch::Aborted => {}
    }

    Ok(())
  }

  pub(super) fn take_completed(&mut self) -> Result<Option<Vec<Flip>>, Never> {
    Ok(match &mut self.batch {
      Batch::Submitted(events) => match events.as_slice() {
        [] => None,
        [_, ..] => Some(core::mem::take(events)),
      },
      Batch::Idle | Batch::Aborted => None,
    })
  }

  pub(super) fn finish_batch(&mut self) -> Result<Option<Vec<Flip>>, Never> {
    let Ok(progress) = self.progress();

    Ok(match progress {
      Progress::Ready => match core::mem::take(&mut self.batch) {
        Batch::Submitted(completed) => Some(completed),
        Batch::Idle | Batch::Aborted => None,
      },
      Progress::Waiting => None,
    })
  }

  pub(super) fn progress(&self) -> Result<Progress, Never> {
    let incomplete = self
      .slots
      .values()
      .find_map(|presentation| match presentation.buffer {
        Presentation::Queued { .. } => Some(Progress::Waiting),
        Presentation::Ready(_) => None,
      });

    Ok(match incomplete {
      Some(waiting) => waiting,
      None => Progress::Ready,
    })
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;

  #[test]
  fn fast_controller_can_present_twice_before_slow_controller() -> Result<(), &'static str> {
    let fast = drm::control::from_u32(1).ok_or("fast controller")?;
    let slow = drm::control::from_u32(2).ok_or("slow controller")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(fast);
    let Ok(()) = flips.add(slow);
    let Ok(()) = flips.queued(slow, Slot::Second);

    for (slot, sequence) in [(Slot::Second, 1), (Slot::First, 2)] {
      let Ok(()) = flips.queued(fast, slot);
      let Ok(()) = flips.complete(fast, Duration::ZERO, sequence);
      let Ok(events) = flips.take_completed();
      assert_eq!(events.as_deref().map(<[_]>::len), Some(1));
      assert_eq!(flips.writable(slow), Ok(None));
      assert_eq!(flips.take_completed(), Ok(None));
    }

    let Ok(()) = flips.complete(slow, Duration::ZERO, 1);
    let Ok(events) = flips.finish_batch();
    assert_eq!(
      events
        .and_then(|mut items| items.pop())
        .map(|item| item.controller),
      Some(slow)
    );
    Ok(())
  }

  #[test]
  fn shared_scanout_does_not_consume_a_writable_software_slot() -> Result<(), &'static str> {
    let controller = drm::control::from_u32(1).ok_or("controller needs an ID")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(controller);
    let Ok(()) = flips.queue_with_next_writable(controller, Slot::Second);
    assert_eq!(flips.writable(controller), Ok(None));

    let Ok(()) = flips.complete(controller, Duration::from_millis(1), 1);
    assert_eq!(flips.writable(controller), Ok(Some(Slot::Second)));

    let Ok(()) = flips.queued(controller, Slot::Second);
    let Ok(()) = flips.complete(controller, Duration::from_millis(2), 2);
    assert_eq!(flips.writable(controller), Ok(Some(Slot::First)));

    Ok(())
  }

  #[test]
  fn the_batch_completes_only_after_both_controllers_flip() -> Result<(), &'static str> {
    let left = drm::control::from_u32(1).ok_or("left controller needs an ID")?;
    let right = drm::control::from_u32(2).ok_or("right controller needs an ID")?;
    let other = drm::control::from_u32(3).ok_or("unused controller needs an ID")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(left);
    let Ok(()) = flips.add(right);
    let Ok(()) = flips.queued(left, Slot::Second);
    let Ok(()) = flips.queued(right, Slot::Second);
    let Ok(()) = flips.complete(other, Duration::from_millis(100), 99);
    let Ok(()) = flips.complete(right, Duration::from_millis(17), 10);
    let Ok(()) = flips.complete(right, Duration::from_millis(90), 13);

    assert_eq!(flips.writable(left), Ok(None));
    assert_eq!(flips.writable(right), Ok(Some(Slot::First)));
    assert_eq!(flips.finish_batch(), Ok(None));

    let Ok(()) = flips.complete(left, Duration::from_millis(16), 20);
    assert_eq!(flips.writable(left), Ok(Some(Slot::First)));
    assert_eq!(
      flips.finish_batch(),
      Ok(Some(vec![
        Flip {
          controller: right,
          timestamp: Duration::from_millis(17),
          sequence: 10
        },
        Flip {
          controller: left,
          timestamp: Duration::from_millis(16),
          sequence: 20
        },
      ]))
    );
    assert_eq!(flips.finish_batch(), Ok(None));

    Ok(())
  }

  #[test]
  fn an_aborted_batch_reclaims_flipped_buffers_without_reporting_a_frame()
  -> Result<(), &'static str> {
    let left = drm::control::from_u32(1).ok_or("left controller needs an ID")?;
    let right = drm::control::from_u32(2).ok_or("right controller needs an ID")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(left);
    let Ok(()) = flips.add(right);
    let Ok(()) = flips.queued(left, Slot::Second);
    let Ok(()) = flips.abort_batch();

    assert_eq!(flips.writable(left), Ok(None));
    let Ok(()) = flips.complete(left, Duration::from_millis(17), 11);
    assert_eq!(flips.writable(left), Ok(Some(Slot::First)));
    assert_eq!(flips.writable(right), Ok(Some(Slot::Second)));
    assert_eq!(flips.finish_batch(), Ok(None));

    let Ok(()) = flips.queued(left, Slot::First);
    let Ok(()) = flips.queued(right, Slot::Second);
    let Ok(()) = flips.complete(left, Duration::from_millis(20), 12);
    let Ok(()) = flips.complete(right, Duration::from_millis(21), 17);
    assert_eq!(
      flips.finish_batch(),
      Ok(Some(vec![
        Flip {
          controller: left,
          timestamp: Duration::from_millis(20),
          sequence: 12
        },
        Flip {
          controller: right,
          timestamp: Duration::from_millis(21),
          sequence: 17
        },
      ]))
    );

    Ok(())
  }

  #[test]
  fn a_wake_modeset_keeps_the_new_scanout_buffer_out_of_the_painter() -> Result<(), &'static str>
  {
    let controller = drm::control::from_u32(1).ok_or("controller needs an ID")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(controller);

    assert_eq!(flips.writable(controller), Ok(Some(Slot::Second)));
    let Ok(()) = flips.modeset(controller, Slot::Second);
    assert_eq!(flips.writable(controller), Ok(Some(Slot::First)));
    assert_eq!(flips.finish_batch(), Ok(None));

    Ok(())
  }

  #[test]
  fn an_output_retrace_counter_survives_wrap_and_power_changes() -> Result<(), &'static str> {
    let controller = drm::control::from_u32(1).ok_or("controller needs an ID")?;
    let mut flips = Presentations::default();
    let Ok(()) = flips.add(controller);
    let Ok(()) = flips.queued(controller, Slot::Second);
    let Ok(()) = flips.complete(controller, Duration::ZERO, u32::MAX);
    let Ok(_first) = flips.finish_batch();
    let Ok(()) = flips.modeset(controller, Slot::First);
    let Ok(()) = flips.queued(controller, Slot::Second);
    let Ok(()) = flips.complete(controller, Duration::from_millis(16), 1);
    assert_eq!(
      flips.finish_batch(),
      Ok(Some(vec![Flip {
        controller,
        timestamp: Duration::from_millis(16),
        sequence: u64::from(u32::MAX).within_limits_add(2),
      }]))
    );

    Ok(())
  }
}

#[cfg(kani)]
#[path = "../../proofs/kms_presentation.rs"]
mod laws;
