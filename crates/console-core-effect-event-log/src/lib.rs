//! Turn a bounded feed into a resumable pull stream. Only retained entries replay.
//! Persistence across process restarts belongs to the provider.
//!
//! The feed owner checks the caller's authority before lending a reader.
//! A follower is local to that feed and remains registered between turns.
//! Close the follower when its owner stops or its grant is revoked.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_pull::{Pull, Take};
pub use console_core_state_machine::feed::{
  Entry, Fault, Feed, Follower, Notice, Read, Report, Sequence, Watch,
};
use console_core_state_machine::{Never, portable::Effect};

#[must_use = "this effect does nothing until it is run"]
pub fn publish<T: Copy, const N: usize, const F: usize, const L: usize>(
  notice: Notice<T>,
) -> impl Effect<Report<F>, Never, Feed<T, N, F, L>> {
  move |feed: &mut Feed<T, N, F, L>| feed.publish(notice)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
  Gap(Sequence),
  Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item<T> {
  Committed(Entry<T>),
  Fragment(T),
}

pub struct Reader<'a, T: Copy, const N: usize, const F: usize, const L: usize> {
  feed: &'a mut Feed<T, N, F, L>,
  follower: Follower,
  mode: Mode,
}

#[derive(Clone, Copy)]
pub enum Mode {
  #[doc = "Read the next retained item after the cursor. A gap requires an explicit rescan."]
  Replay,
  #[doc = "Drain a live follower's accepted queue. This leaves its replay cursor unchanged."]
  Live,
}

impl Mode {
  #[doc = "Read once from the supplied feed. Constructing the effect consumes no entries."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn read<T: Copy, const N: usize, const F: usize, const L: usize>(
    self,
    follower: Follower,
  ) -> impl Effect<Take<Item<T>>, Failure, Feed<T, N, F, L>> {
    move |feed: &mut Feed<T, N, F, L>| {
      let Ok(read) = match self {
        Mode::Replay => feed.replay(follower),
        Mode::Live => feed.pull(follower),
      };

      match read {
        Read::Durable(entry) => Ok(Take::Item(Item::Committed(entry))),
        Read::Fragment(delta) => Ok(Take::Item(Item::Fragment(delta))),
        Read::CaughtUp => Ok(Take::Pending),
        Read::Closed => Ok(Take::End),
        Read::Gap { retained } => Err(Failure::Gap(retained)),
        Read::Unknown => Err(Failure::Unknown),
      }
    }
  }
}

impl<T: Copy, const N: usize, const F: usize, const L: usize> Reader<'_, T, N, F, L> {
  pub fn attach(
    feed: &mut Feed<T, N, F, L>,
    follower: Follower,
    mode: Mode,
  ) -> Result<Reader<'_, T, N, F, L>, Never> {
    Ok(Reader {
      feed,
      follower,
      mode,
    })
  }
}

impl<T: Copy, const N: usize, const F: usize, const L: usize, R: ?Sized> Pull<R>
  for Reader<'_, T, N, F, L>
{
  type Item = Item<T>;
  type Error = Failure;

  fn pull(&mut self) -> impl Effect<Take<Self::Item>, Failure, R> {
    move |_: &mut R| self.mode.read(self.follower).run(self.feed)
  }
}
