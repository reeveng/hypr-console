//! The order songs play in, and where in that order we are.
//!
//! Every fault this desktop has watched in kew came out of one arrangement: two
//! lists that had to agree, and nothing that made them. Filling the library
//! into the playing list left the unshuffled list it restores from empty, so
//! pressing shuffle off copied nothing over the library. The restore then freed
//! every node of the playing list under the thread that answers the bus, the
//! song playing among them, which read as a crash or as a dead queue depending
//! on when the other thread looked. And a toggle marked the next song as
//! needing working out, so the press arriving before the working out was
//! dropped, and a button that does nothing on a handheld reads as a button that
//! is broken.
//!
//! There is one list here and it is never reordered. `songs` is the library in
//! the order it was read, `order` is a permutation of positions into it, and
//! `at` is where in that permutation we are. Shuffling builds a new permutation
//! and unshuffling builds the identity one; neither moves a song and neither
//! frees one. The song playing cannot be lost by a toggle, because the toggle
//! ends by finding where that song went, and the press after a toggle moves
//! because nothing was left over to work out.
//!
//! A press of next and a song reaching its own end are different questions, and
//! they are asked separately. [`Playlist::onward`] is the button, and always
//! leaves the song it was on; [`Playlist::finished`] is the song ending, and is
//! the only one [`Over::Again`] means anything to. Answering both down one path
//! is how repeating a track comes to eat the button.
//!
//! The caller supplies the shuffle seed. The player draws it from the host, and
//! a test can replay the shuffle with a fixed seed.

use crate::bookmark::QueueSaved;
use crate::queue::Placement;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

const THE_FRONT_OF_THE_LIST: u32 = 0;

const NOTHING_TO_CHOOSE_FROM: u64 = 0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
  #[default]
  Any,
  AsListed,
}

impl From<bool> for Order {
  fn from(shuffle: bool) -> Self {
    match shuffle {
      true => Self::Any,
      false => Self::AsListed,
    }
  }
}

pub use console_music_client::answers::Over;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
  Yes,
  No,
}

impl From<bool> for Moved {
  fn from(moved: bool) -> Self {
    match moved {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Context {
  #[default]
  Library,
  Album,
  OrderedTracks,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlist {
  queue: SavedQueue,
  at: u32,
  saved: QueueSaved,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SavedQueue {
  pub songs: Vec<PathBuf>,
  pub order: Vec<u32>,
  pub ordered: Order,
  pub over: Over,
  pub context: Context,
}

impl Playlist {
  pub fn of(songs: Vec<PathBuf>) -> Result<Playlist, Never> {
    let Ok(many) = fitted::<_, u32>(songs.len());
    let Ok(order) = listed(many);

    Ok(Playlist {
      queue: SavedQueue {
        songs,
        order,
        ordered: Order::AsListed,
        ..SavedQueue::default()
      },
      at: 0,
      saved: QueueSaved::No,
    })
  }

  pub fn opened(songs: Vec<PathBuf>, song: &Path) -> Result<Playlist, Never> {
    let held = Playlist::of(songs)?;
    let Ok(at) = held.position_of(song);

    Ok(Playlist { at, ..held })
  }

  pub(crate) fn open_library(
    &self,
    songs: Vec<PathBuf>,
    song: &Path,
    seed: u64,
  ) -> Result<Self, Never> {
    let (ordered, over) = match self.queue.context {
      Context::Library => (self.queue.ordered, self.queue.over),
      Context::Album | Context::OrderedTracks => (Order::default(), Over::default()),
    };
    let Ok(mut list) = Self::opened(songs, song);
    list.queue.over = over;

    match ordered {
      Order::Any => {
        let Ok(()) = list.shuffling(ordered, seed);
        let Ok(at) = index(list.at);
        list.queue.order.rotate_left(at);
        list.at = THE_FRONT_OF_THE_LIST;
      }
      Order::AsListed => {}
    }

    Ok(list)
  }

  pub(crate) fn sequence(
    songs: Vec<PathBuf>,
    song: &Path,
    context: Context,
  ) -> Result<Playlist, Never> {
    let Ok(mut list) = Self::opened(songs, song);
    list.queue.over = Over::On;
    list.queue.context = context;

    Ok(list)
  }

  pub(crate) fn context(&self) -> Result<Context, Never> {
    Ok(self.queue.context)
  }

  pub(crate) fn tracks(&self) -> Result<&[PathBuf], Never> {
    Ok(&self.queue.songs)
  }

  #[doc = "Playback position is saved separately. Moving through a saved queue"]
  #[doc = "must not clone or compare the tracks, even when a write is retried."]
  pub(crate) fn pending_checkpoint(&self) -> Result<Option<&SavedQueue>, Never> {
    Ok(match self.saved {
      QueueSaved::Yes => None,
      QueueSaved::No => Some(&self.queue),
    })
  }

  pub(crate) fn recorded(&mut self, saved: QueueSaved) -> Result<(), Never> {
    self.saved = saved;
    Ok(())
  }

  #[must_use]
  pub(crate) fn restored(saved: SavedQueue, was: &Path) -> Result<Option<Self>, Never> {
    let mut slots = Vec::with_capacity(saved.songs.len());
    let mut songs = Vec::new();

    for song in saved.songs {
      let Ok(()) = keep_available(song, &mut slots, &mut songs);
    }

    match songs.as_slice() {
      [] => {
        return Ok(None);
      }
      [_first, ..] => {}
    }

    let Ok(order) = restored_order(&saved.order, &slots);

    match order.len().cmp(&songs.len()) {
      Ordering::Less | Ordering::Greater => {
        return Ok(None);
      }
      Ordering::Equal => {}
    }

    let mut playlist = Self {
      queue: SavedQueue {
        songs,
        order,
        ..saved
      },
      at: 0,
      saved: QueueSaved::Yes,
    };
    let Ok(at) = playlist.position_of(was);
    playlist.at = at;

    Ok(Some(playlist))
  }

  pub fn song(&self) -> Result<Option<&Path>, Never> {
    let Ok(at) = index(self.at);

    Ok(
      self
        .queue
        .order
        .get(at)
        .and_then(|held| {
          let Ok(held_2) = index(*held);

          self.queue.songs.get(held_2)
        })
        .map(PathBuf::as_path),
    )
  }

  fn at_position(&self, position: u32) -> Result<Option<u32>, Never> {
    let Ok(index) = index(position);

    Ok(self.queue.order.get(index).copied())
  }

  pub(crate) fn upcoming(&self) -> Result<impl Iterator<Item = (u32, &Path)>, Never> {
    let Ok(end) = fitted::<_, u32>(self.queue.order.len());
    let wrap = match self.queue.over {
      Over::Round => self.at,
      Over::On | Over::Again => 0,
    };

    Ok((self.at..end).chain(0..wrap).flat_map(|position| {
      let Ok(queued) = self.at_position(position);
      let slot = queued?;
      let Ok(song_index) = index(slot);

      self
        .queue
        .songs
        .get(song_index)
        .map(|song| (position, song.as_path()))
    }))
  }

  pub(crate) fn jump(&mut self, position: u32) -> Result<Moved, Never> {
    let Ok(found) = self.at_position(position);

    let moved = Moved::from(found.is_some());

    match moved {
      Moved::Yes => {
        self.at = position;
      }
      Moved::No => {}
    }

    Ok(moved)
  }

  pub(crate) fn insert(&mut self, path: PathBuf, placement: Placement) -> Result<Moved, Never> {
    let previous = (0_u32..)
      .zip(&self.queue.order)
      .find_map(|(position, slot)| {
        let Ok(index) = index(*slot);

        self
          .queue
          .songs
          .get(index)
          .reject(|queued| **queued != path)
          .map(|_| position)
      });

    let Ok(keep) = drop_previous(self, previous);

    match keep {
      KeepGoing::No => return Ok(Moved::No),
      KeepGoing::Yes => {}
    }

    place_new(self, path, placement)
  }

  pub(crate) fn remove(&mut self, position: u32) -> Result<(), Never> {
    let Ok(removed) = self.at_position(position);

    let slot = match (removed, (position == self.at).then_some(())) {
      (Some(slot), None) => slot,
      (None, _) | (Some(_), Some(())) => return Ok(()),
    };

    drop_slot(self, position, Removal(slot))
  }

  pub fn ordering(&self) -> Result<Order, Never> {
    Ok(self.queue.ordered)
  }

  pub fn repeating(&self) -> Result<Over, Never> {
    Ok(self.queue.over)
  }

  pub fn onward(&mut self) -> Result<Moved, Never> {
    match self.queue.order.len() {
      0 => return Ok(Moved::No),
      1.. => {}
    }

    let Ok(many) = fitted::<_, u32>(self.queue.order.len());
    let last = many.within_limits_subtract(1);

    match self.at.cmp(&last) {
      Ordering::Less => {
        self.at = self.at.within_limits_add(1);

        Ok(Moved::Yes)
      }
      Ordering::Greater | Ordering::Equal => self.round_to(0),
    }
  }

  pub fn back(&mut self) -> Result<Moved, Never> {
    match self.queue.order.len() {
      0 => return Ok(Moved::No),
      1.. => {}
    }

    match self.at {
      1.. => {
        self.at = self.at.within_limits_subtract(1);

        Ok(Moved::Yes)
      }
      0 => {
        let Ok(many) = fitted::<_, u32>(self.queue.order.len());

        self.round_to(many.within_limits_subtract(1))
      }
    }
  }

  pub fn finished(&mut self) -> Result<Moved, Never> {
    match self.queue.order.len() {
      0 => return Ok(Moved::No),
      1.. => {}
    }

    match self.queue.over {
      Over::Again => Ok(Moved::Yes),
      Over::Round | Over::On => self.onward(),
    }
  }

  pub fn shuffling(&mut self, order: Order, seed: u64) -> Result<(), Never> {
    let Ok(playing) = self.song();
    let held = playing.map(Path::to_path_buf);

    let Ok(many) = fitted::<_, u32>(self.queue.songs.len());
    let Ok(ordered) = match order {
      Order::AsListed => listed(many),
      Order::Any => shuffled(many, seed),
    };

    self.saved = QueueSaved::No;
    self.queue.order = ordered;
    self.queue.ordered = order;

    let Ok(at) = match held {
      Some(song) => self.position_of(&song),
      None => Ok(0),
    };

    self.at = at;

    Ok(())
  }

  pub fn repeat(&mut self, over: Over) -> Result<(), Never> {
    self.saved = match (self.saved, self.queue.over == over) {
      (QueueSaved::Yes, true) => QueueSaved::Yes,
      (QueueSaved::Yes, false) | (QueueSaved::No, _) => QueueSaved::No,
    };
    self.queue.over = over;

    Ok(())
  }

  fn round_to(&mut self, at: u32) -> Result<Moved, Never> {
    match self.queue.over {
      Over::Round | Over::Again => {
        self.at = at;

        Ok(Moved::Yes)
      }
      Over::On => Ok(Moved::No),
    }
  }

  fn position_of(&self, song: &Path) -> Result<u32, Never> {
    let found = (0..).zip(&self.queue.order).find(|(_, held)| {
      let Ok(held_2) = index(**held);

      self.queue.songs.get(held_2).map(PathBuf::as_path) == Some(song)
    });

    Ok(match found {
      Some((at, _)) => at,
      None => THE_FRONT_OF_THE_LIST,
    })
  }
}

struct Insertion(u32);

enum KeepGoing {
  Yes,
  No,
}

fn keep_available(
  song: PathBuf,
  slots: &mut Vec<Option<u32>>,
  songs: &mut Vec<PathBuf>,
) -> Result<(), Never> {
  match Some(song)
    .reject(|path| !path.is_absolute())
    .reject(|path| {
      !console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&path),
      )
      .is_ok_and(|info| info.is_file())
    }) {
    Some(available) => {
      let Ok(position) = fitted::<_, u32>(songs.len());
      slots.push(Some(position));
      songs.push(available);
    }
    None => slots.push(None),
  }

  Ok(())
}

fn restored_order(saved: &[u32], slots: &[Option<u32>]) -> Result<Vec<u32>, Never> {
  let mut seen = std::collections::BTreeSet::new();
  let mut order = Vec::new();

  for old in saved {
    let Ok(()) = push_restored(*old, slots, &mut seen, &mut order);
  }

  Ok(order)
}

fn push_restored(
  old: u32,
  slots: &[Option<u32>],
  seen: &mut std::collections::BTreeSet<u32>,
  order: &mut Vec<u32>,
) -> Result<(), Never> {
  let Ok(position) = index(old);
  let new = match slots.get(position) {
    Some(Some(new)) => *new,
    Some(None) | None => return Ok(()),
  };

  order.extend(seen.insert(new).then_some(new));

  Ok(())
}

fn drop_previous(list: &mut Playlist, previous: Option<u32>) -> Result<KeepGoing, Never> {
  match previous {
    Some(position) => drop_if_elsewhere(list, position),
    None => Ok(KeepGoing::Yes),
  }
}

fn drop_if_elsewhere(list: &mut Playlist, position: u32) -> Result<KeepGoing, Never> {
  match position.cmp(&list.at) {
    Ordering::Equal => Ok(KeepGoing::No),
    Ordering::Less | Ordering::Greater => {
      let Ok(()) = list.remove(position);

      Ok(KeepGoing::Yes)
    }
  }
}

fn place_new(list: &mut Playlist, path: PathBuf, placement: Placement) -> Result<Moved, Never> {
  let Ok(current) = list.at_position(list.at);
  let Ok((at, slot)) = insertion_at(placement, current, list);
  let Ok(position) = index(at);
  let Ok(insertion) = index(slot);
  list.saved = QueueSaved::No;
  let following = list.queue.order.split_off(position);
  let Ok(()) = shift_held(&mut list.queue.order, slot);

  list.queue.order.push(slot);
  list.queue.order.extend(following.into_iter().map(|held| {
    let Ok(shifted_entry) = shifted(held, Insertion(slot));

    shifted_entry
  }));
  let songs = list.queue.songs.split_off(insertion);
  list.queue.songs.push(path);
  list.queue.songs.extend(songs);
  list.queue.context = match list.queue.context {
    Context::Library => Context::Library,
    Context::Album | Context::OrderedTracks => Context::OrderedTracks,
  };

  Ok(Moved::from(current.is_none()))
}

fn insertion_at(
  placement: Placement,
  current: Option<u32>,
  list: &Playlist,
) -> Result<(u32, u32), Never> {
  let Ok(end) = fitted::<_, u32>(list.queue.songs.len());
  let at = list.at;

  Ok(match (placement, current) {
    (Placement::Next, Some(slot)) => (at.within_limits_add(1), slot.within_limits_add(1)),
    (Placement::Last, _) | (Placement::Next, None) => (end, end),
  })
}

fn shift_held(order: &mut [u32], slot: u32) -> Result<(), Never> {
  for held in order {
    let Ok(shifted_entry) = shifted(*held, Insertion(slot));
    *held = shifted_entry;
  }

  Ok(())
}

struct Removal(u32);

fn drop_slot(list: &mut Playlist, position: u32, Removal(slot): Removal) -> Result<(), Never> {
  list.saved = QueueSaved::No;
  list.queue.order = (0_u32..)
    .zip(std::mem::take(&mut list.queue.order))
    .reject(|(at, _)| *at == position)
    .map(|(_, held)| {
      let Ok(shifted_entry) = after_removed(held, Removal(slot));

      shifted_entry
    })
    .collect();
  list.queue.songs = (0_u32..)
    .zip(std::mem::take(&mut list.queue.songs))
    .flat_map(|(at, song)| (at != slot).then_some(song))
    .collect();
  list.at = match position.cmp(&list.at) {
    Ordering::Less => list.at.within_limits_subtract(1),
    Ordering::Equal | Ordering::Greater => list.at,
  };

  Ok(())
}

fn after_removed(held: u32, Removal(slot): Removal) -> Result<u32, Never> {
  Ok(match held.cmp(&slot) {
    Ordering::Greater => held.within_limits_subtract(1),
    Ordering::Less | Ordering::Equal => held,
  })
}

fn shifted(held: u32, insertion: Insertion) -> Result<u32, Never> {
  Ok(match held.cmp(&insertion.0) {
    Ordering::Greater | Ordering::Equal => held.within_limits_add(1),
    Ordering::Less => held,
  })
}

fn listed(songs: u32) -> Result<Vec<u32>, Never> {
  Ok((0..songs).collect())
}

fn shuffled(songs: u32, seed: u64) -> Result<Vec<u32>, Never> {
  let Ok(mut order) = listed(songs);
  let Ok(mut rolling) = Rolling::from(seed);

  for at in (1..songs).rev() {
    let Ok(other) = rolling.under(at.within_limits_add(1));
    let Ok(here) = index(at);
    let Ok(there) = index(other);

    match order.split_at_mut_checked(here) {
      Some((before, remaining)) => match (before.get_mut(there), remaining.first_mut()) {
        (Some(other_song), Some(this_song)) => std::mem::swap(other_song, this_song),
        (None, _) | (_, None) => {}
      },
      None => {}
    }
  }

  Ok(order)
}

struct Rolling(u64);

impl Rolling {
  fn from(seed: u64) -> Result<Rolling, Never> {
    Ok(Rolling(seed | 1))
  }

  fn rolled(&mut self) -> Result<u64, Never> {
    let mut held = self.0;

    held ^= held.wrapping_shr(12);
    held ^= held.wrapping_shl(25);
    held ^= held.wrapping_shr(27);
    self.0 = held;

    Ok(held.wrapping_mul(0x2545_F491_4F6C_DD1D))
  }

  fn under(&mut self, bound: u32) -> Result<u32, Never> {
    let Ok(rolled) = self.rolled();
    let held = u64::from(bound);
    let under = match rolled.checked_rem(held) {
      Some(under) => under,
      None => NOTHING_TO_CHOOSE_FROM,
    };

    fitted::<u64, u32>(under)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_saves_retry_and_only_queue_changes_need_another_checkpoint() {
    let Ok(mut list) = Playlist::of(vec![PathBuf::from("a"), PathBuf::from("b")]);
    let Ok(pending) = list.pending_checkpoint();
    assert!(pending.is_some());
    let Ok(()) = list.recorded(QueueSaved::No);
    let Ok(_moved) = list.onward();
    let Ok(retry) = list.pending_checkpoint();
    assert!(retry.is_some());
    let Ok(()) = list.recorded(QueueSaved::Yes);
    let Ok(_jumped) = list.jump(0);
    let Ok(()) = list.remove(0);
    assert_eq!(list.pending_checkpoint(), Ok(None));
    let Ok(()) = list.repeat(Over::Again);
    let Ok(changed) = list.pending_checkpoint();
    assert_eq!(changed.map(|queue| queue.over), Some(Over::Again));
    let Ok(()) = list.recorded(QueueSaved::Yes);
    let Ok(()) = list.remove(1);
    let Ok(shorter) = list.pending_checkpoint();
    assert_eq!(shorter.map(|queue| queue.songs.len()), Some(1));
    let Ok(()) = list.recorded(QueueSaved::Yes);
    let Ok(_moved) = list.insert(PathBuf::from("c"), Placement::Next);
    let Ok(longer) = list.pending_checkpoint();
    assert_eq!(longer.map(|queue| queue.songs.len()), Some(2));
    let Ok(()) = list.recorded(QueueSaved::Yes);
    let Ok(()) = list.shuffling(Order::Any, 7);
    let Ok(shuffled) = list.pending_checkpoint();
    assert_eq!(shuffled.map(|queue| queue.ordered), Some(Order::Any));
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_tracks_and_transitions() {
    let songs = (0..1_000_000)
      .map(|id| PathBuf::from(format!("track-{id}.opus")))
      .collect();
    let Ok(mut list) = Playlist::of(songs);
    let Ok(()) = list.repeat(Over::Round);
    let Ok(()) = list.recorded(QueueSaved::Yes);

    for _ in 0..1_000_000 {
      assert_eq!(std::hint::black_box(&mut list).finished(), Ok(Moved::Yes));
      assert_eq!(list.pending_checkpoint(), Ok(None));
    }

    assert_eq!(list.song(), Ok(Some(Path::new("track-0.opus"))));
    assert_eq!(list.jump(999_999), Ok(Moved::Yes));
    let Ok(mut upcoming) = list.upcoming();
    assert_eq!(
      upcoming.next(),
      Some((999_999, Path::new("track-999999.opus")))
    );
    assert_eq!(upcoming.next(), Some((0, Path::new("track-0.opus"))));
    assert_eq!(upcoming.count(), 999_998);
  }

  #[test]
  fn a_new_library_shuffles_after_the_selected_track_and_repeats_the_queue() {
    let songs: Vec<_> = ["a", "b", "c", "d", "e", "f"]
      .into_iter()
      .map(PathBuf::from)
      .collect();
    let picked = Path::new("c");
    let player = Playlist::default();
    let Ok(mut first) = player.open_library(songs.clone(), picked, 7);
    let Ok(second) = player.open_library(songs, picked, 99);

    assert_eq!(first.ordering(), Ok(Order::Any));
    assert_eq!(first.repeating(), Ok(Over::Round));
    assert_eq!(first.song(), Ok(Some(picked)));
    assert_ne!(first.queue.order, second.queue.order);
    let mut played = Vec::new();

    for _ in 0..6 {
      let Ok(song) = first.song();
      played.push(song.map(Path::to_path_buf));
      assert_eq!(first.finished(), Ok(Moved::Yes));
    }

    played.sort();
    assert_eq!(
      played,
      ["a", "b", "c", "d", "e", "f"].map(|name| Some(PathBuf::from(name)))
    );
    assert_eq!(first.song(), Ok(Some(picked)));
  }

  #[test]
  fn reopening_a_library_respects_its_current_playback_modes() {
    let songs = vec![PathBuf::from("a"), PathBuf::from("b")];
    let mut player = Playlist::default();
    let Ok(()) = player.shuffling(Order::AsListed, 7);
    let Ok(()) = player.repeat(Over::On);
    let Ok(mut list) = player.open_library(songs, Path::new("b"), 99);

    assert_eq!(list.ordering(), Ok(Order::AsListed));
    assert_eq!(list.repeating(), Ok(Over::On));
    assert_eq!(list.song(), Ok(Some(Path::new("b"))));
    assert_eq!(list.finished(), Ok(Moved::No));
  }
}
