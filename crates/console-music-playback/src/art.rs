//! The picture on the front of a song, put where a panel can open it.
//!
//! MPRIS says where a cover is and never what it is, so something has to write
//! the picture out as a file. kew kept one path and rewrote it in place, which
//! is the arrangement that cannot be told apart from nothing happening: a panel
//! handed the same path twice has no way to know the picture behind it changed,
//! and draws the one it already read. So the name carries the turn it was
//! written on, and the one before it is taken away as the next is made.
//!
//! The picture is copied rather than converted. Whatever is stapled to the song
//! comes out as it went in -- the audio metadata reader hands over the bytes, and the front cover
//! is preferred to whatever else a file carries -- and the name it lands under
//! says jpg whether or not it is one, because everything on this desktop that
//! opens a picture reads what is inside the file rather than the end of its
//! name.
//!
//! Where they go is `console_device_locations::Base` rather than the toolkit's own
//! answer. glib is in the room for the bus, and `glib::user_cache_dir` would
//! have been the shortest line here, but it answers something for a machine
//! with no `HOME` and this desktop would rather write no picture than write one
//! where no one asked for it.

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Writer, whole};
use console_core_audio_decoding::metadata::{Picture, PictureType};
use console_core_never::Never;
use console_device_locations::{Base, Locations};
use std::path::{Path, PathBuf};

#[must_use = "this effect does nothing until it is run"]
pub fn of<Places: Locations, Files: FileSystem + Writer>(
  song: &Path,
  turn: u64,
) -> impl Effect<Option<PathBuf>, Never, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let Ok(location) = Base::Cache.ours().run(places);
    let folder = match location {
      Some(cache) => cache.join("covers"),
      None => {
        console_core_logging::warn!(
          "music-player: no one's home, so the cover is not written anywhere"
        );

        return Ok(None);
      }
    };

    publish(song, turn, &folder, files)
  }
}

struct CoverName(String);

impl AsRef<Path> for CoverName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn publish(
  song: &Path,
  turn: u64,
  folder: &Path,
  files: &mut (impl FileSystem + Writer),
) -> Result<Option<PathBuf>, Never> {
  let Ok(ready) = folders_ready(folder, files);

  match ready {
    FoldersReady::Yes => {}
    FoldersReady::No => return Ok(None),
  }

  let at = folder.join(CoverName(format!("cover-{turn}.jpg")));
  let Ok(picture) = picture(song).run(files);
  let Ok(written) = write_cover(&at, picture, files);

  match written {
    CoverWritten::Yes => {
      let Ok(()) = swept(folder, &at, files);

      Ok(Some(at))
    }
    CoverWritten::No => Ok(None),
  }
}

enum FoldersReady {
  Yes,
  No,
}

fn folders_ready(
  folder: &Path,
  files: &mut (impl FileSystem + Writer),
) -> Result<FoldersReady, Never> {
  Ok(match filesystem::create_folders(folder).run(files) {
    Ok(()) => FoldersReady::Yes,
    Err(fault) => {
      console_core_logging::warn!("music-player: {}: {fault}", folder.display());

      FoldersReady::No
    }
  })
}

enum CoverWritten {
  Yes,
  No,
}

fn write_cover(
  at: &Path,
  picture: Option<Vec<u8>>,
  files: &mut (impl FileSystem + Writer),
) -> Result<CoverWritten, Never> {
  let bytes = match picture {
    Some(bytes) => bytes,
    None => return Ok(CoverWritten::No),
  };

  Ok(match whole(at, &bytes).run(files) {
    Ok(()) => CoverWritten::Yes,
    Err(fault) => {
      console_core_logging::warn!("music-player: {}: {fault}", at.display());

      CoverWritten::No
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn picture<Files: FileSystem>(song: &Path) -> impl Effect<Option<Vec<u8>>, Never, Files> {
  move |files: &mut Files| {
    let file = match crate::tags::read_file(song).run(files) {
      Ok(file) => file,
      Err(fault) => {
        console_core_logging::warn!(
          "music-player: {}: asking for the cover: {fault}",
          song.display()
        );

        return Ok(None);
      }
    };

    let mut pictures = file.tags.iter().flat_map(|tag| &tag.pictures);
    let first = pictures.next();
    let front = first
      .into_iter()
      .chain(pictures)
      .find(|picture| picture.kind == PictureType::CoverFront);

    Ok(
      front
        .or(first)
        .map(|picture: &Picture| picture.data.clone()),
    )
  }
}

fn swept(folder: &Path, keeping: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  let held = match filesystem::read_directory(folder).run(files) {
    Ok(held) => held,
    Err(_nothing_to_sweep) => return Ok(()),
  };

  for found in held.flatten() {
    let Ok(()) = sweep_one(found.path(), keeping, files);
  }

  Ok(())
}

fn sweep_one(at: PathBuf, keeping: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  let previous = match (at != keeping).then_some(at) {
    Some(previous) => previous,
    None => return Ok(()),
  };

  match filesystem::remove_file(&previous).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("music-player: {}: {fault}", previous.display());

      Ok(())
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_content_types::MimeType;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_core_audio_decoding::metadata::{PictureMime, Tag, TagType};

  #[test]
  fn the_front_cover_is_the_picture_copied_out_of_a_song_that_carries_two()
  -> Result<(), Box<dyn std::error::Error>> {
    let (folder, song) = tagged_song_with_two_covers()?;

    assert_front_cover_is_copied(&folder, &song)
  }

  fn tagged_song_with_two_covers() -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("music-player-art"),
    )?;
    let song = folder.join("song.wav");
    let Ok(silence) = crate::tags::tests::a_second_of_silence();

    LocalFiles::run(console_operating_system_atomic_writes::whole(&song, &silence))?;

    let Ok(mut tag) = Tag::new(TagType::Id3v2);

    tag.pictures.push(Picture {
      kind: PictureType::CoverBack,
      mime_type: Some(PictureMime::Media(MimeType::PNG)),
      data: b"the back".to_vec(),
    });
    tag.pictures.push(Picture {
      kind: PictureType::CoverFront,
      mime_type: Some(PictureMime::Media(MimeType::PNG)),
      data: b"the front".to_vec(),
    });

    let tagged = console_core_audio_decoding::metadata::tagged_wave(&silence, &tag)?;

    LocalFiles::run(console_operating_system_atomic_writes::whole(&song, &tagged))?;

    Ok((folder, song))
  }

  fn assert_front_cover_is_copied(
    folder: &Path,
    song: &Path,
  ) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
      LocalFiles::run(picture(song)),
      Ok(Some(b"the front".to_vec()))
    );
    assert_eq!(LocalFiles::run(picture(&folder.join("none.wav"))), Ok(None));

    let covers = folder.join("covers");
    let first = covers.join("cover-1.jpg");
    let next = covers.join("cover-3.jpg");
    let absent = folder.join("none.wav");
    assert_eq!(
      publish(song, 1, &covers, &mut LocalFiles),
      Ok(Some(first.clone()))
    );
    assert_eq!(publish(&absent, 2, &covers, &mut LocalFiles), Ok(None));
    assert_published_front(&first, &next, song, &covers)
  }

  fn assert_published_front(
    first: &Path,
    next: &Path,
    song: &Path,
    covers: &Path,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let first_bytes = LocalFiles::run(console_operating_system_atomic_writes::read_bytes(first))?;

    assert_eq!(first_bytes, b"the front");
    assert_eq!(
      publish(song, 3, covers, &mut LocalFiles),
      Ok(Some(next.to_path_buf()))
    );
    let next_bytes = LocalFiles::run(console_operating_system_atomic_writes::read_bytes(next))?;

    assert_eq!(next_bytes, b"the front");
    assert!(matches!(
      LocalFiles::run(filesystem::metadata(first)),
      Err(fault) if fault.kind() == std::io::ErrorKind::NotFound
    ));

    Ok(())
  }
}
