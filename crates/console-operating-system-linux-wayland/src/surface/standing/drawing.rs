//! Track one drawing across compositor discards and its eventual presentation.
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
  Presented,
  Discarded,
  Unavailable,
  Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawingStatus {
  AwaitingFeedback,
  Ready,
}

pub struct DrawingSender(SyncSender<Drawing>);

pub fn drawing_notifications() -> Result<(DrawingSender, Receiver<Drawing>), Never> {
  let (sender, receiver) = sync_channel(2);
  Ok((DrawingSender(sender), receiver))
}

impl DrawingSender {
  pub(super) fn notify(&self, drawing: Drawing) -> Result<(), Never> {
    match self.0.try_send(drawing) {
      Ok(()) => Ok(()),
      Err(TrySendError::Disconnected(_listener_has_left)) => Ok(()),
      Err(TrySendError::Full(_notifications_are_already_waiting)) => Ok(()),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DrawingId(pub(super) u64);

#[derive(Clone, Copy)]
enum Feedback {
  Awaiting(DrawingId),
  Discarded(DrawingId),
  Complete,
}

struct Receipt {
  id: DrawingId,
  outcome: Drawing,
}

struct Notify(Drawing);

impl EffectDependencies for Notify {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Channels])
  }
}

type Turn = SingleTransition<Feedback, Notify>;

#[doc = "Owner = The surface tracks one drawing by its monotonically increasing identifier."]
#[doc = "Lifetime = 1 drawing until presented, unavailable or cancelled."]
#[doc = "Cost = 1 notification per turn with at most two per drawing."]
#[doc = "Failure = An unavailable presentation service ends the drawing."]
#[doc = "Recovery = The first discard permits a new frame for the same drawing."]
#[doc = "Late events = Ignore repeated discards and receipts for other drawing identifiers."]
#[doc = "Authorize Initialize by the surface -> none"]
#[doc = "Authorize Receipt by the surface -> Notify"]
impl SingleEffectMachine for Feedback {
  type Input = DrawingId;
  type State = Self;
  type Request = Receipt;
  type Effect = Notify;

  fn initialize(id: &DrawingId, previous: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: match previous {
        Some(held) => held,
        None => Self::Awaiting(*id),
      },
      effect: None,
    })
  }

  fn handle(state: Self, receipt: Receipt) -> Result<Turn, Never> {
    let Ok(current) = state.id();

    match current.map(|id| id.cmp(&receipt.id)) {
      Some(Ordering::Equal) => {}
      Some(Ordering::Less | Ordering::Greater) | None => {
        return Ok(Turn {
          state,
          effect: None,
        });
      }
    }

    let next = match receipt.outcome {
      Drawing::Discarded => match state {
        Self::Awaiting(id) => Self::Discarded(id),
        Self::Discarded(_) | Self::Complete => {
          return Ok(Turn {
            state,
            effect: None,
          });
        }
      },
      Drawing::Presented | Drawing::Cancelled | Drawing::Unavailable => Self::Complete,
    };
    Ok(Turn {
      state: next,
      effect: Some(Notify(receipt.outcome)),
    })
  }
}

impl Feedback {
  fn id(self) -> Result<Option<DrawingId>, Never> {
    Ok(match self {
      Self::Awaiting(id) | Self::Discarded(id) => Some(id),
      Self::Complete => None,
    })
  }
}

pub(super) struct PendingDrawing {
  feedback: Feedback,
  notice: DrawingSender,
}

impl PendingDrawing {
  pub(super) fn new(id: DrawingId, notice: DrawingSender) -> Result<Self, Never> {
    let Ok(turn) = Feedback::initialize(&id, None);
    Ok(Self {
      feedback: turn.state,
      notice,
    })
  }

  pub(super) fn id(&self) -> Result<Option<DrawingId>, Never> {
    self.feedback.id()
  }

  pub(super) fn status(pending: Option<&Self>) -> Result<DrawingStatus, Never> {
    Ok(match pending.map(|drawing| drawing.feedback) {
      Some(Feedback::Awaiting(_)) => DrawingStatus::AwaitingFeedback,
      Some(Feedback::Discarded(_) | Feedback::Complete) | None => DrawingStatus::Ready,
    })
  }
}

pub(super) fn cancel_drawing(pending: &mut Option<PendingDrawing>) -> Result<(), Never> {
  let current = match pending.as_ref() {
    Some(drawing) => drawing,
    None => return Ok(()),
  };
  let Ok(id) = current.id();

  match id {
    Some(active) => finish_drawing(pending, active, Drawing::Cancelled),
    None => Ok(()),
  }
}

pub(super) fn finish_drawing(
  pending: &mut Option<PendingDrawing>,
  id: DrawingId,
  outcome: Drawing,
) -> Result<(), Never> {
  let current = match pending.as_mut() {
    Some(drawing) => drawing,
    None => return Ok(()),
  };
  let Ok(turn) = Feedback::handle(current.feedback, Receipt { id, outcome });
  current.feedback = turn.state;

  match turn.effect {
    Some(Notify(drawing)) => {
      let Ok(()) = current.notice.notify(drawing);
    }
    None => {}
  }

  match turn.state {
    Feedback::Complete => *pending = None,
    Feedback::Awaiting(_) | Feedback::Discarded(_) => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_discarded_frame_does_not_finish_the_drawing() {
    let Ok((sender, received)) = drawing_notifications();
    let notice = DrawingId(1);
    let Ok(drawing) = PendingDrawing::new(notice, sender);
    let mut pending = Some(drawing);

    let Ok(()) = finish_drawing(&mut pending, notice, Drawing::Discarded);

    assert_eq!(received.try_recv(), Ok(Drawing::Discarded));
    assert_eq!(
      PendingDrawing::status(pending.as_ref()),
      Ok(DrawingStatus::Ready)
    );

    let Ok(()) = finish_drawing(&mut pending, notice, Drawing::Discarded);

    assert_eq!(
      received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Empty)
    );

    let Ok(()) = finish_drawing(&mut pending, notice, Drawing::Presented);

    assert_eq!(received.try_recv(), Ok(Drawing::Presented));
    assert_eq!(pending.as_ref().map(|request| request.id()), None);

    let Ok(()) = finish_drawing(&mut pending, notice, Drawing::Presented);

    assert_eq!(
      received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
  }

  #[test]
  fn a_late_frame_cannot_complete_the_request_that_replaced_it() {
    let Ok((old_sender, old_received)) = drawing_notifications();
    let old = DrawingId(1);
    let Ok(drawing) = PendingDrawing::new(old, old_sender);
    let mut pending = Some(drawing);

    let Ok(()) = cancel_drawing(&mut pending);

    assert_eq!(old_received.try_recv(), Ok(Drawing::Cancelled));

    let Ok((sender, received)) = drawing_notifications();
    let current = DrawingId(2);
    let Ok(replacement) = PendingDrawing::new(current, sender);

    pending = Some(replacement);

    let Ok(()) = finish_drawing(&mut pending, old, Drawing::Presented);
    assert_eq!(
      PendingDrawing::status(pending.as_ref()),
      Ok(DrawingStatus::AwaitingFeedback)
    );

    assert_eq!(
      received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Empty)
    );
    assert_eq!(
      old_received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    );

    let Ok(()) = finish_drawing(&mut pending, current, Drawing::Presented);

    assert_eq!(received.try_recv(), Ok(Drawing::Presented));
  }
}
