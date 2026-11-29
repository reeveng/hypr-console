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
//! The shuffle is seeded so a test can press it. What seeds it is the clock, at
//! the call site: a player that shuffled the same way every morning would be
//! worse than one no one can check.

use crate::queue::Placement;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use std::path::{Path, PathBuf};

const THE_FRONT_OF_THE_LIST: u32 = 0;

const NOTHING_TO_CHOOSE_FROM: u64 = 0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
  #[default]
  Any,
  AsListed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Over {
  On,
  Again,
  #[default]
  Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
  Yes,
  No,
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
  songs: Vec<PathBuf>,
  order: Vec<u32>,
  at: u32,
  ordered: Order,
  over: Over,
  context: Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
      songs,
      order,
      at: 0,
      ordered: Order::AsListed,
      over: Over::default(),
      context: Context::Library,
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
    let (ordered, over) = match self.context {
      Context::Library => (self.ordered, self.over),
      Context::Album | Context::OrderedTracks => (Order::default(), Over::default()),
    };
    let Ok(mut list) = Self::opened(songs, song);
    let Ok(()) = list.shuffling(ordered, seed);
    list.over = over;

    match ordered {
      Order::Any => {
        let Ok(at) = index(list.at);
        list.order.rotate_left(at);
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
    let Ok(list) = Self::opened(songs, song);

    Ok(Self {
      over: Over::On,
      context,
      ..list
    })
  }

  pub(crate) fn context(&self) -> Result<Context, Never> {
    Ok(self.context)
  }

  #[must_use]
  pub(crate) fn checkpoint(&self) -> Result<SavedQueue, Never> {
    Ok(SavedQueue {
      songs: self.songs.clone(),
      order: self.order.clone(),
      ordered: self.ordered,
      over: self.over,
      context: self.context,
    })
  }

  #[must_use]
  pub(crate) fn restored(saved: SavedQueue, was: &Path) -> Result<Option<Self>, Never> {
    let mut slots = Vec::with_capacity(saved.songs.len());
    let mut songs = Vec::new();

    for song in saved.songs {
      match song
        .is_absolute()
        .then_some(())
        .and_then(|()| match song.metadata() {
          Ok(info) => info.is_file().then_some(()),
          Err(_unavailable) => None,
        }) {
        Some(()) => {
          let Ok(position) = fitted::<_, u32>(songs.len());
          slots.push(Some(position));
          songs.push(song);
        }
        None => slots.push(None),
      }
    }

    match { ::core::primitive::bool::then_some(songs.is_empty(), ()) } {
      ::core::option::Option::Some(()) => {
        return Ok(None);
      }
      ::core::option::Option::None => {}
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut order = Vec::new();

    for old in saved.order {
      let Ok(position) = index(old);
      let new = match slots.get(position) {
        Some(Some(new)) => *new,
        Some(None) | None => continue,
      };

      match seen.insert(new).then_some(()) {
        Some(()) => order.push(new),
        None => {}
      }
    }

    match { ::core::primitive::bool::then_some(order.len() != songs.len(), ()) } {
      ::core::option::Option::Some(()) => {
        return Ok(None);
      }
      ::core::option::Option::None => {}
    }

    let mut playlist = Self {
      songs,
      order,
      at: 0,
      ordered: saved.ordered,
      over: saved.over,
      context: saved.context,
    };
    let Ok(at) = playlist.position_of(was);
    playlist.at = at;

    Ok(Some(playlist))
  }

  pub fn song(&self) -> Result<Option<&Path>, Never> {
    let Ok(at) = index(self.at);

    Ok(
      self
        .order
        .get(at)
        .and_then(|held| {
          let Ok(held_2) = index(*held);

          self.songs.get(held_2)
        })
        .map(PathBuf::as_path),
    )
  }

  fn at_position(&self, position: u32) -> Result<Option<u32>, Never> {
    let Ok(index) = index(position);

    Ok(self.order.get(index).copied())
  }

  pub(crate) fn upcoming(&self) -> Result<Vec<(u32, &Path)>, Never> {
    let Ok(end) = fitted::<_, u32>(self.order.len());
    let wrap = match self.over {
      Over::Round => self.at,
      Over::On | Over::Again => 0,
    };

    Ok(
      (self.at..end)
        .chain(0..wrap)
        .filter_map(|position| {
          let Ok(queued) = self.at_position(position);
          let slot = queued?;
          let Ok(song_index) = index(slot);

          self
            .songs
            .get(song_index)
            .map(|song| (position, song.as_path()))
        })
        .collect(),
    )
  }

  pub(crate) fn jump(&mut self, position: u32) -> Result<Moved, Never> {
    let Ok(found) = self.at_position(position);

    match found {
      Some(_) => {
        self.at = position;

        Ok(Moved::Yes)
      }
      None => Ok(Moved::No),
    }
  }

  pub(crate) fn insert(&mut self, path: PathBuf, placement: Placement) -> Result<Moved, Never> {
    let previous = (0_u32..).zip(&self.order).find_map(|(position, slot)| {
      let Ok(index) = index(*slot);

      self
        .songs
        .get(index)
        .filter(|queued| **queued == path)
        .map(|_| position)
    });

    match previous {
      Some(position) => match (position == self.at).then_some(()) {
        Some(()) => return Ok(Moved::No),
        None => {
          let Ok(()) = self.remove(position);
        }
      },
      None => {}
    }

    let Ok(current) = self.at_position(self.at);
    let Ok(end) = fitted::<_, u32>(self.songs.len());
    let (at, slot) = match (placement, current) {
      (Placement::Next, Some(slot)) => (self.at.saturating_add(1), slot.saturating_add(1)),
      (Placement::Last, _) | (Placement::Next, None) => (end, end),
    };
    let Ok(position) = index(at);
    let Ok(insertion) = index(slot);
    let following = self.order.split_off(position);

    for held in &mut self.order {
      let Ok(shifted_entry) = shifted(*held, Insertion(slot));
      *held = shifted_entry;
    }

    self.order.push(slot);
    self.order.extend(following.into_iter().map(|held| {
      let Ok(shifted_entry) = shifted(held, Insertion(slot));

      shifted_entry
    }));
    let songs = self.songs.split_off(insertion);
    self.songs.push(path);
    self.songs.extend(songs);
    self.context = match self.context {
      Context::Library => Context::Library,
      Context::Album | Context::OrderedTracks => Context::OrderedTracks,
    };

    Ok(match current {
      Some(_) => Moved::No,
      None => Moved::Yes,
    })
  }

  pub(crate) fn remove(&mut self, position: u32) -> Result<(), Never> {
    let Ok(removed) = self.at_position(position);

    let slot = match (removed, (position == self.at).then_some(())) {
      (Some(slot), None) => slot,
      (None, _) | (Some(_), Some(())) => return Ok(()),
    };

    self.order = (0_u32..)
      .zip(std::mem::take(&mut self.order))
      .filter(|(at, _)| *at != position)
      .map(|(_, held)| match (held > slot).then_some(()) {
        Some(()) => held.saturating_sub(1),
        None => held,
      })
      .collect();
    self.songs = (0_u32..)
      .zip(std::mem::take(&mut self.songs))
      .filter_map(|(at, song)| (at != slot).then_some(song))
      .collect();
    self.at = match (position < self.at).then_some(()) {
      Some(()) => self.at.saturating_sub(1),
      None => self.at,
    };

    Ok(())
  }

  pub fn ordering(&self) -> Result<Order, Never> {
    Ok(self.ordered)
  }

  pub fn repeating(&self) -> Result<Over, Never> {
    Ok(self.over)
  }

  pub fn onward(&mut self) -> Result<Moved, Never> {
    match ::core::primitive::bool::then_some(self.order.is_empty(), ()) {
      ::core::option::Option::Some(()) => return Ok(Moved::No),
      ::core::option::Option::None => {}
    }

    let Ok(many) = fitted::<_, u32>(self.order.len());
    let last = many.saturating_sub(1);

    match ::core::primitive::bool::then_some(self.at < last, ()) {
      ::core::option::Option::Some(()) => {
        self.at = self.at.saturating_add(1);

        Ok(Moved::Yes)
      }
      ::core::option::Option::None => self.round_to(0),
    }
  }

  pub fn back(&mut self) -> Result<Moved, Never> {
    match ::core::primitive::bool::then_some(self.order.is_empty(), ()) {
      ::core::option::Option::Some(()) => return Ok(Moved::No),
      ::core::option::Option::None => {}
    }

    match ::core::primitive::bool::then_some(self.at > 0, ()) {
      ::core::option::Option::Some(()) => {
        self.at = self.at.saturating_sub(1);

        Ok(Moved::Yes)
      }
      ::core::option::Option::None => {
        let Ok(many) = fitted::<_, u32>(self.order.len());

        self.round_to(many.saturating_sub(1))
      }
    }
  }

  pub fn finished(&mut self) -> Result<Moved, Never> {
    match ::core::primitive::bool::then_some(self.order.is_empty(), ()) {
      ::core::option::Option::Some(()) => return Ok(Moved::No),
      ::core::option::Option::None => {}
    }

    match self.over {
      Over::Again => Ok(Moved::Yes),
      Over::Round | Over::On => self.onward(),
    }
  }

  pub fn shuffling(&mut self, order: Order, seed: u64) -> Result<(), Never> {
    let Ok(playing) = self.song();
    let held = playing.map(Path::to_path_buf);

    let Ok(many) = fitted::<_, u32>(self.songs.len());
    let Ok(ordered) = match order {
      Order::AsListed => listed(many),
      Order::Any => shuffled(many, seed),
    };

    self.order = ordered;
    self.ordered = order;

    let Ok(at) = match held {
      Some(song) => self.position_of(&song),
      None => Ok(0),
    };

    self.at = at;

    Ok(())
  }

  pub fn repeat(&mut self, over: Over) -> Result<(), Never> {
    self.over = over;

    Ok(())
  }

  fn round_to(&mut self, at: u32) -> Result<Moved, Never> {
    match self.over {
      Over::Round | Over::Again => {
        self.at = at;

        Ok(Moved::Yes)
      }
      Over::On => Ok(Moved::No),
    }
  }

  fn position_of(&self, song: &Path) -> Result<u32, Never> {
    let found = (0..).zip(&self.order).find(|(_, held)| {
      let Ok(held_2) = index(**held);

      self.songs.get(held_2).map(PathBuf::as_path) == Some(song)
    });

    Ok(match found {
      Some((at, _)) => at,
      None => THE_FRONT_OF_THE_LIST,
    })
  }
}

struct Insertion(u32);

fn shifted(held: u32, insertion: Insertion) -> Result<u32, Never> {
  Ok(match (held >= insertion.0).then_some(()) {
    Some(()) => held.saturating_add(1),
    None => held,
  })
}

fn listed(songs: u32) -> Result<Vec<u32>, Never> {
  Ok((0..songs).collect())
}

fn shuffled(songs: u32, seed: u64) -> Result<Vec<u32>, Never> {
  let Ok(mut order) = listed(songs);
  let Ok(mut rolling) = Rolling::from(seed);

  for at in (1..songs).rev() {
    let Ok(other) = rolling.under(at.saturating_add(1));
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
    assert_ne!(first.order, second.order);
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
