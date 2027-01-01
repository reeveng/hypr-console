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
//! `console-media-pictures`, and a film from three seconds in, because the first
//! moment of a film is a black screen or a title more often than it is the film.
//! A film shorter than that is drawn from its start.
//!
//! What the picture is of is supplied as text to `console-core-portable-network-graphics-files`:
//! the address of the thing and when it last changed. The thumbnail standard
//! names those fields; the PNG crate owns how they are written into a file.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use console_device_content_types::MimeType;
use console_core_bytes::Bytes;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_portable_network_graphics_files::{Picture, PngError, Text, encoded_with_text};
use console_media_film_decoding::{FilmError, FilmFiles, open};
use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_workers::Cores;
use console_media_pictures::{PictureError, PictureSources, decoded, fit_within};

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

#[must_use = "this effect does nothing until it is run"]
pub fn address<Files: FileSystem>(path: &Path) -> impl Effect<Option<String>, Never, Files> {
  move |files: &mut Files| {
    let real = match filesystem::canonicalize(path).run(files) {
      Ok(real) => real,
      Err(_not_resolved) => path.to_path_buf(),
    };

    let absolute = match real.is_absolute().then_some(real) {
      Some(absolute) => absolute,
      None => return Ok(None),
    };

    let Ok(url) = console_operating_system_file_uniform_resource_locators::url(&absolute);

    Ok(Some(url))
  }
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

#[must_use = "this effect does nothing until it is run"]
pub fn drawn<'request, Films: FilmFiles, Pictures: PictureSources>(
  cores: Cores,
  thing: &'request Path,
  kind: &'request MimeType,
  stamp: Option<Stamp<'request>>,
) -> impl Effect<Option<Bytes>, ThumbnailError, (Films, Pictures)> {
  move |(films, pictures): &mut (Films, Pictures)| {
    let loaded = load_picture(cores, thing, kind, films, pictures)?;
    let Ok(text) = draw_text(stamp);

    match loaded {
      Some(picture) => encoded_with_text(&picture, &text)
        .map(|bytes| Some(Bytes::from(bytes)))
        .map_err(ThumbnailError::Unwritten),
      None => Ok(None),
    }
  }
}

fn load_picture(
  cores: Cores,
  thing: &Path,
  kind: &MimeType,
  films: &mut impl FilmFiles,
  pictures: &mut impl PictureSources,
) -> Result<Option<Picture>, ThumbnailError> {
  let within = Size {
    width: SIDE,
    height: SIDE,
  };

  let film = match kind.family() {
    Ok("video") => into_a_film(cores, thing, within, films),
    Ok(_family) => Ok(None),
  };

  let frame = film.map_err(ThumbnailError::Unplayed)?;

  match frame {
    Some(picture) => Ok(Some(picture)),
    None => decoded(cores, thing, within)
      .run(pictures)
      .map_err(ThumbnailError::Unread)
      .map(|image| {
        image.map(|pixels| {
          let Ok(size) = pixels.size();
          Picture {
            size,
            bytes: pixels.bytes,
          }
        })
      }),
  }
}

fn draw_text(stamp: Option<Stamp<'_>>) -> core::result::Result<Vec<Text<'_>>, Never> {
  Ok(match stamp {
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
  })
}

fn into_a_film(
  cores: Cores,
  thing: &Path,
  within: Size<u32>,
  files: &mut impl FilmFiles,
) -> Result<Option<Picture>, FilmError> {
  let opened = open(thing).run(files)?;

  let film = match opened {
    Some(film) => film,
    None => return Ok(None),
  };

  into_a_film_run_shared(cores, within, &film)
}

fn into_a_film_run_shared(
  cores: Cores,
  within: Size<u32>,
  film: &console_media_film_decoding::Film,
) -> Result<Option<Picture>, FilmError> {
  let pictures = film.pictures(console_media_film_decoding::Seconds(INTO_A_FILM), &cores)?;

  let mut pictures_3 = match pictures {
    Some(pictures_2) => pictures_2,
    None => return Ok(None),
  };

  let decoded = console_media_film_decoding::Effect::run(
    console_media_film_decoding::Pictures::next_picture(),
    &mut pictures_3,
  );
  let Ok(()) = console_media_film_decoding::run_shared(pictures_3.close(), &cores);
  let shown = decoded?;

  Ok(shown.map(|shown_3| {
    let (Ok(had), Ok(one)) = (shown_3.size(), Cores::one());
    let Ok(made) = fit_within(had, within);
    let Ok(drawn) = shown_3.color_pixels_at(made, one);

    drawn
  }))
}

pub const URI: &str = "Thumb::URI";

pub const CHANGED: &str = "Thumb::MTime";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp<'a> {
  pub address: &'a str,
  pub changed: &'a str,
}

pub fn fresh(made: SystemTime, changed: SystemTime) -> Result<Fresh, Never> {
  Ok(match made.cmp(&changed) {
    core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Fresh::Yes,
    core::cmp::Ordering::Less => Fresh::Stale,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fresh {
  Yes,
  Stale,
}

#[must_use = "this effect does nothing until it is run"]
pub fn find_thumbnail<'request, Files: FileSystem>(
  store: &'request Path,
  path: &'request Path,
) -> impl Effect<Option<PathBuf>, Never, Files> {
  move |files: &mut Files| find_with(store, path, files)
}

fn find_with(
  store: &Path,
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<Option<PathBuf>, Never> {
  let Ok(url) = address(path).run(files);

  let source = match url {
    Some(address) => address,
    None => return Ok(None),
  };

  let Ok(cached) = of(store, &source);
  let picture = match cached {
    Some(picture) => picture,
    None => return Ok(None),
  };

  check_timestamps(picture, path, files)
}

fn check_timestamps(
  picture: PathBuf,
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<Option<PathBuf>, Never> {
  let made = match filesystem::metadata(&picture)
    .run(files)
    .and_then(|held| held.modified())
  {
    Ok(made) => made,
    Err(_unstamped) => return Ok(None),
  };

  let changed = match filesystem::metadata(path)
    .run(files)
    .and_then(|held| held.modified())
  {
    Ok(changed) => changed,
    Err(_unstamped) => return Ok(None),
  };

  let Ok(freshness) = fresh(made, changed);

  find_freshness(picture, freshness)
}

fn find_freshness(picture: PathBuf, freshness: Fresh) -> Result<Option<PathBuf>, Never> {
  Ok(match freshness {
    Fresh::Yes => Some(picture),
    Fresh::Stale => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::paths::RelativePath;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_geometry::Point;
  use console_core_time::Duration;
  use console_media_film_decoding::LocalFilmFiles;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_media_pictures::LocalPictureSources;
  use std::error::Error;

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
    let stamped = drawn(cores, &at, &MimeType::PNG, Some(stamp))
      .run(&mut (LocalFilmFiles, LocalPictureSources))?;
    let png = stamped.ok_or("no thumbnail")?;
    let unstamped =
      drawn(cores, &at, &MimeType::PNG, None).run(&mut (LocalFilmFiles, LocalPictureSources))?;
    let plain = unstamped.ok_or("no thumbnail")?;
    check_plain(stamp, &png, &plain)
  }

  #[cfg(test)]
  fn check_plain(stamp: Stamp<'_>, png: &Bytes, plain: &Bytes) -> Result<(), Box<dyn Error>> {
    let picture = console_core_portable_network_graphics_files::decoded(png)?;
    let original = console_core_portable_network_graphics_files::decoded(plain)?;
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
    file: (&str, &MimeType),
  ) -> Result<console_core_portable_network_graphics_files::Picture, Box<dyn Error>> {
    let (named, kind) = file;
    let at = fixture(named)?;
    let Ok(cores) = Cores::one();
    let made = drawn(cores, &at, kind, None).run(&mut (LocalFilmFiles, LocalPictureSources))?;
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

    Ok({
      let Ok(seen) = middle_of_neither(said);
      seen
    })
  }

  fn middle_of_neither(said: [u8; 4]) -> core::result::Result<Seen, Never> {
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
    let answers = prepare_answers()?;
    let mut images = answers.into_iter();
    let long_encoded = film_image(&mut images, "long")?;
    let short_encoded = film_image(&mut images, "short")?;
    check_short_encoded(&long_encoded, &short_encoded)
  }

  type FilmResult = Result<Option<Bytes>, ThumbnailError>;

  fn film_image(
    images: &mut impl Iterator<Item = FilmResult>,
    length: &str,
  ) -> Result<Bytes, Box<dyn Error>> {
    let completed = images
      .next()
      .ok_or_else(|| format!("the {length} film did not finish"))?;
    let image = completed?;
    image
      .ok_or_else(|| Box::<dyn Error>::from(format!("nothing was drawn from the {length} film")))
  }

  #[cfg(test)]
  fn prepare_answers() -> Result<Vec<FilmResult>, Box<dyn Error>> {
    let long_file = fixture("console-media-film-decoding/tests/films/dark-then-green.h264.mp4")?;
    let short_file = fixture("console-media-film-decoding/tests/films/red-then-blue.h264.mp4")?;
    let workers = std::num::NonZeroU32::MIN.within_limits_add(1);
    let Ok(cores) = Cores::limited(workers);
    let answers = cores.run(console_operating_system_workers::for_each(
      &[long_file, short_file],
      |path| {
        let Ok(single_core) = Cores::one();

        drawn(single_core, path, &MimeType::VIDEO_MP4, None)
          .run(&mut (LocalFilmFiles, LocalPictureSources))
      },
    ))?;
    Ok(answers)
  }

  #[cfg(test)]
  fn check_short_encoded(
    long_encoded: &Bytes,
    short_encoded: &Bytes,
  ) -> Result<(), Box<dyn Error>> {
    let long = console_core_portable_network_graphics_files::decoded(long_encoded)?;
    let short = console_core_portable_network_graphics_files::decoded(short_encoded)?;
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
      &MimeType::JPEG,
    ))?;
    let at =
      fixture("console-core-joint-photographic-experts-group-files/tests/pictures/full.jpg")?;
    let measured = LocalPictureSources::run(console_media_pictures::measure(&at))?;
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
    let Ok(said) = LocalFiles::run(address(Path::new("/home/ada/Pictures/a day out.jpg")));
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

    assert_eq!(
      LocalFiles::run(address(&roundabout)),
      LocalFiles::run(address(&real))
    );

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
      let Ok(said) =
        console_operating_system_file_uniform_resource_locators::url(Path::new(path));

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

  #[test]
  fn lookup_finds_a_current_thumbnail_and_skips_a_stale_one() -> Result<(), Box<dyn Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("thumbnail-lookup"),
    )?;
    check_lookup(&root)?;
    LocalFiles::run(filesystem::remove_folder_tree(root))?;
    Ok(())
  }

  fn check_lookup(root: &Path) -> Result<(), Box<dyn Error>> {
    let source = root.join("image.jpg");
    let cache = root.join("cache");
    let Ok(cache_store) = store(&cache);
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &source, b"source",
    ))?;
    let Ok(location) = LocalFiles::run(address(&source));
    let url = location.ok_or("source URL")?;
    let thumbnail = thumbnail_path(&cache_store, &url)?;

    assert_eq!(
      LocalFiles::run(find_thumbnail(&cache_store, &source)),
      Ok(None)
    );

    LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      &thumbnail,
      b"thumbnail",
    ))?;
    check_freshness(&cache_store, &source, &thumbnail)
  }

  fn check_freshness(
    cache_store: &Path,
    source: &Path,
    thumbnail: &Path,
  ) -> Result<(), Box<dyn Error>> {
    let file = LocalFiles::run(filesystem::open_read_only(thumbnail))?;
    let original = LocalFiles::run(filesystem::open_read_only(source))?;
    let epoch = SystemTime::UNIX_EPOCH;
    let later = epoch
      .checked_add(Duration::from_secs(60))
      .ok_or("later time")?;
    set_modified([(&original, epoch), (&file, later)])?;

    assert_eq!(
      LocalFiles::run(find_thumbnail(cache_store, source)),
      Ok(Some(thumbnail.to_path_buf()))
    );

    set_modified([(&original, later), (&file, epoch)])?;

    assert_eq!(
      LocalFiles::run(find_thumbnail(cache_store, source)),
      Ok(None)
    );

    Ok(())
  }

  fn set_modified(times: [(&std::fs::File, SystemTime); 2]) -> Result<(), Box<dyn Error>> {
    for (mut file, time) in times {
      filesystem::set_file_modified(time).run(&mut file)?;
    }

    Ok(())
  }
}
