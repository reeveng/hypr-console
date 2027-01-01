//! Reconcile generated library records with the files observed on disk.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_music_library::library::{DiskPresence, disk_presence};
use console_music_library::selection::Selection;
use console_music_playback::loudness::{self, LocalLoudness};

use crate::{album_art, albums, looking::Song, review, suggestions};

pub struct Reconciliation<'a> {
  removed: Vec<&'a Song>,
  unavailable: Vec<&'a Song>,
}

impl<'a> Reconciliation<'a> {
  pub fn observe(previous: &'a [Song], current: &[Song]) -> Result<Self, Never> {
    let seen: BTreeSet<_> = current.iter().map(|song| song.path.as_path()).collect();
    let mut removed = Vec::new();
    let mut unavailable = Vec::new();

    for song in previous
      .iter()
      .reject(|song| seen.contains(song.path.as_path()))
    {
      let Ok(presence) = presence(song);

      match presence {
        DiskPresence::Removed => removed.push(song),
        DiskPresence::Retain => unavailable.push(song),
      }
    }

    Ok(Self {
      removed,
      unavailable,
    })
  }

  pub fn checkpoint<'b>(
    &'b self,
    songs: &'b [Song],
  ) -> Result<impl Iterator<Item = &'b Song>, Never> {
    Ok(
      songs
        .iter()
        .chain(self.unavailable.iter().chain(&self.removed).copied()),
    )
  }

  pub fn catalogue<'b>(
    &'b self,
    songs: &'b [Song],
  ) -> Result<impl Iterator<Item = &'b Song>, Never> {
    Ok(songs.iter().chain(self.unavailable.iter().copied()))
  }

  pub fn remove_tracks(&self, cache: &Path, current: &[Song]) -> io::Result<()> {
    let paths: BTreeSet<_> = self
      .removed
      .iter()
      .map(|song| song.path.as_path())
      .collect();

    match paths.len() {
      0 => return Ok(()),
      1.. => {}
    }

    let keys = paths
      .iter()
      .map(|path| {
        let Ok(key) = review::key(path);
        key
      })
      .collect();
    let file_id = |song: &Song| {
      let Ok(file) = original_file(song);
      file
    };
    let removed = self.removed.iter().copied().flat_map(file_id).collect();
    let retained = current
      .iter()
      .chain(self.unavailable.iter().copied())
      .flat_map(file_id)
      .collect();

    LocalFiles::run(review::forget(cache, &keys))?;
    suggestions::LocalMetadata::run(suggestions::forget(cache, &keys))?;
    Selection::forget(&paths).run(&mut (LocalPlaces, LocalFiles))?;
    LocalLoudness::run(loudness::prune_old_revisions(&removed, &retained))
  }

  pub fn remove_covers(&self, previous: &[Song], songs: &[Song]) -> io::Result<()> {
    let removed: BTreeSet<_> = self
      .removed
      .iter()
      .map(|song| song.path.as_path())
      .collect();

    match removed.len() {
      0 => return Ok(()),
      1.. => {}
    }

    Self::remove_covers_with_removed(previous, songs, &removed)
  }

  fn remove_covers_with_removed(
    previous: &[Song],
    songs: &[Song],
    removed: &BTreeSet<&Path>,
  ) -> io::Result<()> {
    let Ok(current) = albums::groups(songs);
    let retained: BTreeSet<_> = current.into_iter().map(|album| album.key).collect();
    let Ok(old) = albums::groups(previous);

    for album in old {
      let Ok(obsolete) = removed_cover(album, &retained, removed);

      match obsolete {
        Some(key) => {
          album_art::forget(&key).run(&mut (LocalPlaces, LocalFiles))?;
        }
        None => {}
      }
    }

    Ok(())
  }
}

fn removed_cover(
  album: albums::Album<'_>,
  retained: &BTreeSet<albums::Key>,
  removed: &BTreeSet<&Path>,
) -> Result<Option<albums::Key>, Never> {
  let gone = match retained.get(&album.key) {
    Some(_retained) => false,
    None => album
      .tracks
      .iter()
      .all(|song| removed.contains(song.path.as_path())),
  };

  Ok(gone.then_some(album.key))
}

#[must_use]
fn original_file(song: &Song) -> Result<Option<loudness::FileId>, Never> {
  let Ok(revision) = song.revision();

  Ok(revision.map(|revision_2| {
    let Ok(file) = revision_2.file();

    file
  }))
}

fn presence(song: &Song) -> Result<DiskPresence, Never> {
  let Ok(original) = original_file(song);
  let file = match original {
    Some(file) => file,
    None => return Ok(DiskPresence::Retain),
  };

  Ok(
    match LocalFiles::run(disk_presence(&song.path, file.device)) {
      Ok(known) => known,
      Err(fault) => {
        console_core_logging::debug!(
          "could not verify {} for library cleanup: {fault}",
          song.path.display()
        );
        DiskPresence::Retain
      }
    },
  )
}
