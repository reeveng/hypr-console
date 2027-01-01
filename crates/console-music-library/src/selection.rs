//! The library's explicit visibility selections. Source files stay in place.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Effect, Reader, Stored, Writer, filesystem, run_shared};
use console_core_never::Never;
use console_device_locations::{Base, Locations};

#[derive(Debug, Default)]
pub struct Selection(BTreeMap<PathBuf, Visibility>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
  Included,
  Hidden,
}

enum Change {
  Recorded,
  Unchanged,
}

fn location(places: &mut impl Locations) -> io::Result<PathBuf> {
  let Ok(state) = Base::State.ours().run(places);
  let root =
    state.ok_or_else(|| io::Error::other("Music Library state directory is unavailable"))?;

  Ok(root.join("music").join("recording-selections-v1"))
}

impl Selection {
  #[must_use = "this effect does nothing until it is run"]
  pub fn load<Places: Locations, Files: Reader>() -> impl Effect<Self, io::Error, (Places, Files)>
  {
    |(places, files): &mut (Places, Files)| {
      let path = location(places)?;

      Self::load_from(&path, files)
    }
  }

  fn load_from(path: &Path, files: &mut impl Reader) -> io::Result<Self> {
    let Ok(stored) = console_operating_system_atomic_writes::read(path).run(files);

    match stored {
      Stored::Absent => Ok(Self::default()),
      Stored::Failed(fault) => Err(io::Error::other(fault)),
      Stored::Text(text) => Self::parse(&text),
    }
  }

  fn parse(text: &str) -> io::Result<Self> {
    let mut paths = BTreeMap::new();

    for line in text.lines() {
      let (visibility, url) = match line.split_once(' ') {
        Some(("include", url)) => (Visibility::Included, url),
        Some(("hide", url)) => (Visibility::Hidden, url),
        Some(_) | None => return Err(io::Error::other("invalid Music Library selection")),
      };
      let Ok(decoded) = console_operating_system_file_uniform_resource_locators::path(url);
      let path =
        decoded.ok_or_else(|| io::Error::other("invalid file URL in Music Library selection"))?;
      let _old = paths.insert(path, visibility);
    }

    Ok(Self(paths))
  }

  pub fn decision(&self, path: &Path) -> Result<Option<Visibility>, Never> {
    Ok(self.0.get(path).copied())
  }

  pub fn visibility(&self, path: &Path) -> Result<Visibility, Never> {
    let Ok(decision) = self.decision(path);

    Ok(match decision {
      Some(visibility) => visibility,
      None => Visibility::Included,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn apply<Places: Locations, Files: FileSystem + Reader + Writer>(
    changes: &[(PathBuf, Visibility)],
  ) -> impl Effect<(), io::Error, (Places, Files)> {
    Self::edit(move |selection| {
      for (track, visibility) in changes {
        let _old = selection.0.insert(track.clone(), *visibility);
      }

      Ok(Change::Recorded)
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn copy_decision<'path, Places: Locations, Files: FileSystem + Reader + Writer>(
    from: &'path Path,
    to: &'path Path,
  ) -> impl Effect<(), io::Error, (Places, Files)> {
    Self::edit(move |selection| {
      let Ok(source) = selection.decision(from);
      let Ok(target) = selection.decision(to);

      Ok(match (source, (source == target).then_some(())) {
        (Some(visibility), None) => {
          let _old = selection.0.insert(to.to_path_buf(), visibility);

          Change::Recorded
        }
        (None, _) | (Some(_), Some(())) => Change::Unchanged,
      })
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn forget<Places: Locations, Files: FileSystem + Reader + Writer>(
    paths: &BTreeSet<&Path>,
  ) -> impl Effect<(), io::Error, (Places, Files)> {
    move |services: &mut (Places, Files)| match paths.len() {
      0 => Ok(()),
      1.. => Self::edit(|selection| selection.forget_paths(paths)).run(services),
    }
  }

  fn forget_paths(&mut self, paths: &BTreeSet<&Path>) -> Result<Change, Never> {
    let Ok(before) = console_core_number_conversion::fixed_index(self.0.len());

    match paths.len().cmp(&self.0.len()) {
      Ordering::Less => {
        for path in paths {
          let _old = self.0.remove(*path);
        }
      }
      Ordering::Equal | Ordering::Greater => {
        self.0.retain(|path, _| !paths.contains(path.as_path()))
      }
    }

    let Ok(after) = console_core_number_conversion::fixed_index(self.0.len());

    Ok(match after.cmp(&before) {
      Ordering::Equal => Change::Unchanged,
      Ordering::Less | Ordering::Greater => Change::Recorded,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn edit<Places: Locations, Files: FileSystem + Reader + Writer>(
    change: impl FnOnce(&mut Self) -> Result<Change, Never>,
  ) -> impl Effect<(), io::Error, (Places, Files)> {
    move |(places, files): &mut (Places, Files)| Self::edit_with(change, places, files)
  }

  fn edit_with(
    change: impl FnOnce(&mut Self) -> Result<Change, Never>,
    places: &mut impl Locations,
    files: &mut (impl FileSystem + Reader + Writer),
  ) -> io::Result<()> {
    let path = location(places)?;
    let locked = lock_selection(&path, files)?;
    let mut selection = Self::load_from(&path, files)?;
    let Ok(changed) = change(&mut selection);
    let recorded = record_change(&path, &selection, changed, files);

    drop(locked);

    recorded
  }
}

fn lock_selection(
  path: &Path,
  files: &mut (impl FileSystem + Reader + Writer),
) -> io::Result<std::fs::File> {
  let parent = path
    .parent()
    .ok_or_else(|| io::Error::other("Music Library state has no directory"))?;
  filesystem::create_folders(parent).run(files)?;
  let locked =
    console_operating_system_atomic_writes::open_lock_file(&path.with_extension("lock")).run(files)?;
  run_shared(filesystem::lock(), &locked)?;

  Ok(locked)
}

fn record_change(
  path: &Path,
  selection: &Selection,
  changed: Change,
  files: &mut (impl FileSystem + Reader + Writer),
) -> io::Result<()> {
  match changed {
    Change::Recorded => {
      let Ok(text) = selection.encoded();
      console_operating_system_atomic_writes::whole_with_folders(path, text.as_bytes())
        .run(files)
        .map_err(io::Error::other)
    }
    Change::Unchanged => Ok(()),
  }
}

impl Selection {
  fn encoded(&self) -> Result<String, Never> {
    use std::fmt::Write;
    let mut text = String::new();

    for (track, visibility) in &self.0 {
      let Ok(url) = console_operating_system_file_uniform_resource_locators::url(track);
      let word = match visibility {
        Visibility::Included => "include",
        Visibility::Hidden => "hide",
      };
      let _written = writeln!(text, "{word} {url}");
    }

    Ok(text)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn forgetting_ignores_absent_paths_and_keeps_unrelated_decisions() -> io::Result<()> {
    let mut selection =
      Selection::parse("include file:///music/a.flac\nhide file:///music/b.flac\n")?;
    let paths = BTreeSet::from([Path::new("/music/a.flac")]);
    assert!(matches!(
      selection.forget_paths(&paths),
      Ok(Change::Recorded)
    ));
    assert!(matches!(
      selection.forget_paths(&paths),
      Ok(Change::Unchanged)
    ));
    assert_eq!(
      selection.encoded(),
      Ok("hide file:///music/b.flac\n".to_owned())
    );
    Ok(())
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_library_decisions() {
    let mut selection = Selection(
      (0..1_000_000)
        .map(|id| {
          (
            PathBuf::from(format!("/music/{id:06}.opus")),
            Visibility::Hidden,
          )
        })
        .collect(),
    );
    let last = Path::new("/music/999999.opus");
    let paths = BTreeSet::from([last]);
    assert!(matches!(
      selection.forget_paths(&paths),
      Ok(Change::Recorded)
    ));
    assert_eq!(selection.visibility(last), Ok(Visibility::Included));

    for _ in 0..1_000 {
      assert!(matches!(
        selection.forget_paths(std::hint::black_box(&paths)),
        Ok(Change::Unchanged)
      ));
    }

    assert_eq!(selection.0.len(), 999_999);
    assert_eq!(
      selection.visibility(Path::new("/music/000000.opus")),
      Ok(Visibility::Hidden)
    );
  }

  #[test]
  fn reviewed_and_unreviewed_inclusions_stay_distinct() -> io::Result<()> {
    let initial = "include file:///music/one%0Atrack.flac\nhide file:///music/two.flac\n";
    let selection = Selection::parse(initial)?;
    assert_eq!(
      selection.decision(Path::new("/music/one\ntrack.flac")),
      Ok(Some(Visibility::Included))
    );
    assert_eq!(
      selection.decision(Path::new("/music/unreviewed.flac")),
      Ok(None)
    );
    assert_eq!(
      selection.visibility(Path::new("/music/two.flac")),
      Ok(Visibility::Hidden)
    );
    assert_eq!(selection.encoded(), Ok(initial.to_owned()));

    Ok(())
  }
}
