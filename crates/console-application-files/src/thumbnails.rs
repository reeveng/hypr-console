//! The pictures a listing shows, and where the desktop keeps them.
//!
//! By the rule every other desktop uses, so a picture made here is one Dolphin
//! finds and a picture Dolphin made is one this finds. The store is a folder in
//! the cache, a picture is named for the address of the thing it is of, and one
//! made before the thing last changed is out of date.
//!
//! Nothing here runs over a folder. That is `files-thumbnails`, which runs off
//! the panel: a folder of two hundred photographs takes seconds to work through
//! and a panel that waited for it would show nothing at all until it was done.
//! What is here is one picture made: a photograph or a drawing through
//! `console-pictures`, and a film from three seconds in, because the first
//! moment of a film is a black screen or a title more often than it is the film.
//! A film shorter than that is drawn from its start.
//!
//! What the picture is of is supplied as text to `console-core-portable-network-graphics-files`:
//! the address of the thing and when it last changed. The thumbnail standard
//! names those fields; the PNG crate owns how they are written into a file.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use console_concurrency::Cores;
use console_core_bytes::Bytes;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_portable_network_graphics_files::{Picture, PngError, Text, encoded_with_text};
use console_film_decoding::{FilmError, LocalFilmFiles, open};
use console_pictures::{LocalPictureSources, PictureError, decoded, fit_within};

use console_core_checksums::md5;

use crate::paths::{ChildName, InvalidName};

pub const SIDE: u32 = 128;

const INTO_A_FILM: f64 = 3.0;

#[derive(Debug)]
pub enum ThumbnailError {
  Unread(PictureError),
  Unplayed(FilmError),
  Unwritten(PngError),
}

impl std::fmt::Display for ThumbnailError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ThumbnailError::Unread(fault) => write!(to, "{fault}"),
      ThumbnailError::Unplayed(fault) => write!(to, "{fault}"),
      ThumbnailError::Unwritten(fault) => write!(to, "writing the picture down: {fault}"),
    }
  }
}

impl std::error::Error for ThumbnailError {}

pub fn store(cache: &Path) -> Result<PathBuf, Never> {
  Ok(cache.join("thumbnails").join("normal"))
}

pub fn address(path: &Path) -> Result<Option<String>, Never> {
  let real = match path.canonicalize() {
    Ok(real) => real,
    Err(_not_resolved) => path.to_path_buf(),
  };

  match ::core::primitive::bool::then_some(real.is_absolute(), ()) {
    ::core::option::Option::Some(()) => {}
    ::core::option::Option::None => return Ok(None),
  }

  let Ok(url) = console_core_file_uniform_resource_locators::url(&real);

  Ok(Some(url))
}

pub fn of(store: &Path, address: &str) -> Result<Option<PathBuf>, Never> {
  let digest = md5::of(address)?;

  let named = format!("{digest}.png");
  let child = match ChildName::new(&named) {
    Ok(child) => child,
    Err(InvalidName) => return Ok(None),
  };

  Ok(Some(store.join(child)))
}

pub fn drawn(
  cores: Cores,
  thing: &Path,
  kind: &str,
  stamp: Option<Stamp<'_>>,
) -> Result<Option<Bytes>, ThumbnailError> {
  let within = Size {
    width: SIDE,
    height: SIDE,
  };

  let into_it = match ::core::primitive::bool::then_some(kind.starts_with("video/"), ()) {
    ::core::option::Option::Some(()) => into_a_film(cores, thing, within),
    ::core::option::Option::None => Ok(None),
  };

  let into_it_2 = into_it.map_err(ThumbnailError::Unplayed)?;

  let picture = match into_it_2 {
    Some(picture) => Some(picture),
    None => {
      let read = LocalPictureSources::run(decoded(cores, thing, within))
        .map_err(ThumbnailError::Unread)?;

      read.map(|pixels| {
        let Ok(size) = pixels.size();

        Picture {
          size,
          bytes: pixels.bytes,
        }
      })
    }
  };

  let text = match stamp {
    Some(Stamp { address, changed }) => vec![
      Text {
        keyword: URI,
        value: address,
      },
      Text {
        keyword: CHANGED,
        value: changed,
      },
    ],
    None => Vec::new(),
  };

  match picture {
    Some(picture_2) => encoded_with_text(&picture_2, &text)
      .map(|bytes| Some(Bytes::from(bytes)))
      .map_err(ThumbnailError::Unwritten),
    None => Ok(None),
  }
}

fn into_a_film(
  cores: Cores,
  thing: &Path,
  within: Size<u32>,
) -> Result<Option<Picture>, FilmError> {
  let opened = LocalFilmFiles::run(open(thing))?;

  let film = match opened {
    Some(film) => film,
    None => return Ok(None),
  };

  let pictures = film.pictures(console_film_decoding::Seconds(INTO_A_FILM), &cores)?;

  let mut pictures_3 = match pictures {
    Some(pictures_2) => pictures_2,
    None => return Ok(None),
  };

  let shown = console_film_decoding::Effect::run(
    console_film_decoding::Pictures::next_picture(),
    &mut pictures_3,
  )?;

  let shown_3 = match shown {
    Some(shown_2) => shown_2,
    None => return Ok(None),
  };

  let (Ok(had), Ok(one)) = (shown_3.size(), Cores::one());
  let Ok(made) = fit_within(had, within);
  let Ok(drawn) = shown_3.color_pixels_at(made, one);

  Ok(Some(drawn))
}

pub const URI: &str = "Thumb::URI";

pub const CHANGED: &str = "Thumb::MTime";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp<'a> {
  pub address: &'a str,
  pub changed: &'a str,
}

pub fn fresh(made: SystemTime, changed: SystemTime) -> Result<Fresh, Never> {
  Ok(
    match ::core::primitive::bool::then_some(made >= changed, ()) {
      ::core::option::Option::Some(()) => Fresh::Yes,
      ::core::option::Option::None => Fresh::Stale,
    },
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fresh {
  Yes,
  Stale,
}

pub fn find_thumbnail(store: &Path, path: &Path) -> Result<Option<PathBuf>, Never> {
  let address = address(path)?;

  let address_3 = match address {
    Some(address_2) => address_2,
    None => return Ok(None),
  };

  let picture = of(store, &address_3)?;

  let picture_3 = match picture {
    Some(picture_2) => picture_2,
    None => return Ok(None),
  };

  let made = match picture_3.metadata().and_then(|held| held.modified()) {
    Ok(made) => made,
    Err(_unstamped) => return Ok(None),
  };

  let changed = match path.metadata().and_then(|held| held.modified()) {
    Ok(changed) => changed,
    Err(_unstamped) => return Ok(None),
  };

  let fresh = fresh(made, changed)?;

  Ok(match fresh {
    Fresh::Yes => Some(picture_3),
    Fresh::Stale => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::paths::RelativePath;
  use console_core_geometry::Point;
  use std::error::Error;
  use std::time::Duration;

  fn fixture(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = directory.parent().ok_or("the sibling crates directory")?;
    let relative = RelativePath::new(Path::new(name))?;

    Ok(crates.join(relative))
  }

  #[test]
  fn what_the_picture_is_of_is_written_into_it_without_changing_the_pixels()
  -> Result<(), Box<dyn Error>> {
    let at = fixture("console-core-portable-network-graphics-files/tests/pictures/rgba-8.png")?;
    let stamp = Stamp {
      address: "file:///home/ada/beach.jpg",
      changed: "1700000000",
    };
    let Ok(cores) = Cores::one();
    let stamped = drawn(cores, &at, "image/png", Some(stamp))?;
    let png = stamped.ok_or("no thumbnail")?;
    let unstamped = drawn(cores, &at, "image/png", None)?;
    let plain = unstamped.ok_or("no thumbnail")?;
    let picture = console_core_portable_network_graphics_files::decoded(&png)?;
    let original = console_core_portable_network_graphics_files::decoded(&plain)?;
    let uri = format!("{URI}\0{}", stamp.address);
    let changed = format!("{CHANGED}\0{}", stamp.changed);

    assert_eq!(picture, original);
    assert!(
      png
        .windows(uri.len().max(1))
        .any(|bytes| bytes == uri.as_bytes())
    );
    assert!(
      png
        .windows(changed.len().max(1))
        .any(|bytes| bytes == changed.as_bytes())
    );

    Ok(())
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  enum Seen {
    Red,
    Green,
    Neither,
  }

  fn drawn_from(
    file: (&str, &str),
  ) -> Result<console_core_portable_network_graphics_files::Picture, Box<dyn Error>> {
    let (named, kind) = file;
    let at = fixture(named)?;
    let Ok(cores) = Cores::one();
    let made = drawn(cores, &at, kind, None)?;
    let png = made.ok_or(format!("nothing was drawn of {named}"))?;
    let picture = console_core_portable_network_graphics_files::decoded(&png)?;

    Ok(picture)
  }

  fn middle_of(
    picture: &console_core_portable_network_graphics_files::Picture,
  ) -> Result<Seen, Box<dyn Error>> {
    let middle = Point {
      x: ::core::primitive::u32::wrapping_div(picture.size.width, 2),
      y: ::core::primitive::u32::wrapping_div(picture.size.height, 2),
    };
    let Ok(pixel) = picture.pixel_at(middle);
    let said = pixel.ok_or("the middle is past the end of the picture")?;

    Ok(match said {
      [red, green, blue, u8::MAX] => match (red > 200, green > 100, blue < 60) {
        (true, false, true) => Seen::Red,
        (false, true, true) => Seen::Green,
        (_, _, _) => Seen::Neither,
      },
      _ => Seen::Neither,
    })
  }

  #[test]
  fn a_film_is_drawn_from_three_seconds_in_and_one_shorter_than_that_from_its_start()
  -> Result<(), Box<dyn Error>> {
    let long_file = fixture("console-film-decoding/tests/films/dark-then-green.h264.mp4")?;
    let short_file = fixture("console-film-decoding/tests/films/red-then-blue.h264.mp4")?;
    let workers = std::num::NonZeroU32::MIN.saturating_add(1);
    let Ok(cores) = Cores::limited(workers);
    let answers = console_concurrency::for_each(cores, &[long_file, short_file], |path| {
      let Ok(single_core) = Cores::one();

      drawn(single_core, path, "video/mp4", None)
    })?;
    let mut images = answers.into_iter();
    let long_answer = images.next().ok_or("the long film did not finish")?;
    let long_png = long_answer?;
    let short_answer = images.next().ok_or("the short film did not finish")?;
    let short_png = short_answer?;
    let long_encoded = long_png.ok_or("nothing was drawn from the long film")?;
    let short_encoded = short_png.ok_or("nothing was drawn from the short film")?;
    let long = console_core_portable_network_graphics_files::decoded(&long_encoded)?;
    let short = console_core_portable_network_graphics_files::decoded(&short_encoded)?;
    let side = Size {
      width: SIDE,
      height: 85,
    };
    let long_seen = middle_of(&long)?;
    let short_seen = middle_of(&short)?;

    assert_eq!((long.size, long_seen), (side, Seen::Green));
    assert_eq!((short.size, short_seen), (side, Seen::Red));

    Ok(())
  }

  #[test]
  fn a_photograph_is_drawn_no_wider_and_no_taller_than_the_store_keeps()
  -> Result<(), Box<dyn Error>> {
    let photograph = drawn_from((
      "console-core-joint-photographic-experts-group-files/tests/pictures/full.jpg",
      "image/jpeg",
    ))?;
    let at =
      fixture("console-core-joint-photographic-experts-group-files/tests/pictures/full.jpg")?;
    let measured = LocalPictureSources::run(console_pictures::measure(&at))?;
    let had = measured.ok_or("the photograph has no size")?;
    let Ok(fitted) = fit_within(
      had,
      Size {
        width: SIDE,
        height: SIDE,
      },
    );

    assert_eq!(photograph.size, fitted);

    Ok(())
  }

  const CACHE: &str = "/home/ada/.cache";

  fn thumbnail_path(store: &Path, address: &str) -> Result<PathBuf, Box<dyn Error>> {
    let Ok(name) = of(store, address);
    let name_2 = name.ok_or("a name")?;

    Ok(name_2)
  }

  #[test]
  fn the_store_is_where_every_other_desktop_looks() {
    assert_eq!(
      store(Path::new(CACHE)),
      Ok(PathBuf::from("/home/ada/.cache/thumbnails/normal"))
    );
  }

  #[test]
  fn a_picture_is_named_for_the_address_of_the_thing_it_is_of() -> Result<(), Box<dyn Error>> {
    let Ok(store) = store(Path::new(CACHE));
    let one = thumbnail_path(&store, "file:///home/ada/Pictures/beach.jpg")?;
    let same = thumbnail_path(&store, "file:///home/ada/Pictures/beach.jpg")?;
    let other = thumbnail_path(&store, "file:///home/ada/Pictures/boat.jpg")?;

    assert_eq!(one, same);
    assert_ne!(one, other);
    assert!(one.starts_with(&store));
    assert_eq!(one.extension().and_then(|end| end.to_str()), Some("png"));

    Ok(())
  }

  #[test]
  fn an_address_is_written_the_way_the_store_expects_it() -> Result<(), Box<dyn Error>> {
    let Ok(said) = address(Path::new("/home/ada/Pictures/a day out.jpg"));
    let url = said.ok_or("an address")?;

    assert!(url.starts_with("file:///"));
    assert!(!url.contains(' '), "{url}");

    Ok(())
  }

  #[test]
  fn a_thing_reached_through_a_link_has_the_address_of_the_thing() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let real = root.join("src/thumbnails.rs");
    let roundabout = root.join("src/./thumbnails.rs");

    assert_eq!(address(&roundabout), address(&real));

    Ok(())
  }

  #[test]
  fn a_name_is_the_one_every_other_file_manager_would_have_written() {
    let held = [
      (
        "/home/ada/Pictures/a b.png",
        "15f65b62306efc5662adef849c339d9b",
      ),
      (
        "/home/ada/Pictures/\u{3a9}&x=1,y+2$z@w:v!~*()'-_.png",
        "21d5be1adab266d9c27ce68ede676ad6",
      ),
      (
        "/home/ada/Pictures/#q%20[1].jpg",
        "a6f55749645d74d8aebceaa701dd5820",
      ),
    ];

    for (path, digest) in held {
      let Ok(said) = console_core_file_uniform_resource_locators::url(Path::new(path));

      let Ok(one) = of(Path::new("/store"), &said);

      assert_eq!(
        one,
        Some(PathBuf::from(format!("/store/{digest}.png"))),
        "{path} is not filed where the standard says it is"
      );
    }
  }

  #[test]
  fn a_picture_made_before_the_thing_changed_is_out_of_date() -> Result<(), Box<dyn Error>> {
    let then = SystemTime::UNIX_EPOCH;
    let now = then
      .checked_add(Duration::from_secs(60))
      .ok_or("a minute on from the epoch")?;

    assert_eq!(fresh(now, then), Ok(Fresh::Yes));
    assert_eq!(fresh(then, then), Ok(Fresh::Yes));
    assert_eq!(fresh(then, now), Ok(Fresh::Stale));

    Ok(())
  }
}
