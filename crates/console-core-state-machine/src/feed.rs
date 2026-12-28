//! A durable record advances one log. A fragment is offered to followers and
//! is absent from replay. Each follower has its own lag. The follower that
//! cannot take the next record is retired after draining what it already
//! accepted, and every other follower still receives the record. Replay
//! reads the log after the follower's cursor. A cursor behind the retained
//! tail is a gap.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp::Ordering;

use console_core_number_conversion::index;

use crate::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<T> {
  pub sequence: Sequence,
  pub body: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<T> {
  Durable(T),
  Fragment(T),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Follower(u32);

impl Follower {
  pub fn slot(self) -> Result<u32, Never> {
    Ok(self.0)
  }

  pub fn from_slot(slot: u32) -> Result<Self, Never> {
    Ok(Self(slot))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watch {
  Durable { after: Sequence },
  Live { after: Sequence, limit: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
  Full,
  Unknown,
  Lag,
  Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFor {
  Absent,
  Unchanged,
  Queued,
  Coalesced,
  Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report<const FOLLOWERS: usize> {
  pub head: Sequence,
  pub followers: [ReportFor; FOLLOWERS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read<T> {
  Durable(Entry<T>),
  Fragment(T),
  CaughtUp,
  Gap { retained: Sequence },
  Closed,
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interest {
  Clear,
  Pending,
  Closed,
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flag {
  Clear,
  Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
  Open,
  Draining,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item<T> {
  Durable(Entry<T>),
  Fragment(T),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Queue<T, const LAG: usize> {
  slots: [Option<Item<T>>; LAG],
  start: u32,
  len: u32,
  limit: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot<T, const LAG: usize> {
  Empty,
  Durable {
    after: Sequence,
    dirty: Flag,
  },
  Live {
    after: Sequence,
    queue: Queue<T, LAG>,
    phase: Phase,
    dirty: Flag,
  },
  Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offered<T> {
  Durable(Entry<T>),
  Fragment(T),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
  Stored,
  Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retention {
  Empty,
  Held,
  Gap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page<T> {
  Next(Entry<T>),
  CaughtUp,
  Gap { retained: Sequence },
}

enum PullStep<T> {
  Ready(Read<T>),
  Close,
}

pub struct Feed<T, const LOG: usize, const FOLLOWERS: usize, const LAG: usize> {
  head: Sequence,
  oldest: Sequence,
  stored: u32,
  origin: u32,
  log: [Option<Entry<T>>; LOG],
  slots: [Slot<T, LAG>; FOLLOWERS],
}

impl<T: Copy, const LAG: usize> Queue<T, LAG> {
  fn open(limit: u32) -> Result<Self, Never> {
    Ok(Self {
      slots: [None; LAG],
      start: 0,
      len: 0,
      limit,
    })
  }
}

impl<T: Copy, const LOG: usize, const FOLLOWERS: usize, const LAG: usize> Default
  for Feed<T, LOG, FOLLOWERS, LAG>
{
  fn default() -> Self {
    let Ok(feed) = Self::new();

    feed
  }
}

impl<T: Copy, const LOG: usize, const FOLLOWERS: usize, const LAG: usize>
  Feed<T, LOG, FOLLOWERS, LAG>
{
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      head: Sequence(0),
      oldest: Sequence(0),
      stored: 0,
      origin: 0,
      log: [None; LOG],
      slots: [Slot::Empty; FOLLOWERS],
    })
  }

  pub fn head(&self) -> Result<Sequence, Never> {
    Ok(self.head)
  }

  pub fn subscribe(&mut self, watch: Watch) -> Result<Follower, Fault> {
    accept_lag::<LAG>(&watch)?;
    let Ok(vacant) = vacant(&self.slots);

    match vacant {
      None => Err(Fault::Full),
      Some(index) => {
        let Ok(()) = seat(&mut self.slots, index, watch);

        Ok(Follower(index))
      }
    }
  }

  pub fn publish(&mut self, notice: Notice<T>) -> Result<Report<FOLLOWERS>, Never> {
    let Ok(offered) = self.record(notice);
    let Ok(followers) = offer_all(&mut self.slots, offered);

    Ok(Report {
      head: self.head,
      followers,
    })
  }

  pub fn pull(&mut self, follower: Follower) -> Result<Read<T>, Never> {
    let Ok(at) = index(follower.0);

    match self.slots.get_mut(at) {
      Some(slot) => pull_slot(slot),
      None => Ok(Read::Unknown),
    }
  }

  pub fn replay(&mut self, follower: Follower) -> Result<Read<T>, Never> {
    let Ok(page) = self.page_from(follower);
    let Ok(at) = index(follower.0);

    match self.slots.get_mut(at) {
      Some(slot) => apply_page(slot, page),
      None => Ok(Read::Unknown),
    }
  }

  pub fn rescan(&mut self, follower: Follower) -> Result<Sequence, Fault> {
    let Ok((restart, mark)) = restart_mark(self.stored, self.head, self.oldest);
    let Ok(at) = index(follower.0);

    match self.slots.get_mut(at) {
      None | Some(Slot::Empty) => Err(Fault::Unknown),
      Some(Slot::Retired) => Err(Fault::Closed),
      Some(Slot::Durable { after, dirty } | Slot::Live { after, dirty, .. }) => {
        *after = restart;
        *dirty = mark;
        Ok(restart)
      }
    }
  }

  pub fn close(&mut self, follower: Follower) -> Result<(), Fault> {
    let Ok(at) = index(follower.0);

    match self.slots.get(at) {
      None | Some(Slot::Empty) => Err(Fault::Unknown),
      Some(Slot::Retired) => Ok(()),
      Some(Slot::Durable { .. } | Slot::Live { .. }) => retire_at(&mut self.slots, follower.0),
    }
  }

  pub fn interest(&self, follower: Follower) -> Result<Interest, Never> {
    let Ok(at) = index(follower.0);

    Ok(match self.slots.get(at) {
      Some(slot) => {
        let Ok(interest) = interest_of(slot);

        interest
      }
      None => Interest::Unknown,
    })
  }

  fn record(&mut self, notice: Notice<T>) -> Result<Offered<T>, Never> {
    Ok(match notice {
      Notice::Fragment(body) => Offered::Fragment(body),
      Notice::Durable(body) => {
        self.head = Sequence(self.head.0.within_limits_add(1));
        let entry = Entry {
          sequence: self.head,
          body,
        };
        let mut cursor = LogCursor {
          origin: self.origin,
          stored: self.stored,
        };
        let Ok(()) = store(&mut self.log, &mut cursor, &mut self.oldest, entry);
        self.origin = cursor.origin;
        self.stored = cursor.stored;

        Offered::Durable(entry)
      }
    })
  }

  fn page_from(&self, follower: Follower) -> Result<Option<Page<T>>, Never> {
    let Ok(followed) = followed_after(&self.slots, follower);
    let after = match followed {
      Some(after) => after,
      None => return Ok(None),
    };
    let Ok(kept) = retention(after, self.oldest, self.stored, self.head);
    let Ok(entry) = next_entry(
      &self.log,
      LogWindow {
        origin: self.origin,
        stored: self.stored,
      },
      after,
    );
    let Ok(page) = page_kept(kept, entry, self.oldest);

    Ok(Some(page))
  }
}

struct LogCursor {
  origin: u32,
  stored: u32,
}

struct LogWindow {
  origin: u32,
  stored: u32,
}

fn width_of<const N: usize>() -> Result<u32, Never> {
  Ok(match u32::try_from(N) {
    Ok(width) => width,
    Err(_past_u32) => u32::MAX,
  })
}

struct Place {
  origin: u32,
  offset: u32,
  capacity: u32,
}

fn accept_lag<const LAG: usize>(watch: &Watch) -> Result<(), Fault> {
  match watch {
    Watch::Durable { .. } => Ok(()),
    Watch::Live { limit, .. } => {
      let Ok(lag) = width_of::<LAG>();

      match limit.cmp(&lag) {
        Ordering::Greater => Err(Fault::Lag),
        Ordering::Less | Ordering::Equal => Ok(()),
      }
    }
  }
}

fn restart_mark(
  stored: u32,
  head: Sequence,
  oldest: Sequence,
) -> Result<(Sequence, Flag), Never> {
  Ok(match stored {
    0 => (head, Flag::Clear),
    _ => (Sequence(oldest.0.within_limits_subtract(1)), Flag::Pending),
  })
}

fn interest_of<T: Copy, const LAG: usize>(slot: &Slot<T, LAG>) -> Result<Interest, Never> {
  match slot {
    Slot::Empty => Ok(Interest::Unknown),
    Slot::Retired => Ok(Interest::Closed),
    Slot::Durable { dirty, .. } => durable_interest(*dirty),
    Slot::Live { queue, phase, .. } => live_interest(queue.len, *phase),
  }
}

fn durable_interest(dirty: Flag) -> Result<Interest, Never> {
  Ok(match dirty {
    Flag::Clear => Interest::Clear,
    Flag::Pending => Interest::Pending,
  })
}

fn live_interest(len: u32, phase: Phase) -> Result<Interest, Never> {
  match len {
    0 => Ok(match phase {
      Phase::Open => Interest::Clear,
      Phase::Draining => Interest::Pending,
    }),
    _ => Ok(Interest::Pending),
  }
}

fn followed_after<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &[Slot<T, LAG>; FOLLOWERS],
  follower: Follower,
) -> Result<Option<Sequence>, Never> {
  let Ok(at) = index(follower.0);

  Ok(match slots.get(at) {
    None | Some(Slot::Empty | Slot::Retired) => None,
    Some(Slot::Durable { after, .. } | Slot::Live { after, .. }) => Some(*after),
  })
}

fn page_kept<T: Copy>(
  kept: Retention,
  entry: Option<Entry<T>>,
  oldest: Sequence,
) -> Result<Page<T>, Never> {
  Ok(match kept {
    Retention::Gap => Page::Gap { retained: oldest },
    Retention::Empty => Page::CaughtUp,
    Retention::Held => match entry {
      Some(found) => Page::Next(found),
      None => Page::CaughtUp,
    },
  })
}

fn vacant<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &[Slot<T, LAG>; FOLLOWERS],
) -> Result<Option<u32>, Never> {
  let Ok(width) = width_of::<FOLLOWERS>();
  let mut found = None;

  for place in 0..width {
    let Ok(at) = index(place);

    match slots.get(at) {
      Some(Slot::Empty) => {
        found = Some(place);
        break;
      }
      Some(Slot::Durable { .. } | Slot::Live { .. } | Slot::Retired) | None => {}
    }
  }

  Ok(found)
}

fn seat<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &mut [Slot<T, LAG>; FOLLOWERS],
  place: u32,
  watch: Watch,
) -> Result<(), Never> {
  let Ok(at) = index(place);

  match slots.get_mut(at) {
    None => Ok(()),
    Some(slot) => {
      *slot = match watch {
        Watch::Durable { after } => Slot::Durable {
          after,
          dirty: Flag::Clear,
        },
        Watch::Live { after, limit } => {
          let Ok(queue) = Queue::open(limit);

          Slot::Live {
            after,
            queue,
            phase: Phase::Open,
            dirty: Flag::Clear,
          }
        }
      };

      Ok(())
    }
  }
}

fn retire_at<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &mut [Slot<T, LAG>; FOLLOWERS],
  place: u32,
) -> Result<(), Fault> {
  let Ok(at) = index(place);

  match slots.get_mut(at) {
    Some(slot) => {
      *slot = Slot::Retired;
      Ok(())
    }
    None => Err(Fault::Unknown),
  }
}

fn store<T: Copy, const LOG: usize>(
  log: &mut [Option<Entry<T>>; LOG],
  cursor: &mut LogCursor,
  oldest: &mut Sequence,
  entry: Entry<T>,
) -> Result<(), Never> {
  let Ok(capacity) = width_of::<LOG>();

  match capacity {
    0 => Ok(()),
    _ => match cursor.stored.cmp(&capacity) {
      Ordering::Less => append(log, cursor, oldest, entry),
      Ordering::Equal | Ordering::Greater => overwrite(log, cursor, oldest, entry),
    },
  }
}

fn append<T: Copy, const LOG: usize>(
  log: &mut [Option<Entry<T>>; LOG],
  cursor: &mut LogCursor,
  oldest: &mut Sequence,
  entry: Entry<T>,
) -> Result<(), Never> {
  let Ok(capacity) = width_of::<LOG>();
  let Ok(slot) = ring(Place {
    origin: cursor.origin,
    offset: cursor.stored,
    capacity,
  });
  let Ok(at) = index(slot);

  match log.get_mut(at) {
    Some(place) => *place = Some(entry),
    None => {}
  }

  match cursor.stored {
    0 => *oldest = entry.sequence,
    _ => {}
  }

  cursor.stored = cursor.stored.within_limits_add(1);

  Ok(())
}

fn overwrite<T: Copy, const LOG: usize>(
  log: &mut [Option<Entry<T>>; LOG],
  cursor: &mut LogCursor,
  oldest: &mut Sequence,
  entry: Entry<T>,
) -> Result<(), Never> {
  let Ok(capacity) = width_of::<LOG>();
  let Ok(at) = index(cursor.origin);

  match log.get_mut(at) {
    Some(place) => *place = Some(entry),
    None => {}
  }

  let Ok(next) = ring(Place {
    origin: cursor.origin,
    offset: 1,
    capacity,
  });
  cursor.origin = next;
  let Ok(following) = index(cursor.origin);

  match log.get(following).copied().flatten() {
    Some(retained) => *oldest = retained.sequence,
    None => {}
  }

  Ok(())
}

fn offer_all<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &mut [Slot<T, LAG>; FOLLOWERS],
  offered: Offered<T>,
) -> Result<[ReportFor; FOLLOWERS], Never> {
  let Ok(width) = width_of::<FOLLOWERS>();
  let mut followers = [ReportFor::Absent; FOLLOWERS];

  for place in 0..width {
    let Ok(()) = offer_at(slots, &mut followers, place, offered);
  }

  Ok(followers)
}

fn offer_at<T: Copy, const LAG: usize, const FOLLOWERS: usize>(
  slots: &mut [Slot<T, LAG>; FOLLOWERS],
  followers: &mut [ReportFor; FOLLOWERS],
  place: u32,
  offered: Offered<T>,
) -> Result<(), Never> {
  let Ok(at) = index(place);
  let outcome = match slots.get_mut(at) {
    Some(slot) => offer_one(slot, offered)?,
    None => ReportFor::Absent,
  };

  match followers.get_mut(at) {
    Some(cell) => *cell = outcome,
    None => {}
  }

  Ok(())
}

fn offer_one<T: Copy, const LAG: usize>(
  slot: &mut Slot<T, LAG>,
  offered: Offered<T>,
) -> Result<ReportFor, Never> {
  match slot {
    Slot::Empty => Ok(ReportFor::Absent),
    Slot::Retired => Ok(ReportFor::Retired),
    Slot::Durable { dirty, .. } => mark_durable(dirty, offered),
    Slot::Live {
      queue,
      phase,
      dirty,
      ..
    } => offer_queued(queue, phase, dirty, offered),
  }
}

fn mark_durable<T>(dirty: &mut Flag, offered: Offered<T>) -> Result<ReportFor, Never> {
  Ok(match offered {
    Offered::Fragment(_) => ReportFor::Unchanged,
    Offered::Durable(_) => {
      *dirty = Flag::Pending;

      ReportFor::Coalesced
    }
  })
}

fn offer_queued<T: Copy, const LAG: usize>(
  queue: &mut Queue<T, LAG>,
  phase: &mut Phase,
  dirty: &mut Flag,
  offered: Offered<T>,
) -> Result<ReportFor, Never> {
  let Ok(report) = offer_live(queue, phase, offered);

  match offered {
    Offered::Durable(_) => *dirty = Flag::Pending,
    Offered::Fragment(_) => {}
  }

  Ok(report)
}

fn offer_live<T: Copy, const LAG: usize>(
  queue: &mut Queue<T, LAG>,
  phase: &mut Phase,
  offered: Offered<T>,
) -> Result<ReportFor, Never> {
  match *phase {
    Phase::Draining => Ok(ReportFor::Retired),
    Phase::Open => offer_open(queue, phase, offered),
  }
}

fn offer_open<T: Copy, const LAG: usize>(
  queue: &mut Queue<T, LAG>,
  phase: &mut Phase,
  offered: Offered<T>,
) -> Result<ReportFor, Never> {
  let item = match offered {
    Offered::Durable(entry) => Item::Durable(entry),
    Offered::Fragment(body) => Item::Fragment(body),
  };
  let Ok(room) = push(queue, item);

  match room {
    Room::Stored => Ok(ReportFor::Queued),
    Room::Full => {
      *phase = Phase::Draining;

      Ok(ReportFor::Retired)
    }
  }
}

fn push<T: Copy, const LAG: usize>(
  queue: &mut Queue<T, LAG>,
  item: Item<T>,
) -> Result<Room, Never> {
  match queue.len.cmp(&queue.limit) {
    Ordering::Equal | Ordering::Greater => Ok(Room::Full),
    Ordering::Less => {
      let Ok(capacity) = width_of::<LAG>();
      let Ok(slot) = ring(Place {
        origin: queue.start,
        offset: queue.len,
        capacity,
      });
      let Ok(at) = index(slot);

      match queue.slots.get_mut(at) {
        Some(place) => {
          *place = Some(item);
          queue.len = queue.len.within_limits_add(1);

          Ok(Room::Stored)
        }
        None => Ok(Room::Full),
      }
    }
  }
}

fn pop<T: Copy, const LAG: usize>(queue: &mut Queue<T, LAG>) -> Result<Option<Item<T>>, Never> {
  match queue.len {
    0 => Ok(None),
    _ => {
      let Ok(at) = index(queue.start);
      let item = match queue.slots.get_mut(at) {
        Some(slot) => slot.take(),
        None => None,
      };
      let Ok(capacity) = width_of::<LAG>();
      let Ok(next) = ring(Place {
        origin: queue.start,
        offset: 1,
        capacity,
      });
      queue.start = next;
      queue.len = queue.len.within_limits_subtract(1);

      Ok(item)
    }
  }
}

fn pull_slot<T: Copy, const LAG: usize>(slot: &mut Slot<T, LAG>) -> Result<Read<T>, Never> {
  let Ok(step) = step_slot(slot);

  match step {
    PullStep::Ready(read) => Ok(read),
    PullStep::Close => {
      *slot = Slot::Retired;

      Ok(Read::Closed)
    }
  }
}

fn step_slot<T: Copy, const LAG: usize>(slot: &mut Slot<T, LAG>) -> Result<PullStep<T>, Never> {
  match slot {
    Slot::Empty => Ok(PullStep::Ready(Read::Unknown)),
    Slot::Retired => Ok(PullStep::Ready(Read::Closed)),
    Slot::Durable { .. } => Ok(PullStep::Ready(Read::CaughtUp)),
    Slot::Live { queue, phase, .. } => pull_live(queue, phase),
  }
}

fn pull_live<T: Copy, const LAG: usize>(
  queue: &mut Queue<T, LAG>,
  phase: &mut Phase,
) -> Result<PullStep<T>, Never> {
  let Ok(item) = pop(queue);

  Ok(match item {
    Some(Item::Durable(entry)) => PullStep::Ready(Read::Durable(entry)),
    Some(Item::Fragment(body)) => PullStep::Ready(Read::Fragment(body)),
    None => match *phase {
      Phase::Open => PullStep::Ready(Read::CaughtUp),
      Phase::Draining => PullStep::Close,
    },
  })
}

fn apply_page<T: Copy, const LAG: usize>(
  slot: &mut Slot<T, LAG>,
  page: Option<Page<T>>,
) -> Result<Read<T>, Never> {
  match slot {
    Slot::Empty => Ok(Read::Unknown),
    Slot::Retired => Ok(Read::Closed),
    Slot::Durable { after, dirty } | Slot::Live { after, dirty, .. } => {
      apply_kept(after, dirty, page)
    }
  }
}

fn apply_kept<T: Copy>(
  after: &mut Sequence,
  dirty: &mut Flag,
  page: Option<Page<T>>,
) -> Result<Read<T>, Never> {
  Ok(match page {
    None => Read::Unknown,
    Some(Page::Gap { retained }) => Read::Gap { retained },
    Some(Page::CaughtUp) => {
      *dirty = Flag::Clear;

      Read::CaughtUp
    }
    Some(Page::Next(entry)) => {
      *after = entry.sequence;

      Read::Durable(entry)
    }
  })
}

fn retention(
  after: Sequence,
  oldest: Sequence,
  stored: u32,
  head: Sequence,
) -> Result<Retention, Never> {
  match stored {
    0 => caught_up(head, after),
    _ => held_back(oldest, after),
  }
}

fn caught_up(head: Sequence, after: Sequence) -> Result<Retention, Never> {
  Ok(match head.0.within_limits_subtract(after.0) {
    0 => Retention::Empty,
    _ => Retention::Gap,
  })
}

fn held_back(oldest: Sequence, after: Sequence) -> Result<Retention, Never> {
  Ok(match oldest.0.within_limits_subtract(after.0) {
    0 | 1 => Retention::Held,
    _ => Retention::Gap,
  })
}

fn next_entry<T: Copy, const LOG: usize>(
  log: &[Option<Entry<T>>; LOG],
  window: LogWindow,
  after: Sequence,
) -> Result<Option<Entry<T>>, Never> {
  let Ok(capacity) = width_of::<LOG>();

  for offset in 0..window.stored {
    let Ok(slot) = ring(Place {
      origin: window.origin,
      offset,
      capacity,
    });
    let Ok(at) = index(slot);

    match log.get(at).copied().flatten() {
      Some(entry) => match entry.sequence.0.cmp(&after.0) {
        Ordering::Greater => return Ok(Some(entry)),
        Ordering::Equal | Ordering::Less => {}
      },
      None => {}
    }
  }

  Ok(None)
}

fn ring(place: Place) -> Result<u32, Never> {
  let combined = place.origin.within_limits_add(place.offset);

  Ok(match place.capacity {
    0 => 0,
    _ => match combined.checked_rem(place.capacity) {
      Some(slot) => slot,
      None => 0,
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn follower_report<const FOLLOWERS: usize>(
    report: &Report<FOLLOWERS>,
    place: u32,
  ) -> Result<ReportFor, Never> {
    let Ok(at) = index(place);

    Ok(match report.followers.get(at) {
      Some(outcome) => *outcome,
      None => ReportFor::Absent,
    })
  }

  #[test]
  fn a_fragment_does_not_advance_the_cursor_or_appear_in_replay() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 4, 2, 4>::new();
    let reader = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    let live = feed.subscribe(Watch::Live {
      after: Sequence(0),
      limit: 4,
    })?;
    let Ok(fragment) = feed.publish(Notice::Fragment(9));
    assert_eq!(feed.head(), Ok(Sequence(0)));
    assert_eq!(follower_report(&fragment, 0), Ok(ReportFor::Unchanged));
    assert_eq!(follower_report(&fragment, 1), Ok(ReportFor::Queued));
    let Ok(durable) = feed.publish(Notice::Durable(3));
    assert_eq!(feed.head(), Ok(Sequence(1)));
    assert_eq!(follower_report(&durable, 0), Ok(ReportFor::Coalesced));
    let Ok(pulled) = feed.pull(live);
    assert_eq!(pulled, Read::Fragment(9));
    let Ok(again) = feed.pull(live);
    assert_eq!(
      again,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 3
      })
    );
    let Ok(replayed) = feed.replay(reader);
    assert_eq!(
      replayed,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 3
      })
    );
    let Ok(done) = feed.replay(reader);
    assert_eq!(done, Read::CaughtUp);
    let Ok(still) = feed.replay(live);
    assert_eq!(
      still,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 3
      })
    );
    Ok(())
  }

  #[test]
  fn a_full_follower_retires_alone_and_the_log_keeps_the_record() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 4, 3, 2>::new();
    let slow = feed.subscribe(Watch::Live {
      after: Sequence(0),
      limit: 1,
    })?;
    let fast = feed.subscribe(Watch::Live {
      after: Sequence(0),
      limit: 2,
    })?;
    let reader = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    let Ok(first) = feed.publish(Notice::Durable(1));
    assert_eq!(follower_report(&first, 0), Ok(ReportFor::Queued));
    assert_eq!(follower_report(&first, 1), Ok(ReportFor::Queued));
    let Ok(second) = feed.publish(Notice::Durable(2));
    assert_eq!(follower_report(&second, 0), Ok(ReportFor::Retired));
    assert_eq!(follower_report(&second, 1), Ok(ReportFor::Queued));
    assert_eq!(follower_report(&second, 2), Ok(ReportFor::Coalesced));
    let Ok(kept) = feed.pull(slow);
    assert_eq!(
      kept,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 1
      })
    );
    let Ok(closed) = feed.pull(slow);
    assert_eq!(closed, Read::Closed);
    let Ok(fast_first) = feed.pull(fast);
    let Ok(fast_second) = feed.pull(fast);
    assert_eq!(
      fast_first,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 1
      })
    );
    assert_eq!(
      fast_second,
      Read::Durable(Entry {
        sequence: Sequence(2),
        body: 2
      })
    );
    let Ok(one) = feed.replay(reader);
    let Ok(two) = feed.replay(reader);
    assert_eq!(
      one,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 1
      })
    );
    assert_eq!(
      two,
      Read::Durable(Entry {
        sequence: Sequence(2),
        body: 2
      })
    );
    Ok(())
  }

  #[test]
  fn a_commit_after_subscription_is_still_on_the_log() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 4, 1, 1>::new();
    let Ok(head) = feed.head();
    let reader = feed.subscribe(Watch::Durable { after: head })?;
    let Ok(first) = feed.publish(Notice::Durable(7));
    assert_eq!(follower_report(&first, 0), Ok(ReportFor::Coalesced));
    let Ok(seen) = feed.replay(reader);
    assert_eq!(
      seen,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 7
      })
    );
    let Ok(second) = feed.publish(Notice::Durable(8));
    assert_eq!(follower_report(&second, 0), Ok(ReportFor::Coalesced));
    let Ok(next) = feed.replay(reader);
    assert_eq!(
      next,
      Read::Durable(Entry {
        sequence: Sequence(2),
        body: 8
      })
    );
    Ok(())
  }

  #[test]
  fn two_commits_coalesce_into_one_wake_and_replay_in_order() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 4, 1, 1>::new();
    let reader = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    let Ok(_) = feed.publish(Notice::Durable(1));
    let Ok(_) = feed.publish(Notice::Durable(2));
    assert_eq!(feed.interest(reader), Ok(Interest::Pending));
    let Ok(first) = feed.replay(reader);
    assert_eq!(
      first,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 1
      })
    );
    assert_eq!(feed.interest(reader), Ok(Interest::Pending));
    let Ok(second) = feed.replay(reader);
    assert_eq!(
      second,
      Read::Durable(Entry {
        sequence: Sequence(2),
        body: 2
      })
    );
    let Ok(done) = feed.replay(reader);
    assert_eq!(done, Read::CaughtUp);
    assert_eq!(feed.interest(reader), Ok(Interest::Clear));
    Ok(())
  }

  #[test]
  fn a_dropped_record_is_a_gap_until_the_follower_rescans() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 1, 2, 1>::new();
    let early = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    let Ok(_) = feed.publish(Notice::Durable(1));
    let Ok(_) = feed.publish(Notice::Durable(2));
    let Ok(missed) = feed.replay(early);
    assert_eq!(
      missed,
      Read::Gap {
        retained: Sequence(2)
      }
    );
    let restart = feed.rescan(early)?;
    assert_eq!(restart, Sequence(1));
    let Ok(retained) = feed.replay(early);
    assert_eq!(
      retained,
      Read::Durable(Entry {
        sequence: Sequence(2),
        body: 2
      })
    );
    let Ok(head) = feed.head();
    let late = feed.subscribe(Watch::Durable { after: head })?;
    let Ok(caught) = feed.replay(late);
    assert_eq!(caught, Read::CaughtUp);
    let Ok(_) = feed.publish(Notice::Durable(3));
    let Ok(onward) = feed.replay(late);
    assert_eq!(
      onward,
      Read::Durable(Entry {
        sequence: Sequence(3),
        body: 3
      })
    );
    Ok(())
  }

  #[test]
  fn closing_a_follower_retires_it_and_leaves_the_log() -> Result<(), Fault> {
    let Ok(mut feed) = Feed::<u8, 2, 2, 1>::new();
    let reader = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    let other = feed.subscribe(Watch::Durable { after: Sequence(0) })?;
    feed.close(reader)?;
    let Ok(_) = feed.publish(Notice::Durable(4));
    let Ok(closed) = feed.replay(reader);
    assert_eq!(closed, Read::Closed);
    let Ok(kept) = feed.replay(other);
    assert_eq!(
      kept,
      Read::Durable(Entry {
        sequence: Sequence(1),
        body: 4
      })
    );
    assert_eq!(feed.close(reader), Ok(()));
    Ok(())
  }
}
