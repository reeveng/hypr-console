//! A pull is one deferred read. An empty live source can be polled again.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_effect_take::Take;
use console_core_never::Never;
use console_core_state_machine::bounded::Transitions;
use console_core_state_machine::portable::Effect;

pub trait Pull<R: ?Sized> {
  type Item;
  type Error;

  fn pull(&mut self) -> impl Effect<Take<Self::Item>, Self::Error, R>;
}

#[doc = "Deliver one committed action when run. An empty queue remains live for"]
#[doc = "later transitions. The sink owns each delivered action, including on failure."]
impl<S: Copy, E, R: ?Sized, const N: usize> Pull<R> for Transitions<S, E, N> {
  type Item = E;
  type Error = Never;

  fn pull(&mut self) -> impl Effect<Take<E>, Never, R> {
    move |_: &mut R| {
      let Ok(next) = self.next_effect();
      Ok(match next {
        Some(action) => Take::Item(action),
        None => Take::Pending,
      })
    }
  }
}

#[doc = "A finite source that stays ended after its first empty read."]
pub struct Items<I>(pub core::iter::Fuse<I>);

impl<I: Iterator, R: ?Sized> Pull<R> for Items<I> {
  type Item = I::Item;
  type Error = Never;

  fn pull(&mut self) -> impl Effect<Take<Self::Item>, Never, R> {
    move |_: &mut R| {
      Ok(match self.0.next() {
        Some(item) => Take::Item(item),
        None => Take::End,
      })
    }
  }
}
