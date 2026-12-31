//! Schedule independent output submissions and defer lock confirmation until
//! every connected output has presented the same lock. Adapters supply their
//! own callback, lock identity and presentation feedback types.

use crate::output::OutputId;
#[cfg(test)]
use alloc::vec;
use alloc::{
  collections::{BTreeMap, BTreeSet},
  vec::Vec,
};
use console_core_iteration::reject::*;
use console_core_number_conversion::fixed_index;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

enum Delivery<Callback, Lock, Feedback> {
  Waiting(Vec<Callback>),
  Submitted(Frame<Callback, Lock, Feedback>),
}

pub struct Frame<Callback, Lock, Feedback> {
  pub callbacks: Vec<Callback>,
  pub lock: Option<Lock>,
  pub feedback: Feedback,
}

enum Request<Callback, Lock, Feedback> {
  Submit(Frame<Callback, Lock, Feedback>),
  Invalidate,
  Presented,
}

impl<Callback, Lock, Feedback> EffectDependencies for Frame<Callback, Lock, Feedback> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

impl<Callback, Lock, Feedback> Default for Delivery<Callback, Lock, Feedback> {
  fn default() -> Self {
    Self::Waiting(Vec::new())
  }
}

impl<Callback, Lock, Feedback> Delivery<Callback, Lock, Feedback> {
  fn request(
    &mut self,
    request: Request<Callback, Lock, Feedback>,
  ) -> Result<Option<Frame<Callback, Lock, Feedback>>, Never> {
    Self::apply_to(self, request)
  }
}

#[doc = "Owner = frame delivery queue"]
#[doc = "Lifetime = 1 submitted frame until invalidated or presented"]
#[doc = "Cost = 1 frame delivery per presentation"]
#[doc = "Failure = Return callbacks to waiting on invalidation"]
#[doc = "Recovery = Submit a replacement frame"]
#[doc = "Late events = Ignore presentations without a submitted frame"]
#[doc = "Authorize Initialize by compositor -> none"]
#[doc = "Authorize Invalidate by output owner -> none"]
#[doc = "Authorize Presented by presentation driver -> Frame"]
#[doc = "Authorize Submit by renderer -> none"]
impl<Callback, Lock, Feedback> SingleEffectMachine for Delivery<Callback, Lock, Feedback> {
  type Input = ();
  type State = Self;
  type Request = Request<Callback, Lock, Feedback>;
  type Effect = Frame<Callback, Lock, Feedback>;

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
      feedback: (),
    }));
    let Ok(_invalidated) = delivery.request(Request::Invalidate);
    let Ok(stale) = delivery.request(Request::Presented);
    assert!(stale.is_none());

    let Ok(_queued) = delivery.request(Request::Submit(Frame {
      callbacks: vec![2],
      lock: Some(12),
      feedback: (),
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

pub struct Schedule<Callback, Lock, Feedback> {
  redraw: BTreeSet<OutputId>,
  deliveries: BTreeMap<OutputId, Delivery<Callback, Lock, Feedback>>,
  interrupted: Vec<Callback>,
  secured: BTreeMap<OutputId, Lock>,
}

impl<Callback, Lock, Feedback> Default for Schedule<Callback, Lock, Feedback> {
  fn default() -> Self {
    Self {
      redraw: BTreeSet::new(),
      deliveries: BTreeMap::new(),
      interrupted: Vec::new(),
      secured: BTreeMap::new(),
    }
  }
}

impl<Callback, Lock: Eq + Clone, Feedback> Schedule<Callback, Lock, Feedback> {
  pub fn damage(&mut self, outputs: impl Iterator<Item = OutputId>) -> Result<(), Never> {
    self.redraw.extend(outputs);
    Ok(())
  }

  pub fn unsubmitted(&self) -> Result<impl Iterator<Item = OutputId> + '_, Never> {
    Ok(self.redraw.iter().copied())
  }

  pub fn ready(&self) -> Result<Vec<OutputId>, Never> {
    let mut outputs = Vec::new();
    let Ok(()) = self.ready_into(&mut outputs);
    Ok(outputs)
  }

  pub fn ready_into(&self, outputs: &mut Vec<OutputId>) -> Result<(), Never> {
    outputs.clear();
    outputs.extend(
      self
        .redraw
        .iter()
        .copied()
        .reject(|id| self.deliveries.contains_key(id)),
    );
    Ok(())
  }

  pub fn submit(
    &mut self,
    id: OutputId,
    mut frame: Frame<Callback, Lock, Feedback>,
  ) -> Result<(), Never> {
    let _dirty = self.redraw.remove(&id);
    frame.callbacks.append(&mut self.interrupted);
    let Ok(_) = self
      .deliveries
      .entry(id)
      .or_default()
      .request(Request::Submit(frame));
    Ok(())
  }

  pub fn complete(
    &mut self,
    id: OutputId,
    count: u64,
  ) -> Result<Option<Frame<Callback, Lock, Feedback>>, Never> {
    let mut delivery = match self.deliveries.remove(&id) {
      Some(delivery) => delivery,
      None => return Ok(None),
    };
    self.complete_with_delivery(id, count, &mut delivery)
  }

  fn complete_with_delivery(
    &mut self,
    id: OutputId,
    count: u64,
    delivery: &mut Delivery<Callback, Lock, Feedback>,
  ) -> Result<Option<Frame<Callback, Lock, Feedback>>, Never> {
    let Ok(mut completed) = delivery.request(Request::Presented);

    match completed.as_mut() {
      Some(frame) => match &frame.lock {
        Some(lock) => {
          let _previous = self.secured.insert(id, lock.clone());
          let Ok(secured_count) = fixed_index(self.secured.len());
          frame.lock = frame
            .lock
            .take()
            .reject(|active| match secured_count.cmp(&count) {
              core::cmp::Ordering::Equal => !self.secured.values().all(|other| other == active),
              core::cmp::Ordering::Less | core::cmp::Ordering::Greater => true,
            });
        }
        None => {
          let _previous = self.secured.remove(&id);
        }
      },
      None => {}
    }

    Ok(completed)
  }

  pub fn invalidate(&mut self, alive: impl Fn(&Callback) -> bool) -> Result<(), Never> {
    self.redraw.clear();
    self.secured.clear();

    for mut delivery in core::mem::take(&mut self.deliveries).into_values() {
      let Ok(_) = delivery.request(Request::Invalidate);

      match delivery {
        Delivery::Waiting(mut callbacks) => self.interrupted.append(&mut callbacks),
        Delivery::Submitted(_) => {}
      }
    }

    self.interrupted.retain(alive);
    Ok(())
  }
}

#[cfg(test)]
mod scheduling {
  use super::*;

  fn frame(callback: u32, lock: Option<u32>) -> Result<Frame<u32, u32, ()>, Never> {
    Ok(Frame {
      callbacks: vec![callback],
      lock,
      feedback: (),
    })
  }

  #[test]
  fn fast_output_requeues_while_slow_output_delays_only_lock_confirmation() {
    let mut schedule = Schedule::default();
    let fast = OutputId(1);
    let slow = OutputId(2);
    let Ok(()) = schedule.damage([fast, slow].into_iter());
    let Ok(slow_frame) = frame(1, Some(42));
    let Ok(fast_frame) = frame(2, Some(42));
    let Ok(()) = schedule.submit(slow, slow_frame);
    let Ok(()) = schedule.submit(fast, fast_frame);
    let Ok(()) = schedule.damage([fast, slow].into_iter());
    let Ok(fast_completed) = schedule.complete(fast, 2);
    assert_eq!(
      fast_completed.map(|entry| (entry.callbacks, entry.lock)),
      Some((vec![2], None))
    );
    assert_eq!(schedule.ready(), Ok(vec![fast]));
    let Ok(fast_queued) = frame(3, Some(42));
    let Ok(()) = schedule.submit(fast, fast_queued);
    let Ok(slow_completed) = schedule.complete(slow, 2);
    assert_eq!(slow_completed.and_then(|entry| entry.lock), Some(42));
    assert_eq!(schedule.ready(), Ok(vec![slow]));
    let Ok(()) = schedule.invalidate(|_| true);
    let Ok(stale) = schedule.complete(fast, 2);
    assert!(stale.is_none());
    let Ok(replacement) = frame(4, Some(43));
    let Ok(()) = schedule.submit(slow, replacement);
    let Ok(after_invalidation) = schedule.complete(slow, 2);
    assert_eq!(
      after_invalidation.map(|entry| (entry.callbacks, entry.lock)),
      Some((vec![4, 3], None))
    );
  }
}
