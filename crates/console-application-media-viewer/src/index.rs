//! Everything on this device that can be shown, in one list under its letter.
//!
//! The Media page was the folder the picture came out of, which is the right
//! answer to "what else is beside this" and the wrong one to "what have I
//! got". A film fetched by the download panel lands in Videos, a photograph
//! lands in Pictures, and the viewer pressed on the home screen opens Pictures
//! -- so the films were on the device, in a folder with a name, and there was
//! no road to them from the panel that shows films. What a person asks a
//! viewer for is their pictures and their films, not the directory tree they
//! happen to be filed in.
//!
//! So this walks the folders a person keeps media in and puts what it finds
//! under a heading for the letter it starts with, the way anyone's shelf of
//! anything is arranged. The reel is untouched: next and previous still walk
//! the folder the thing being watched is in, because that is what next means
//! while you are looking at one of a set.
//!
//! ## Which folders, and why not the whole home
//!
//! Pictures, Videos and Downloads, and the folder the panel was opened on when
//! it is not already inside one of them. The whole home directory was the
//! first answer and it is the wrong one on this device in particular: a game
//! installs thousands of textures and title cards under it, every one of them
//! a `.png` this panel would claim it could show, and a list of a person's
//! photographs with four thousand sprite sheets in it is not a list of their
//! photographs. The three folders are where everything that arrives here
//! actually arrives -- `console_application_downloads::getting` writes films into Videos
//! and the browser writes into Downloads -- so what is left out is what
//! someone filed by hand somewhere else, and the folder they opened is the
//! way back to that.
//!
//! The heading itself is `console_panel_user_interface::page`: what letter a row stands under
//! is a question about a list on a screen rather than about media, and the
//! music panel's folder asks it too.
//!
//! ## Nothing here reads a disk
//!
//! The walk is handed a reader, the same way `console_application_music::looking`
//! is, so the shape of a library can be asked about without one on the machine
//! asking. The caps are that crate's and for its reason: a walk that would go
//! on for minutes is a page that never draws, and stopping is better than
//! either.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::kinds::MediaType;

const ENOUGH: u32 = 4000;

const FAR: u32 = 400;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Read {
  pub name: String,
  pub path: PathBuf,
  pub entry: Entry,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entry {
  Directory,
  Media(MediaType),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found {
  pub name: String,
  pub path: PathBuf,
  pub media: MediaType,
}

pub fn outermost(folders: &[PathBuf]) -> Result<Vec<PathBuf>, Never> {
  let every: BTreeSet<&Path> = folders.iter().map(PathBuf::as_path).collect();
  let mut kept: Vec<PathBuf> = Vec::new();
  let mut already: BTreeSet<&Path> = BTreeSet::new();

  for folder in folders {
    match folder
      .ancestors()
      .skip(1)
      .find(|above| every.contains(above))
    {
      Some(_ancestor) => {}
      None => kept.extend(already.insert(folder.as_path()).then(|| folder.clone())),
    }
  }

  Ok(kept)
}

pub fn under<Source>(
  folders: &[PathBuf],
  source: &mut Source,
  read: impl Fn(&Path, &mut Source) -> Result<Vec<Read>, Never>,
) -> Result<Vec<Found>, Never> {
  let mut waiting: VecDeque<PathBuf> = folders.iter().cloned().collect();
  let mut found = Vec::new();

  for _ in 0..FAR {
    let Ok(many) = console_core_number_conversion::fitted::<_, u32>(found.len());
    let at = match (many, waiting.pop_front()) {
      (0..ENOUGH, Some(at)) => at,
      (ENOUGH.., _) | (_, None) => break,
    };
    let Ok(entries) = read(&at, source);

    let Ok(()) = collect_entries(entries, &mut waiting, &mut found);
  }

  sorted(found)
}

fn collect_entries(
  entries: Vec<Read>,
  waiting: &mut VecDeque<PathBuf>,
  found: &mut Vec<Found>,
) -> Result<(), Never> {
  for thing in entries
    .into_iter()
    .reject(|thing| thing.name.starts_with('.'))
  {
    match thing.entry {
      Entry::Directory => waiting.push_back(thing.path),
      Entry::Media(media) => found.push(Found {
        name: thing.name,
        path: thing.path,
        media,
      }),
    }
  }

  Ok(())
}

pub fn sorted(mut found: Vec<Found>) -> Result<Vec<Found>, Never> {
  found.sort_by(|one, other| {
    let Ok(first) = console_panel_user_interface::page::sort_rank(&one.name);
    let Ok(second) = console_panel_user_interface::page::sort_rank(&other.name);

    first
      .cmp(&second)
      .then_with(|| one.name.to_lowercase().cmp(&other.name.to_lowercase()))
      .then_with(|| one.path.cmp(&other.path))
  });
  found.dedup_by(|one, other| one.path == other.path);

  Ok(found)
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use std::collections::BTreeMap;
  use std::ffi::OsStr;

  use crate::kinds::Kind;
  use crate::paths::Name;

  use console_device_content_types::MimeType;
  use console_core_number_conversion::index;

  use super::*;

  fn fixture_path(name: &str) -> Result<PathBuf, Never> {
    let base = PathBuf::from("/home/someone/Pictures");
    let Ok(part) = Name::new(OsStr::new(name));

    Ok(match part {
      Some(name_2) => base.join(name_2),
      None => base,
    })
  }

  fn at((name, written): (&str, &str)) -> Result<Option<Read>, Never> {
    let Ok(path) = fixture_path(name);
    let Ok(detected) = MimeType::parse(written);

    Ok(detected.and_then(|mime| {
      let Ok(classified) = MediaType::from_mime(&mime);

      classified.map(|media| Read {
        name: String::from(name),
        path,
        entry: Entry::Media(media),
      })
    }))
  }

  fn reader(at: &Path, tree: &mut BTreeMap<PathBuf, Vec<Read>>) -> Result<Vec<Read>, Never> {
    Ok(match tree.get(at) {
      Some(read) => read.clone(),
      None => Vec::new(),
    })
  }

  fn one_folder(names: &[(&str, &str)]) -> Result<BTreeMap<PathBuf, Vec<Read>>, Never> {
    let things = names
      .iter()
      .flat_map(|(name, mime)| {
        let Ok(read) = at((name, mime));

        read
      })
      .collect();

    Ok(BTreeMap::from([(
      PathBuf::from("/home/someone/Pictures"),
      things,
    )]))
  }

  fn under(mut tree: BTreeMap<PathBuf, Vec<Read>>) -> Result<Vec<Found>, Never> {
    super::under(
      &[PathBuf::from("/home/someone/Pictures")],
      &mut tree,
      reader,
    )
  }

  #[test]
  fn a_picture_and_a_film_are_both_in_the_list_and_a_document_is_not() {
    let Ok(tree) = one_folder(&[
      ("beach.jpg", "image/jpeg"),
      ("notes.txt", "text/plain"),
      ("holiday.unknown", "video/vnd.example-format"),
    ]);
    let Ok(walked) = under(tree);
    let names: Vec<_> = walked
      .iter()
      .map(|found| {
        let Ok(kind) = found.media.kind();
        let Ok(mime) = found.media.mime();

        (found.name.as_str(), kind, mime.as_ref())
      })
      .collect();

    assert_eq!(
      names,
      [
        ("beach.jpg", Kind::Picture, "image/jpeg"),
        ("holiday.unknown", Kind::Film, "video/vnd.example-format"),
      ]
    );
  }

  #[test]
  fn the_walk_goes_into_the_folders_it_finds() {
    let Ok(file) = at(("boat.png", "image/png"));
    let pictures = file.into_iter().map(|mut boat| {
      boat.path = PathBuf::from("/home/someone/Pictures/2019/boat.png");
      boat
    });
    let tree = BTreeMap::from([
      (
        PathBuf::from("/home/someone/Pictures"),
        vec![Read {
          name: String::from("2019"),
          path: PathBuf::from("/home/someone/Pictures/2019"),
          entry: Entry::Directory,
        }],
      ),
      (
        PathBuf::from("/home/someone/Pictures/2019"),
        pictures.collect(),
      ),
    ]);

    let Ok(walked) = under(tree);

    assert_eq!(walked.len(), 1);
    assert_eq!(
      walked.first().map(|found| found.name.as_str()),
      Some("boat.png")
    );
  }

  #[test]
  fn a_hidden_thing_is_not_someones_media_and_neither_is_what_is_under_it() {
    let Ok(thumbnail) = at((".thumbnail.jpg", "image/jpeg"));
    let Ok(kept) = at(("kept.jpg", "image/jpeg"));
    let tree = BTreeMap::from([
      (
        PathBuf::from("/home/someone/Pictures"),
        thumbnail
          .into_iter()
          .chain([Read {
            name: String::from(".cache"),
            path: PathBuf::from("/home/someone/Pictures/.cache"),
            entry: Entry::Directory,
          }])
          .collect(),
      ),
      (
        PathBuf::from("/home/someone/Pictures/.cache"),
        kept.into_iter().collect(),
      ),
    ]);

    assert_eq!(under(tree), Ok(Vec::new()));
  }

  #[test]
  fn the_list_is_in_the_order_someone_reads_it_and_case_is_not_a_sort() {
    let Ok(tree) = one_folder(&[
      ("zebra.jpg", "image/jpeg"),
      ("Apple.jpg", "image/jpeg"),
      ("apricot.jpg", "image/jpeg"),
    ]);
    let Ok(walked) = under(tree);
    let names: Vec<&str> = walked.iter().map(|found| found.name.as_str()).collect();

    assert_eq!(names, ["Apple.jpg", "apricot.jpg", "zebra.jpg"]);
  }

  #[test]
  fn the_numbers_come_first_and_what_begins_with_neither_comes_last() {
    let Ok(tree) = one_folder(&[
      ("_draft.png", "image/png"),
      ("boat.png", "image/png"),
      ("2019.png", "image/png"),
    ]);
    let Ok(walked) = under(tree);
    let names: Vec<&str> = walked.iter().map(|found| found.name.as_str()).collect();

    assert_eq!(
      names,
      ["2019.png", "boat.png", "_draft.png"],
      "Other is a heading, not a letter"
    );
  }

  #[test]
  fn a_folder_inside_another_is_walked_once_rather_than_twice() {
    let Ok(kept) = outermost(&[
      PathBuf::from("/home/someone/Pictures"),
      PathBuf::from("/home/someone/Pictures/2019"),
      PathBuf::from("/home/someone/Videos"),
      PathBuf::from("/home/someone/Videos"),
    ]);

    assert_eq!(
      kept,
      vec![
        PathBuf::from("/home/someone/Pictures"),
        PathBuf::from("/home/someone/Videos")
      ]
    );
  }

  #[test]
  fn a_walk_down_a_tree_with_no_bottom_stops_rather_than_never_drawing() {
    let deep = FAR.within_limits_add(50);
    let mut tree: BTreeMap<PathBuf, Vec<Read>> = BTreeMap::new();

    for step in 0..deep {
      let Ok(depth) = index(step);
      let Ok(deeper) = index(step.within_limits_add(1));
      let Ok(here) = fixture_path(&"down".repeat(depth));
      let Ok(below) = fixture_path(&"down".repeat(deeper));
      let Ok(picture) = at((&format!("{step:05}.jpg"), "image/jpeg"));

      tree.insert(
        here,
        [Read {
          name: String::from("down"),
          path: below,
          entry: Entry::Directory,
        }]
        .into_iter()
        .chain(picture)
        .collect(),
      );
    }

    let Ok(walked) = under(tree);

    assert_eq!(
      Ok(walked.len()),
      index(FAR),
      "the walk read {FAR} folders and stopped"
    );
  }
}
