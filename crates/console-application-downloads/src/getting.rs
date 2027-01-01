//! What fetches one thing, and where it lands.
//!
//! Nothing is asked. A person who typed a song's name has said what they want,
//! and a list of formats is a question about codecs asked of someone holding a
//! handheld. So the file is chosen by a rule written once, here: the smallest
//! one that is still worth having on this screen.
//!
//! For sound that is the best the site has, because the best audio a site keeps
//! is already the small one -- four minutes of opus is four megabytes, and the
//! streams under it are the ones that sound like a telephone. For a film it is
//! the other way round: the largest is four times the size of the one this
//! screen can show, so the rule is the smallest file at the height worth
//! having.
//!
//! The picture goes inside the file either way. A song with no cover is a row
//! in the music panel with a gray square where the sleeve should be, and the
//! picture is on the page the thing was fetched from anyway.
//!
//! A book is none of that. It is one file at one address on Project
//! Gutenberg, fetched with curl into the folder the library reads, and named by
//! its title and its number the way a song is named by its title and its id,
//! so the same question answers whether it is already there.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_device_external_programs::Program;
use console_core_file_names::Stored;
use console_core_never::Never;
use console_device_locations::{Folder, Locations};
use console_operating_system_relative_paths::RelativePath;

use crate::store::Kind;

pub const TALL: &str = "1080";

pub const SOUND: &str = "opus";

pub const FILM: &str = "mkv";

pub const BOOK: &str = "epub";

pub const NAMED: &str = "%(title)s [%(id)s].%(ext)s";

pub const LONGEST_TITLE: u32 = 120;

#[must_use = "this effect does nothing until it is run"]
pub fn into<Places: Locations, Files: FileSystem>(
  kind: Kind,
) -> impl Effect<PathBuf, Never, (Places, Files)> {
  move |services: &mut (Places, Files)| match kind {
    Kind::Sound => console_music_library::library::folder().run(services),
    Kind::Film => {
      let Ok(films) = Folder::Videos.user().run(&mut services.0);

      Ok(match films {
        Some(into) => into,
        None => {
          console_core_logging::warn!("console-downloads: no HOME; a film is fetched into here");

          PathBuf::new()
        }
      })
    }
    Kind::Book => book_folder(&mut services.0),
  }
}

fn book_folder(places: &mut impl Locations) -> Result<PathBuf, Never> {
  let Ok(location) = console_device_locations::home().run(places);

  match location {
    Some(home) => console_device_locations::books_under(&home),
    None => {
      console_core_logging::warn!("console-downloads: no HOME; a book is fetched into here");
      Ok(PathBuf::new())
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fetch<'a> {
  pub kind: Kind,
  pub url: &'a str,
  pub into: &'a Path,
  pub title: &'a str,
}

pub fn arguments(fetch: Fetch<'_>) -> io::Result<Vec<OsString>> {
  let Fetch {
    kind,
    url,
    into,
    title,
  } = fetch;

  match kind {
    Kind::Sound | Kind::Film => {}
    Kind::Book => {
      return book(Fetch {
        kind,
        url,
        into,
        title,
      });
    }
  }

  let said = |word: &str| OsString::from(word);
  let Ok(yt_dlp) = Program::YtDlp.name();

  let mut arguments = vec![
    said(yt_dlp),
    said("--no-playlist"),
    said("--embed-thumbnail"),
    said("--embed-metadata"),
    said("--convert-thumbnails"),
    said("jpg"),
    said("--paths"),
    into.as_os_str().to_owned(),
    said("--output"),
    said(NAMED),
    said("--no-simulate"),
    said("--print"),
    said("after_move:filepath"),
  ];
  arguments.extend(match kind {
    Kind::Sound => vec![
      said("--format"),
      said("bestaudio/best"),
      said("--extract-audio"),
      said("--audio-format"),
      said(SOUND),
    ],
    Kind::Film => vec![
      said("--format"),
      said("bestvideo*+bestaudio/best"),
      said("--format-sort"),
      OsString::from(format!("res:{TALL},+size")),
      said("--merge-output-format"),
      said(FILM),
    ],
    Kind::Book => Vec::new(),
  });
  arguments.push(said("--"));
  arguments.push(said(url));
  Ok(arguments)
}

fn book(fetch: Fetch<'_>) -> io::Result<Vec<OsString>> {
  let Fetch {
    url, into, title, ..
  } = fetch;
  let Ok(curl) = Program::Curl.name();
  let Ok(id) = id_in(url);
  let Ok(file_name) = file_name(title);
  let Ok(standard) = crate::standard_ebooks::publication(url);

  let address = match standard {
    Some(address) => address,
    None => {
      let Ok(address) = crate::gutenberg::publication(url);

      address
    }
  };

  let Ok(named) = Stored {
    title: &file_name,
    id: id.as_deref(),
    ending: BOOK,
  }
  .name();
  let part = format!("{named}{UNFINISHED}");
  let checked = RelativePath::new(Path::new(&part))
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))?;
  let output = into.join(checked);

  let said = |word: &str| OsString::from(word);

  Ok(vec![
    said(curl),
    said("--silent"),
    said("--show-error"),
    said("--fail"),
    said("--location"),
    said("--max-time"),
    said("300"),
    said("--remove-on-error"),
    said("--output"),
    output.into_os_string(),
    said("--write-out"),
    said("%{filename_effective}"),
    said("--"),
    OsString::from(address),
  ])
}

pub fn file_name(title: &str) -> Result<String, Never> {
  let Ok(plain) = file_name_plain(title);

  let plain_2 = plain
    .trim_start_matches(|letter: char| match letter {
      '.' => true,
      _ => letter.is_whitespace(),
    })
    .trim_end();

  Ok(match plain_2.len() {
    0 => "Book".to_string(),
    1.. => plain_2.to_string(),
  })
}

fn file_name_plain(title: &str) -> Result<String, Never> {
  let Ok(longest) = console_core_number_conversion::index(LONGEST_TITLE);

  let plain: String = title
    .chars()
    .map(|letter| {
      match ((letter == '/', letter.is_control()) == (false, false)).then_some(letter) {
        Some(kept) => kept,
        None => ' ',
      }
    })
    .take(longest)
    .collect();
  Ok(plain)
}

pub fn id_in(url: &str) -> Result<Option<String>, Never> {
  let Ok(standard) = crate::standard_ebooks::id_in(url);

  match standard {
    Some(id) => return Ok(Some(id)),
    None => {}
  }

  let after = |mark: &str| url.split_once(mark).map(|(_, rest)| rest);

  let said = match after("watch?v=")
    .or_else(|| after("youtu.be/"))
    .or_else(|| after("shorts/"))
    .or_else(|| after("/v/"))
    .or_else(|| after("/ebooks/"))
  {
    Some(said) => said,
    None => return Ok(None),
  };

  let Ok(before) = id_in_split(said);

  crate::store::valid_id(before)
}

fn id_in_split(said: &str) -> Result<&str, Never> {
  let end = |letter: char| matches!(letter, '&' | '?' | '/' | '#' | '.');

  Ok(match said.split(end).next() {
    Some(before) => before,
    None => said,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Litter {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Have {
  It,
  Not,
}

impl From<bool> for Litter {
  fn from(unfinished: bool) -> Self {
    match unfinished {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl From<bool> for Have {
  fn from(present: bool) -> Self {
    match present {
      true => Self::It,
      false => Self::Not,
    }
  }
}

pub fn leftover(name: impl AsRef<OsStr>) -> Result<Litter, Never> {
  let bytes = name.as_ref().as_encoded_bytes();
  let ends = [b".part".as_slice(), b".ytdl", b".meta"];
  let half = match bytes.windows(6).find(|window| *window == b".temp.") {
    Some(_temporary) => true,
    None => ends.iter().any(|ending| bytes.ends_with(ending)),
  };

  Ok(Litter::from(half))
}

pub fn matches_id(name: &OsStr, id: &str) -> Result<Have, Never> {
  let bytes = name.as_encoded_bytes();
  let marked = bytes.iter().enumerate().any(|(offset, _byte)| {
    bytes
      .get(offset..)
      .and_then(|start| start.strip_prefix(b"["))
      .and_then(|tail| tail.strip_prefix(id.as_bytes()))
      .is_some_and(|end| end.starts_with(b"]"))
  });

  Ok(match Have::from(marked) {
    Have::It => Have::from(leftover(name) == Ok(Litter::No)),
    Have::Not => Have::Not,
  })
}

pub fn have_it(
  names: impl IntoIterator<Item = impl AsRef<OsStr>>,
  id: &str,
) -> Result<Have, Never> {
  Ok(Have::from(
    names
      .into_iter()
      .any(|name| matches_id(name.as_ref(), id) == Ok(Have::It)),
  ))
}

#[doc = "Stream basenames without requiring a native directory handle or a complete listing."]
pub trait DownloadNames {
  fn names(&mut self, folder: &Path) -> io::Result<impl Iterator<Item = OsString>>;
}

impl DownloadNames for console_operating_system_atomic_writes::LocalFiles {
  fn names(&mut self, folder: &Path) -> io::Result<impl Iterator<Item = OsString>> {
    let entries = filesystem::read_directory(folder).run(self)?;
    Ok(entries.flatten().map(|entry| entry.file_name()))
  }
}

#[derive(Default)]
pub struct Present<'a>(BTreeSet<&'a [u8]>);

impl Present<'_> {
  pub fn has(&self, id: &str) -> Result<Have, Never> {
    Ok(Have::from(self.0.contains(id.as_bytes())))
  }
}

#[doc = "Read the folder once and retain only IDs in the query."]
#[must_use = "this effect does nothing until it is run"]
pub fn present<'a, Files: DownloadNames>(
  folder: &'a Path,
  ids: impl Iterator<Item = &'a str> + 'a,
) -> impl Effect<Present<'a>, Never, Files> {
  move |files: &mut Files| {
    let (unusual, plain): (Vec<_>, Vec<_>) = ids.partition(|id| id.contains(['[', ']']));
    let missing: BTreeSet<_> = plain
      .into_iter()
      .chain(unusual.iter().copied())
      .map(str::as_bytes)
      .collect();

    match missing.len() {
      0 => return Ok(Present::default()),
      1.. => {}
    }

    match files.names(folder) {
      Ok(entries) => scan_names(entries, missing, &unusual),
      Err(_unreadable) => Ok(Present::default()),
    }
  }
}

fn scan_names<'a>(
  names: impl Iterator<Item = OsString>,
  mut missing: BTreeSet<&'a [u8]>,
  unusual: &[&str],
) -> Result<Present<'a>, Never> {
  let mut found = Present::default();

  for name in names {
    let Ok(()) = check_name(&name, &mut missing, unusual, &mut found);

    match missing.len() {
      0 => break,
      1.. => {}
    }
  }

  Ok(found)
}

#[doc = "Keep exact matching for IDs that contain a literal bracket. Read ordinary tags as bytes so a non-UTF-8 title does not hide them."]
fn check_name<'a>(
  name: &OsStr,
  missing: &mut BTreeSet<&'a [u8]>,
  unusual: &[&str],
  found: &mut Present<'a>,
) -> Result<(), Never> {
  let Ok(litter) = leftover(name);

  match litter {
    Litter::Yes => return Ok(()),
    Litter::No => {}
  }

  let tags = name
    .as_encoded_bytes()
    .split(|byte| *byte == b'[')
    .skip(1)
    .flat_map(|part| part.split_inclusive(|byte| *byte == b']').next())
    .flat_map(|tag| tag.strip_suffix(b"]"));

  for tag in tags {
    found.0.extend(missing.take(tag));
  }

  for id in unusual
    .iter()
    .reject(|id| matches_id(name, id) != Ok(Have::It))
  {
    found.0.extend(missing.take(id.as_bytes()));
  }

  Ok(())
}

pub const UNFINISHED: &str = ".part";

pub fn finished(part: &str) -> Result<Option<&str>, Never> {
  Ok(part.strip_suffix(UNFINISHED))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Book<'a> {
  pub id: &'a str,
  pub title: &'a str,
}

pub fn copies(
  names: impl IntoIterator<Item = String>,
  book: Book<'_>,
) -> Result<Vec<String>, Never> {
  let mark = format!("[{}]", book.id);
  let Ok(called) = file_name(book.title);
  let untagged = format!("{called}.{BOOK}");

  Ok(
    names
      .into_iter()
      .reject(|name| {
        let Ok(litter) = leftover(name);
        let stem = name.rsplit_once(" [").map(|(stem, _)| stem);
        let same = matches!(
          (
            name.contains(&mark),
            stem == Some(called.as_str()),
            *name == untagged
          ),
          (true, _, _) | (_, true, _) | (_, _, true)
        );

        match (litter, same) {
          (Litter::No, true) => !name.ends_with(&format!(".{BOOK}")),
          _ => true,
        }
      })
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn holds<'a, Files: filesystem::FileSystem>(
  folder: &'a Path,
  id: &'a str,
) -> impl Effect<Have, Never, Files> {
  move |files: &mut Files| {
    let reading = match filesystem::read_directory(folder).run(files) {
      Ok(reading) => reading,
      Err(_unreadable) => return Ok(Have::Not),
    };

    have_it(reading.flatten().map(|entry| entry.file_name()), id)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Folder<I>(Option<I>);

  impl<I: Iterator<Item = OsString>> DownloadNames for Folder<I> {
    fn names(&mut self, _: &Path) -> io::Result<impl Iterator<Item = OsString>> {
      self
        .0
        .take()
        .ok_or_else(|| io::Error::other("folder read twice"))
    }
  }

  #[test]
  fn one_read_agrees_with_individual_checks() {
    let names = [
      "title [a].opus",
      "other [b].part",
      "[a] [c].epub",
      "[a[b]c].opus",
      "title.temp.[d].mp4",
      "file [e].ytdl",
    ]
    .map(OsString::from);
    let ids = ["a", "b", "c", "a[b]c", "d", "e", "missing", "a"];
    let mut folder = Folder(Some(names.iter().cloned()));
    let Ok(result) = present(Path::new("music"), ids.into_iter()).run(&mut folder);

    for id in ids {
      assert_eq!(result.has(id), have_it(&names, id), "{id}");
    }

    assert!(folder.0.is_none());
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_downloads() {
    let names = (0..1_000_000).map(|id| OsString::from(format!("Track [{id}].opus")));
    let mut folder = Folder(Some(names));
    let ids = ["0", "999999", "missing"];
    let Ok(result) = present(Path::new("music"), ids.into_iter()).run(&mut folder);
    assert_eq!(result.has("0"), Ok(Have::It));
    assert_eq!(result.has("999999"), Ok(Have::It));
    assert_eq!(result.has("missing"), Ok(Have::Not));
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_conversion_candidates() {
    use crate::same::{Wants, wants};
    let names = ["A.FLAC", "B.wav", "C.mp3", "D.m4a", "E.opus"];
    let Ok(count) = console_core_number_conversion::fixed_index(
      (0..200_000)
        .flat_map(|_| names)
        .reject(|name| wants(std::hint::black_box(name)) != Ok(Wants::Made(Kind::Sound)))
        .count(),
    );
    assert_eq!(count, 800_000);
  }

  fn words(kind: Kind) -> io::Result<Vec<OsString>> {
    arguments(Fetch {
      kind,
      url: "https://youtu.be/abc",
      into: Path::new("/home/ada/Music"),
      title: "abc",
    })
  }

  fn after<'a>(arguments: &'a [OsString], flag: &str) -> Result<Option<&'a str>, Never> {
    Ok(
      arguments
        .iter()
        .skip_while(|word| *word != flag)
        .nth(1)
        .and_then(|word| word.to_str()),
    )
  }

  #[test]
  fn the_thing_that_fetches_is_yt_dlp_and_the_link_is_the_last_word() -> io::Result<()> {
    let said = words(Kind::Sound)?;
    let Ok(yt_dlp) = Program::YtDlp.name();

    assert_eq!(said.first().and_then(|word| word.to_str()), Some(yt_dlp));
    assert!(
      said.ends_with(&[OsString::from("--"), OsString::from("https://youtu.be/abc")]),
      "a link is a link and never a flag"
    );

    Ok(())
  }

  #[test]
  fn a_film_is_the_smallest_file_at_the_height_this_screen_can_show() -> io::Result<()> {
    let said = words(Kind::Film)?;
    let sort = format!("res:{TALL},+size");

    assert_eq!(after(&said, "--format-sort"), Ok(Some(sort.as_str())));
    assert_eq!(after(&said, "--merge-output-format"), Ok(Some(FILM)));

    Ok(())
  }

  #[test]
  fn sound_is_the_best_the_site_has_and_is_unwrapped_rather_than_encoded() -> io::Result<()> {
    let said = words(Kind::Sound)?;

    assert_eq!(after(&said, "--format"), Ok(Some("bestaudio/best")));
    assert_eq!(after(&said, "--audio-format"), Ok(Some(SOUND)));

    Ok(())
  }

  #[test]
  fn the_picture_goes_inside_the_file_whichever_kind_it_is() -> io::Result<()> {
    for kind in Kind::BOTH {
      let said = words(kind)?;

      assert!(said.contains(&OsString::from("--embed-thumbnail")));
    }

    Ok(())
  }

  #[test]
  fn a_fetched_song_is_named_the_way_the_music_library_reads_a_name() -> io::Result<()> {
    let said = words(Kind::Sound)?;

    assert_eq!(after(&said, "--output"), Ok(Some(NAMED)));
    assert_eq!(
      Stored {
        title: "%(title)s",
        id: Some("%(id)s"),
        ending: "%(ext)s"
      }
      .name(),
      Ok(NAMED.to_string())
    );
    assert_eq!(
      console_core_file_names::title("Africa [FTQbiNvZqaY].opus"),
      Ok("Africa".to_string()),
    );

    Ok(())
  }

  #[test]
  fn a_folder_that_already_holds_it_is_known_by_the_id_in_the_name() {
    let names = [
      "Africa [FTQbiNvZqaY].opus".to_string(),
      "notes.txt".to_string(),
    ];
    assert_eq!(have_it(names.clone(), "FTQbiNvZqaY"), Ok(Have::It));
    assert_eq!(have_it(names, "qU9mHegkTc4"), Ok(Have::Not));
  }

  #[test]
  fn what_a_failed_fetch_left_behind_is_not_having_it() {
    let litter = ["Africa [FTQbiNvZqaY].temp.opus".to_string()];
    assert_eq!(have_it(litter, "FTQbiNvZqaY"), Ok(Have::Not));
  }

  #[test]
  fn the_sites_name_for_a_thing_is_read_out_of_a_link_to_it() {
    let id = Some("jNQXAC9IVRw".to_string());
    assert_eq!(
      id_in("https://www.youtube.com/watch?v=jNQXAC9IVRw"),
      Ok(id.clone())
    );
    assert_eq!(
      id_in("https://www.youtube.com/watch?v=jNQXAC9IVRw&t=42"),
      Ok(id.clone())
    );
    assert_eq!(id_in("https://youtu.be/jNQXAC9IVRw"), Ok(id.clone()));
    assert_eq!(id_in("https://www.youtube.com/shorts/jNQXAC9IVRw"), Ok(id));
    assert_eq!(id_in("https://example.com/a-film.mp4"), Ok(None));
  }

  #[test]
  fn a_book_is_its_gutenberg_number_named_the_way_a_song_is() -> io::Result<()> {
    let arguments = arguments(Fetch {
      kind: Kind::Book,
      url: "https://www.gutenberg.org/ebooks/84",
      into: Path::new("/home/ada/Books"),
      title: "Frankenstein; or/the modern prometheus",
    })?;

    assert_eq!(
      after(&arguments, "--output"),
      Ok(Some(
        "/home/ada/Books/Frankenstein; or the modern prometheus [84].epub.part"
      ))
    );
    assert_eq!(
      arguments.last().and_then(|word| word.to_str()),
      Some("https://www.gutenberg.org/ebooks/84.epub3.images")
    );
    assert_eq!(
      have_it(["Frankenstein [84].epub".to_string()], "84"),
      Ok(Have::It)
    );

    Ok(())
  }

  #[test]
  fn a_book_held_under_its_id_or_its_title_from_either_library_is_the_same_book() {
    let names = [
      "Meditations [2680].epub",
      "Meditations [marcus-aurelius_meditations_george-long].epub",
      "Meditations.epub",
      "Meditations [2680].epub.part",
      "Meditations and Other Essays [999].epub",
      "Frankenstein [84].epub",
    ]
    .map(str::to_string);

    assert_eq!(
      copies(
        names,
        Book {
          id: "2680",
          title: "Meditations"
        }
      ),
      Ok(vec![
        "Meditations [2680].epub".to_string(),
        "Meditations [marcus-aurelius_meditations_george-long].epub".to_string(),
        "Meditations.epub".to_string(),
      ])
    );
    assert_eq!(
      finished("/home/ada/Books/Meditations [2680].epub.part"),
      Ok(Some("/home/ada/Books/Meditations [2680].epub"))
    );
  }

  #[test]
  fn a_title_cannot_leave_the_folder_it_is_written_into() {
    assert_eq!(
      file_name("../../.bashrc"),
      Ok("bashrc".to_string()),
      "nor hide in it"
    );
    assert_eq!(file_name("..."), Ok("Book".to_string()));
  }

  #[test]
  fn what_a_failed_fetch_leaves_behind_is_known_by_its_name() {
    assert_eq!(leftover("Africa [x].temp.opus"), Ok(Litter::Yes));
    assert_eq!(leftover("Africa [x].meta"), Ok(Litter::Yes));
    assert_eq!(leftover("Africa [x].opus.part"), Ok(Litter::Yes));
    assert_eq!(leftover("Africa [x].opus"), Ok(Litter::No));
    assert_eq!(leftover("Africa [x].mkv"), Ok(Litter::No));
  }
}
