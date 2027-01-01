//! One outstanding render per active primary card. Its slot cannot be mapped,
//! flipped or reused until the same queue observes completion. Reopening the
//! card retires the whole queue, so a late fence cannot target a new session.
use super::{
  Connector, Desktop, Duration, DurationArithmetic, Never, OutputId, RetainedScanout, Submission,
};
use console_compositor_wayland_desktop::desktop::session_lock::LockStatus;
use console_compositor_wayland_desktop::presentation::accelerated::{DisplayRenderer, Outcome};
use console_operating_system::kms::{Scanout, Slot};
use std::io;
use std::os::fd::AsFd;
use std::os::fd::BorrowedFd;

// Two producer waits of 50 ms and one 100 ms display fence.
const BUDGET: Duration = Duration::from_millis(200);

pub(super) struct Graphics {
  renderer: DisplayRenderer,
  work: Work,
}

#[derive(Default)]
enum Work<Port = Connector> {
  #[default]
  Idle,
  Fallback,
  Rendering {
    connector: Port,
    slot: Slot,
    until: Duration,
  },
}

#[derive(Debug, PartialEq, Eq)]
enum Action<Port> {
  Pending,
  Discard,
  Flip(Port, Slot),
}

impl<Port: Copy> Work<Port> {
  fn observe(
    &mut self,
    now: Duration,
    lock: LockStatus,
    result: io::Result<Outcome>,
  ) -> io::Result<Action<Port>> {
    let (port, slot, until) = match *self {
      Self::Rendering {
        connector,
        slot,
        until,
      } => (connector, slot, until),
      Self::Idle | Self::Fallback => return Ok(Action::Pending),
    };

    match result {
      Ok(Outcome::Complete) => *self = Self::Idle,
      Ok(Outcome::Refused) => {
        *self = Self::Fallback;
        return Ok(Action::Discard);
      }
      Err(fault) if fault.kind() == io::ErrorKind::WouldBlock => {
        return match now.cmp(&until) {
          std::cmp::Ordering::Less => Ok(Action::Pending),
          std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
            Err(io::Error::from(io::ErrorKind::TimedOut))
          }
        };
      }
      Err(fault) => return Err(fault),
    }

    Ok(match lock {
      LockStatus::Locked => Action::Discard,
      LockStatus::Unlocked => Action::Flip(port, slot),
    })
  }
}

pub(super) enum Progress {
  Current,
  Discard,
}

impl Graphics {
  pub(super) fn open(primary: &Scanout) -> io::Result<Option<Self>> {
    Ok(
      DisplayRenderer::open(primary.as_fd())?.map(|renderer| Self {
        renderer,
        work: Work::Idle,
      }),
    )
  }

  pub(super) fn pending(&self) -> Result<Option<(BorrowedFd<'_>, Duration)>, Never> {
    Ok(match self.work {
      Work::Idle | Work::Fallback => None,
      Work::Rendering { until, .. } => Some((self.renderer.wake(), until)),
    })
  }

  pub(super) fn complete(
    &mut self,
    card: &mut Scanout,
    desktop: &Desktop,
    now: Duration,
    wake: super::Readiness,
  ) -> io::Result<Progress> {
    match self.work {
      Work::Idle | Work::Fallback => return Ok(Progress::Current),
      Work::Rendering { until, .. } if wake == super::Readiness::Idle && now < until => {
        return Ok(Progress::Current);
      }
      Work::Rendering { .. } => {}
    }

    let Ok(lock) = desktop.lock_status();
    let action = self.work.observe(now, lock, self.renderer.ready())?;

    match action {
      Action::Pending => Ok(Progress::Current),
      Action::Discard => Ok(Progress::Discard),
      Action::Flip(connector, slot) => {
        card.present_back_buffer(connector.local, slot)?;
        Ok(Progress::Current)
      }
    }
  }

  pub(super) fn cancel(&mut self) -> io::Result<Progress> {
    let result = match self.work {
      Work::Idle | Work::Fallback => Progress::Current,
      Work::Rendering { .. } => {
        self.renderer.finish(BUDGET)?;
        Progress::Discard
      }
    };
    self.work = Work::Idle;
    Ok(result)
  }

  pub(super) fn submit(
    &mut self,
    card: &Scanout,
    connector: Connector,
    desktop: &Desktop,
    id: OutputId,
    retained: &mut RetainedScanout,
    clock: &impl super::Clock,
  ) -> Result<Option<Submission>, Never> {
    match self.work {
      Work::Rendering { .. } => return Ok(Some(Submission::WaitingForFlip)),
      Work::Idle => {}
      Work::Fallback => {
        self.work = Work::Idle;
        return Ok(None);
      }
    }
    let display = match (desktop.display(id), desktop.lock_status()) {
      (Ok(Some(display)), Ok(LockStatus::Unlocked)) => display,
      _ => return Ok(None),
    };
    let submitted = card
      .back_buffer(connector.local)
      .and_then(|(descriptor, mode)| {
        self
          .renderer
          .submit(desktop, display, retained, descriptor, mode)?;
        Ok(mode.slot)
      });
    match submitted {
      Ok(slot) => {
        let Ok(now) = clock.elapsed();
        self.work = Work::Rendering {
          connector,
          slot,
          until: now.within_limits_add(BUDGET),
        };
        Ok(Some(Submission::Queued))
      }
      Err(fault) => {
        match fault.kind() {
          io::ErrorKind::Unsupported => {}
          _ => console_core_logging::debug!("compositor: display rendering fell back: {fault}"),
        }
        Ok(None)
      }
    }
  }

  pub(super) fn skip(&mut self) -> Result<(), Never> {
    match self.work {
      Work::Fallback => self.work = Work::Idle,
      Work::Rendering { .. } | Work::Idle => {}
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_completed_slot_can_flip_once_and_only_while_unlocked() -> io::Result<()> {
    for lock in [LockStatus::Unlocked, LockStatus::Locked] {
      let mut work = Work::Rendering {
        connector: 7,
        slot: Slot::Second,
        until: BUDGET,
      };
      let pending = Err(io::Error::from(io::ErrorKind::WouldBlock));
      assert_eq!(
        work.observe(Duration::ZERO, lock, pending)?,
        Action::Pending
      );
      let expected = match lock {
        LockStatus::Unlocked => Action::Flip(7, Slot::Second),
        LockStatus::Locked => Action::Discard,
      };
      assert_eq!(work.observe(BUDGET, lock, Ok(Outcome::Complete))?, expected);
      assert_eq!(
        work.observe(BUDGET, lock, Ok(Outcome::Complete))?,
        Action::Pending
      );
    }
    Ok(())
  }

  #[test]
  fn refusal_never_flips_and_a_late_result_cannot_complete_the_replacement() -> io::Result<()> {
    let mut work = Work::Rendering {
      connector: 3,
      slot: Slot::Second,
      until: BUDGET,
    };
    assert_eq!(
      work.observe(Duration::ZERO, LockStatus::Unlocked, Ok(Outcome::Refused))?,
      Action::Discard
    );
    assert!(matches!(work, Work::Fallback));
    assert_eq!(
      work.observe(Duration::ZERO, LockStatus::Unlocked, Ok(Outcome::Complete))?,
      Action::Pending
    );
    assert!(matches!(work, Work::Fallback));
    Ok(())
  }

  #[test]
  fn a_failed_or_expired_fence_never_authorizes_reuse() {
    for fault in [io::ErrorKind::WouldBlock, io::ErrorKind::Other] {
      let mut work = Work::Rendering {
        connector: 9,
        slot: Slot::First,
        until: BUDGET,
      };
      let failure = work.observe(BUDGET, LockStatus::Unlocked, Err(io::Error::from(fault)));
      assert!(failure.is_err());
      assert!(matches!(
        work,
        Work::Rendering {
          connector: 9,
          slot: Slot::First,
          ..
        }
      ));
    }
  }
}
