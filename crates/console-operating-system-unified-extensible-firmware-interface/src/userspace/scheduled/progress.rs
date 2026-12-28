//! The smoke run demonstrates preemption only if the worker runs while the
//! original request is being served and its client is asleep. The first
//! interrupt inside the server's stall arms the counter. Three subsequent
//! heartbeats finish the demonstration. Extra turns invalidate the count.
use console_core_state_machine::Never;
use console_operating_system_consoleos::interprocess_communication::{
  Packet, RequestIdentifier, Slot,
};

const FIRST: RequestIdentifier = RequestIdentifier(1);

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Progress {
  #[default]
  Waiting,
  Armed,
  Once,
  Twice,
  Complete,
  Overrun,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
  Continue,
  Finish,
}

impl Progress {
  pub(super) fn preempt(
    &mut self,
    slot: Slot,
    waiting: Option<RequestIdentifier>,
  ) -> Result<(), Never> {
    match (*self, slot, waiting) {
      (
        Self::Waiting,
        Slot::Received(Packet {
          identifier: FIRST, ..
        }),
        Some(FIRST),
      ) => *self = Self::Armed,
      _ => {}
    }

    Ok(())
  }

  pub(super) fn heartbeat(
    &mut self,
    slot: Slot,
    waiting: Option<RequestIdentifier>,
  ) -> Result<Step, Never> {
    match (slot, waiting) {
      (
        Slot::Received(Packet {
          identifier: FIRST, ..
        }),
        Some(FIRST),
      ) => self.advance(),
      _ => Ok(Step::Continue),
    }
  }

  fn advance(&mut self) -> Result<Step, Never> {
    let (next, action) = match *self {
      Self::Waiting => (Self::Waiting, Step::Continue),
      Self::Armed => (Self::Once, Step::Continue),
      Self::Once => (Self::Twice, Step::Continue),
      Self::Twice => (Self::Complete, Step::Finish),
      Self::Complete | Self::Overrun => (Self::Overrun, Step::Continue),
    };
    *self = next;
    Ok(action)
  }
}
