//! Own the Wayland completion feedback for a submitted KMS frame.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub(super) enum Delivery<Callback, Lock> {
  Waiting(Vec<Callback>),
  Submitted(Frame<Callback, Lock>),
}

pub(super) struct Frame<Callback, Lock> {
  pub(super) callbacks: Vec<Callback>,
  pub(super) lock: Option<Lock>,
  pub(super) feedback: crate::desktop::frame_feedback::Submitted,
}

pub(super) enum Request<Callback, Lock> {
  Submit(Frame<Callback, Lock>),
  Invalidate,
  Presented,
}

impl<Callback, Lock> EffectDependencies for Frame<Callback, Lock> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

impl<Callback, Lock> Default for Delivery<Callback, Lock> {
  fn default() -> Self {
    Self::Waiting(Vec::new())
  }
}

impl<Callback, Lock> Delivery<Callback, Lock> {
  pub(super) fn request(
    &mut self,
    request: Request<Callback, Lock>,
  ) -> Result<Option<Frame<Callback, Lock>>, Never> {
    let Ok(SingleTransition { state, effect }) = Self::handle(std::mem::take(self), request);
    *self = state;

    Ok(effect)
  }

  pub(super) fn retain(&mut self, retain: impl FnMut(&Callback) -> bool) -> Result<(), Never> {
    match self {
      Self::Waiting(callbacks) | Self::Submitted(Frame { callbacks, .. }) => {
        callbacks.retain(retain)
      }
    }

    Ok(())
  }
}

impl<Callback, Lock> SingleEffectMachine for Delivery<Callback, Lock> {
  type Input = ();
  type State = Self;
  type Request = Request<Callback, Lock>;
  type Effect = Frame<Callback, Lock>;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let state = match previous {
      Some(delivery) => delivery,
      None => Self::default(),
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let (next, effect) = match (state, request) {
      (
        Self::Waiting(mut callbacks) | Self::Submitted(Frame { mut callbacks, .. }),
        Request::Submit(next),
      ) => {
        callbacks.extend(next.callbacks);
        (
          Self::Submitted(Frame {
            callbacks,
            lock: next.lock,
            feedback: next.feedback,
          }),
          None,
        )
      }
      (
        Self::Submitted(Frame { callbacks, .. }) | Self::Waiting(callbacks),
        Request::Invalidate,
      ) => (Self::Waiting(callbacks), None),
      (Self::Waiting(callbacks), Request::Presented) => (Self::Waiting(callbacks), None),
      (Self::Submitted(frame), Request::Presented) => (Self::default(), Some(frame)),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reopening_preserves_client_callbacks_without_confirming_a_discarded_lock_frame() {
    let mut delivery = Delivery::default();
    let Ok(_queued) = delivery.request(Request::Submit(Frame {
      callbacks: vec![1],
      lock: Some(11),
      feedback: crate::desktop::frame_feedback::Submitted::default(),
    }));
    let Ok(_invalidated) = delivery.request(Request::Invalidate);
    let Ok(stale) = delivery.request(Request::Presented);
    assert!(stale.is_none());

    let Ok(_queued) = delivery.request(Request::Submit(Frame {
      callbacks: vec![2],
      lock: Some(12),
      feedback: crate::desktop::frame_feedback::Submitted::default(),
    }));
    let Ok(completed) = delivery.request(Request::Presented);
    assert_eq!(
      completed.map(|frame| (frame.callbacks, frame.lock)),
      Some((vec![1, 2], Some(12)))
    );

    let Ok(duplicate) = delivery.request(Request::Presented);
    assert!(duplicate.is_none());
  }
}
