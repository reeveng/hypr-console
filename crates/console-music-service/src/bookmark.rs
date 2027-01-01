//! The song that was playing, kept, so a player that starts has one.
//!
//! A music player that comes up with nothing in it asks a person to go and find
//! something before it will make a sound, every time, including the times they
//! only wanted to carry on with what they were already listening to. What was
//! playing is the one thing the machine knows and the person would have to
//! remember, so it is written down: the song, and how far into it the last
//! press left off.
//!
//! **Nothing plays by itself.** What is put back is a song loaded and paused at
//! its offset, never a sound out of a device someone has just switched on. So
//! the panel comes up with a card on it and the play button does what it says,
//! which is the whole of what "there is always a song" has to mean on a machine
//! that lives in a bag.
//!
//! The playhead is refreshed during playback and when the session asks for a
//! final checkpoint. The queue, shuffle order and repeat mode are written
//! separately when they change so saving the playhead stays small.
//!
//! A song that has been moved or deleted since is not put back and is not a
//! fault: the note is what was true, and the library is what is true now.

use std::path::{Path, PathBuf};

use crate::playlist::{Context, Order, Over, SavedQueue};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Stored, Writer};
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces, Locations};

use console_music_client::NOTE;

const QUEUE: &str = "music-player.queue";

pub const UNDER: &str = "playing";

pub const SONG: &str = "song";

pub const AT: &str = "at";

#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
  pub song: PathBuf,
  pub at: crate::Seconds,
}

pub trait BookmarkStorage {
  type Places: Locations;
  type Files: Reader + Writer;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalBookmarks {
  places: LocalPlaces,
  files: LocalFiles,
}

impl LocalBookmarks {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        places: LocalPlaces,
        files: LocalFiles,
      })
    }
  }
}

impl BookmarkStorage for LocalBookmarks {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    Base::State
      .ours()
      .run(places)
      .map(|state| state.map(|root| root.join(NOTE)))
  }
}

pub fn serialize(song: &Path, crate::Seconds(at): crate::Seconds) -> Result<String, Never> {
  let Ok(path) = console_operating_system_file_uniform_resource_locators::url(song);
  Ok(format!("[{UNDER}]\nsong-uri={path}\n{AT}={at}\n"))
}

pub fn of(said: &str) -> Result<Option<Bookmark>, Never> {
  let fields = console_core_initialization_files::fields(
    said,
    console_core_initialization_files::Under(UNDER),
  )?;

  let Ok(song) = bookmark_song(&fields);
  let song_3 = match song {
    Some(song_2) => song_2,
    None => return Ok(None),
  };

  match song_3.as_os_str().len() {
    0 => return Ok(None),
    1.. => {}
  }

  let Ok(at) = bookmark_at(&fields);

  Ok(Some(Bookmark { song: song_3, at }))
}

fn bookmark_song(
  fields: &std::collections::BTreeMap<&str, &str>,
) -> Result<Option<PathBuf>, Never> {
  match fields.get("song-uri") {
    Some(uri) => {
      let Ok(path) = console_operating_system_file_uniform_resource_locators::path(uri);

      Ok(path)
    }
    None => Ok(fields.get(SONG).map(PathBuf::from)),
  }
}

fn bookmark_at(fields: &std::collections::BTreeMap<&str, &str>) -> Result<crate::Seconds, Never> {
  Ok(match fields.get(AT).map(|at| at.parse::<FiniteF64>()) {
    Some(Ok(parsed)) => crate::Seconds(f64::from(parsed).max(0.0)),
    None | Some(Err(_)) => crate::Seconds(0.0),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn write<Dependency: BookmarkStorage>(
  song: &Path,
  at: crate::Seconds,
) -> impl Effect<(), Never, Dependency> {
  move |storage: &mut Dependency| write_position(song, at).run(storage).map(drop)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PositionSaved {
  Yes,
  No,
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn write_position<Dependency: BookmarkStorage>(
  song: &Path,
  at: crate::Seconds,
) -> impl Effect<PositionSaved, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(where_) = where_().run(storage.places());

    let at_ = match where_ {
      Some(at_) => at_,
      None => return Ok(PositionSaved::No),
    };

    let Ok(said) = serialize(song, at);

    match console_operating_system_atomic_writes::whole_with_folders(&at_, said.as_bytes())
      .run(storage.files())
    {
      Ok(()) => Ok(PositionSaved::Yes),
      Err(fault) => {
        console_core_logging::warn!("music-player: {}: {fault}", at_.display());
        Ok(PositionSaved::No)
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: BookmarkStorage>() -> impl Effect<Option<Bookmark>, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(where_) = where_().run(storage.places());

    let at = match where_ {
      Some(at) => at,
      None => return Ok(None),
    };

    let Ok(held) = console_operating_system_atomic_writes::read(&at).run(storage.files());

    let said = match held {
      Stored::Text(said) => said,
      Stored::Absent => return Ok(None),
      Stored::Failed(fault) => {
        console_core_logging::warn!("music-player: {}: {fault}", at.display());

        return Ok(None);
      }
    };

    of(&said)
  }
}

#[must_use]
fn encode_queue(queue: &SavedQueue) -> Result<String, Never> {
  let Ok(shuffle) = shuffle_word(queue.ordered);
  let Ok(repeat) = repeat_word(queue.over);
  let Ok(mode) = mode_word(queue.context);
  let mut text = format!("{shuffle} {repeat}{mode}\n");
  let mut ranks = vec![0_u32; queue.songs.len()];

  let Ok(()) = fill_ranks(&mut ranks, &queue.order);
  let Ok(()) = write_queue_lines(&mut text, &queue.songs, &ranks);

  Ok(text)
}

fn shuffle_word(ordered: Order) -> Result<&'static str, Never> {
  Ok(match ordered {
    Order::Any => "shuffle",
    Order::AsListed => "listed",
  })
}

fn repeat_word(over: Over) -> Result<&'static str, Never> {
  Ok(match over {
    Over::On => "none",
    Over::Again => "track",
    Over::Round => "queue",
  })
}

fn mode_word(context: Context) -> Result<&'static str, Never> {
  Ok(match context {
    Context::Library => "",
    Context::Album => " album",
    Context::OrderedTracks => " tracks",
  })
}

fn fill_ranks(ranks: &mut [u32], order: &[u32]) -> Result<(), Never> {
  for (rank, song) in (0_u32..).zip(order) {
    let Ok(song_2) = console_core_number_conversion::index(*song);

    match ranks.get_mut(song_2) {
      Some(slot) => {
        *slot = rank;
      }
      ::core::option::Option::None => {}
    }
  }

  Ok(())
}

fn write_queue_lines(text: &mut String, songs: &[PathBuf], ranks: &[u32]) -> Result<(), Never> {
  use std::fmt::Write;

  for (path, rank) in songs.iter().zip(ranks) {
    let Ok(url) = console_operating_system_file_uniform_resource_locators::url(path);
    let _written = writeln!(text, "{rank} {url}");
  }

  Ok(())
}

#[must_use]
fn decode_queue(text: &str) -> Result<Option<SavedQueue>, Never> {
  let mut lines = text.lines();
  let Ok(header) = queue_header(lines.next());
  let header_3 = match header {
    Some(header_2) => header_2,
    None => return Ok(None),
  };
  let Ok(listed) = queue_songs(lines);

  decoded_queue(header_3, listed)
}

struct QueueHeader {
  ordered: Order,
  over: Over,
  context: Context,
}

fn queue_header(line: Option<&str>) -> Result<Option<QueueHeader>, Never> {
  let (shuffle, repeat_and_context) = match line.and_then(|header| header.split_once(' ')) {
    Some(modes) => modes,
    None => return Ok(None),
  };
  let Ok(ordered) = shuffle_order(shuffle);
  let ordered_3 = match ordered {
    Some(ordered_2) => ordered_2,
    None => return Ok(None),
  };
  let Ok((repeat, context)) = repeat_context(repeat_and_context);
  let Ok(over) = repeat_over(repeat);

  Ok(over.map(|over_2| QueueHeader {
    ordered: ordered_3,
    over: over_2,
    context,
  }))
}

fn shuffle_order(shuffle: &str) -> Result<Option<Order>, Never> {
  Ok(match shuffle {
    "shuffle" => Some(Order::Any),
    "listed" => Some(Order::AsListed),
    _ => None,
  })
}

fn repeat_context(repeat_and_context: &str) -> Result<(&str, Context), Never> {
  Ok(match repeat_and_context.strip_suffix(" album") {
    Some(mode) => (mode, Context::Album),
    None => match repeat_and_context.strip_suffix(" tracks") {
      Some(mode) => (mode, Context::OrderedTracks),
      None => (repeat_and_context, Context::Library),
    },
  })
}

fn repeat_over(repeat: &str) -> Result<Option<Over>, Never> {
  Ok(match repeat {
    "none" => Some(Over::On),
    "track" => Some(Over::Again),
    "queue" => Some(Over::Round),
    _ => None,
  })
}

fn queue_songs<'a>(
  lines: impl Iterator<Item = &'a str>,
) -> Result<Option<(Vec<PathBuf>, Vec<(u32, u32)>)>, Never> {
  let mut songs = Vec::new();
  let mut order = Vec::new();

  for (index, line) in (0_u32..).zip(lines) {
    let Ok(kept) = keep_queue_line(line, index, &mut songs, &mut order);

    match kept {
      LineKept::Yes => {}
      LineKept::No => return Ok(None),
    }
  }

  Ok(Some((songs, order)))
}

enum LineKept {
  Yes,
  No,
}

fn keep_queue_line(
  line: &str,
  index: u32,
  songs: &mut Vec<PathBuf>,
  order: &mut Vec<(u32, u32)>,
) -> Result<LineKept, Never> {
  let (rank, url) = match line.split_once(' ') {
    Some(parts) => parts,
    None => return Ok(LineKept::No),
  };
  let Ok(path) = console_operating_system_file_uniform_resource_locators::path(url);

  Ok(match (path, rank.parse::<u32>()) {
    (Some(song), Ok(position)) => {
      songs.push(song);
      order.push((position, index));
      LineKept::Yes
    }
    (None, _) => LineKept::No,
    (Some(_), Err(_invalid_rank)) => LineKept::No,
  })
}

fn decoded_queue(
  header: QueueHeader,
  listed: Option<(Vec<PathBuf>, Vec<(u32, u32)>)>,
) -> Result<Option<SavedQueue>, Never> {
  let (songs, mut order) = match listed {
    Some(listed_2) => listed_2,
    None => return Ok(None),
  };

  order.sort_unstable_by_key(|(rank, _)| *rank);

  match order
    .iter()
    .zip(0_u32..)
    .find(|((rank, _), index)| rank != index)
  {
    Some((_entry, _expected_rank)) => Ok(None),
    None => Ok(Some(SavedQueue {
      songs,
      order: order.into_iter().map(|(_, index)| index).collect(),
      ordered: header.ordered,
      over: header.over,
      context: header.context,
    })),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read_queue<Dependency: BookmarkStorage>()
-> impl Effect<Option<SavedQueue>, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(state) = Base::State.ours().run(storage.places());
    let path = match state {
      Some(root) => root.join(QUEUE),
      None => return Ok(None),
    };
    let Ok(stored) = console_operating_system_atomic_writes::read(&path).run(storage.files());

    match stored {
      Stored::Text(text) => decode_queue(&text),
      Stored::Absent | Stored::Failed(_) => Ok(None),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum QueueSaved {
  Yes,
  #[default]
  No,
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn write_queue<Dependency: BookmarkStorage>(
  queue: &SavedQueue,
) -> impl Effect<QueueSaved, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(state) = Base::State.ours().run(storage.places());
    let path = match state {
      Some(root) => root.join(QUEUE),
      None => return Ok(QueueSaved::No),
    };
    let Ok(encoded) = encode_queue(queue);

    Ok(
      match console_operating_system_atomic_writes::whole_with_folders(&path, encoded.as_bytes())
        .run(storage.files())
      {
        Ok(()) => QueueSaved::Yes,
        Err(fault) => {
          console_core_logging::warn!("music-player: saving the queue: {fault}");

          QueueSaved::No
        }
      },
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_shuffled_queue_keeps_its_order_and_paths() {
    let queue = SavedQueue {
      songs: vec![
        PathBuf::from("/Music/one\nSong.flac"),
        PathBuf::from("/Music/two song.flac"),
      ],
      order: vec![1, 0],
      over: Over::Again,
      ordered: Order::Any,
      context: Context::Album,
    };
    let Ok(encoded) = encode_queue(&queue);

    assert_eq!(decode_queue(&encoded), Ok(Some(queue)));
  }

  #[test]
  fn what_is_written_is_what_is_read_back() {
    let song = Path::new("/home/someone/Music/a song.flac");
    let Ok(said) = serialize(song, crate::Seconds(61.5));

    assert_eq!(
      of(&said),
      Ok(Some(Bookmark {
        song: song.to_path_buf(),
        at: crate::Seconds(61.5)
      }))
    );
  }

  #[test]
  fn a_note_with_nothing_in_it_is_a_player_that_has_never_run() {
    assert_eq!(of(""), Ok(None));
    assert_eq!(of("[playing]\n"), Ok(None));
    assert_eq!(of("[playing]\nsong=\n"), Ok(None));
  }

  #[test]
  fn an_offset_no_one_can_read_is_the_start_of_the_song_and_not_a_lost_song() {
    for offset in ["the middle", "-5", "NaN", "inf", "1e999"] {
      let kept = of(&format!("[playing]\nsong=/a.flac\nat={offset}\n"));

      assert_eq!(
        kept,
        Ok(Some(Bookmark {
          song: PathBuf::from("/a.flac"),
          at: crate::Seconds(0.0)
        }))
      );
    }
  }

  #[test]
  fn a_song_with_no_offset_beside_it_starts_where_songs_start() {
    let kept = of("[playing]\nsong=/a.flac\n");

    assert_eq!(
      kept,
      Ok(Some(Bookmark {
        song: PathBuf::from("/a.flac"),
        at: crate::Seconds(0.0)
      }))
    );
  }
}
