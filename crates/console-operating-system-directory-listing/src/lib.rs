//! Everything under a directory, however deep, as one list.
//!
//! The walk had been written out in about ten crates, each the same way: a
//! stack of directories, a `while let Some(..) = waiting.pop()`, a `read_dir`
//! and a push for every directory found. EXPLICIT053 asked each of those for
//! the answer its `while` left unnamed, and the answer was the same everywhere,
//! so it is written here once rather than ten times over as a `loop`.
//!
//! It is read a depth at a time: the entries of the directory asked about, then
//! the entries of every directory among those, and so on until a depth has no
//! directory left to open. A caller that wants the entries in an order sorts
//! them; the order here is a depth at a time and is promised no further.
//!
//! What the caller decides is which directories are opened, because that is
//! what differed between the ten: one stays out of `__pycache__`, one out of
//! the programs a panel was built into, one out of what a copy keeps. A link
//! to a directory is listed and never opened, because a link can point back
//! up the tree it sits in and a walk that follows it does not end.
//! Directory opens refuse links, including a directory replaced by a link
//! after it was listed. Entry types come from that listing, with a relative
//! metadata lookup when the filesystem does not supply them.
//!
//! `files` is the question most callers were asking: every file under a
//! directory, links included, sorted, and a directory that cannot be read
//! walked past.
//!
//! A directory that cannot be read is an entry of its own, `Unlisted`, in the
//! place its contents would have been. A walk over a tree somebody else is
//! writing meets that, and whether it is a fault or a thing to walk past is
//! the caller's to say.

mod queue;
pub use queue::FolderQueue;

use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use std::path::{Path, PathBuf};

use console_operating_system_files_local::listing::read_directory;
pub use console_operating_system_files_local::listing::{Described, Entry, Listed, Unlisted};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Descend {
  Into,
  Past,
}

pub trait Directories {
  fn read(&self, directory: &Path) -> Result<Vec<Described>, Unlisted>;
}

pub struct LocalDirectories;

impl LocalDirectories {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, &'static Self>,
  ) -> Result<Value, Failure> {
    effect.provide(&Self).run(&mut ())
  }
}

impl Directories for LocalDirectories {
  fn read(&self, directory: &Path) -> Result<Vec<Described>, Unlisted> {
    read_directory(directory)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn recursive<'directories, 'root, DirectoryService, DescentRule>(
  root: &'root Path,
  descend: DescentRule,
) -> impl Effect<
  Walk<'directories, DirectoryService, DescentRule>,
  Never,
  &'directories DirectoryService,
> + use<'directories, 'root, DirectoryService, DescentRule>
where
  DirectoryService: Directories + ?Sized + 'directories,
  DescentRule: Fn(&Path) -> Descend,
{
  move |directories: &mut &'directories DirectoryService| {
    DescribedWalk::new(*directories, root, descend).map(Walk)
  }
}

pub struct Walk<'directories, DirectoryService: ?Sized, DescentRule>(
  DescribedWalk<'directories, DirectoryService, DescentRule>,
);

struct DescribedWalk<'directories, DirectoryService: ?Sized, DescentRule> {
  directories: &'directories DirectoryService,
  descend: DescentRule,
  depth: Option<Vec<Described>>,
  entries: std::vec::IntoIter<Described>,
}

impl<'directories, DirectoryService, DescentRule>
  DescribedWalk<'directories, DirectoryService, DescentRule>
where
  DirectoryService: Directories + ?Sized,
  DescentRule: Fn(&Path) -> Descend,
{
  fn new(
    directories: &'directories DirectoryService,
    root: &Path,
    descend: DescentRule,
  ) -> Result<Self, Never> {
    let Ok(root_entries) = listed(directories, root);

    Ok(Self {
      directories,
      descend,
      depth: Some(root_entries),
      entries: Vec::new().into_iter(),
    })
  }
}

impl<DirectoryService, DescentRule> Iterator for DescribedWalk<'_, DirectoryService, DescentRule>
where
  DirectoryService: Directories + ?Sized,
  DescentRule: Fn(&Path) -> Descend,
{
  type Item = Described;

  fn next(&mut self) -> Option<Self::Item> {
    match self.entries.next() {
      Some(entry) => return Some(entry),
      None => {}
    }

    let depth = self.depth.take()?;
    let Ok(next) = deeper(self.directories, &depth, &self.descend);
    self.depth = (!next.is_empty()).then_some(next);
    self.entries = depth.into_iter();

    self.entries.next()
  }
}

impl<DirectoryService, DescentRule> Iterator for Walk<'_, DirectoryService, DescentRule>
where
  DirectoryService: Directories + ?Sized,
  DescentRule: Fn(&Path) -> Descend,
{
  type Item = Entry;

  fn next(&mut self) -> Option<Self::Item> {
    self.0.next().map(|entry| {
      entry.map(|found| match found {
        Listed::File(path) | Listed::Directory(path) => path,
      })
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn files<'directories, DirectoryService: Directories + ?Sized + 'directories>(
  root: &Path,
) -> impl Effect<Vec<PathBuf>, Never, &'directories DirectoryService> {
  move |directories: &mut &'directories DirectoryService| {
    let Ok(walk) = DescribedWalk::new(*directories, root, |_: &Path| Descend::Into);
    let mut found: Vec<PathBuf> = walk
      .flat_map(|entry| match entry {
        Ok(Listed::File(path)) => Some(path),
        Ok(Listed::Directory(_path)) => None,
        Err(_unlisted) => None,
      })
      .collect();

    found.sort();

    Ok(found)
  }
}

fn deeper(
  directories: &(impl Directories + ?Sized),
  depth: &[Described],
  descend: &impl Fn(&Path) -> Descend,
) -> Result<Vec<Described>, Never> {
  Ok(
    depth
      .iter()
      .flat_map(|entry| match entry {
        Ok(Listed::Directory(path)) => Some(path),
        Ok(Listed::File(_path)) => None,
        Err(_unlisted) => None,
      })
      .reject(|path| descend(path) != Descend::Into)
      .flat_map(|path| {
        let Ok(entries) = listed(directories, path);

        entries
      })
      .collect(),
  )
}

fn listed(
  directories: &(impl Directories + ?Sized),
  directory: &Path,
) -> Result<Vec<Described>, Never> {
  Ok(match directories.read(directory) {
    Ok(entries) => entries,
    Err(fault) => vec![Err(fault)],
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use std::os::unix::ffi::OsStrExt;

  type Failure = Box<dyn std::error::Error>;

  fn tree(named: &str) -> Result<PathBuf, Failure> {
    let at = tree_named(named)?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at.join("a/b/c/deep"),
      b"",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at.join("skipped/inside/hidden"),
      b"",
    ))?;
    LocalFiles::run(filesystem::symbolic_link(&at, at.join("a/back-up")))?;

    Ok(at)
  }

  fn tree_named(named: &str) -> Result<PathBuf, Failure> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(named),
    )?;

    LocalFiles::run(filesystem::create_folders(at.join("a/b/c")))?;
    LocalFiles::run(filesystem::create_folders(at.join("skipped/inside")))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at.join("top"),
      b"",
    ))?;
    Ok(at)
  }

  fn under(at: &Path, descend: impl Fn(&Path) -> Descend) -> Result<Vec<PathBuf>, Failure> {
    let Ok(walk) = LocalDirectories::run(recursive(at, descend));
    let mut found = walk
      .map(|entry| {
        entry.map(|path| match path.strip_prefix(at) {
          Ok(inside) => inside.to_path_buf(),
          Err(_outside) => path,
        })
      })
      .collect::<Result<Vec<PathBuf>, Unlisted>>()?;

    found.sort();

    Ok(found)
  }

  #[test]
  fn every_depth_is_listed_until_one_has_no_directory_in_it() -> Result<(), Failure> {
    let at = tree("listing-every")?;
    let found = under(&at, |_| Descend::Into)?;

    assert!(found.contains(&PathBuf::from("a/b/c/deep")), "{found:?}");
    assert!(
      found.contains(&PathBuf::from("skipped/inside/hidden")),
      "{found:?}"
    );
    assert!(found.contains(&PathBuf::from("top")), "{found:?}");

    Ok(())
  }

  #[test]
  fn a_directory_the_caller_walks_past_is_listed_and_not_opened() -> Result<(), Failure> {
    let at = tree("listing-past")?;
    let found = under(&at, |path| {
      match path.file_name().and_then(std::ffi::OsStr::to_str) {
        Some("skipped") => Descend::Past,
        Some(_) | None => Descend::Into,
      }
    })?;

    assert!(found.contains(&PathBuf::from("skipped")), "{found:?}");
    assert!(
      !found.contains(&PathBuf::from("skipped/inside")),
      "{found:?}"
    );

    Ok(())
  }

  #[test]
  fn a_link_back_up_the_tree_is_listed_and_not_followed() -> Result<(), Failure> {
    let at = tree("listing-link")?;
    let found = under(&at, |_| Descend::Into)?;

    assert!(found.contains(&PathBuf::from("a/back-up")), "{found:?}");
    assert!(
      !found.contains(&PathBuf::from("a/back-up/top")),
      "{found:?}"
    );

    Ok(())
  }

  #[test]
  fn the_files_are_everything_but_the_directories_and_come_back_sorted() -> Result<(), Failure> {
    let at = tree("listing-files")?;
    let Ok(files) = LocalDirectories::run(files(&at));
    let expected = vec![
      at.join("a/b/c/deep"),
      at.join("a/back-up"),
      at.join("skipped/inside/hidden"),
      at.join("top"),
    ];

    assert_eq!(files, expected);

    Ok(())
  }

  #[test]
  fn a_directory_replaced_by_a_link_during_descent_is_refused() -> Result<(), Failure> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("listing-replaced"),
    )?;
    let outside = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("listing-outside"),
    )?;
    let child = at.join("child");

    LocalFiles::run(filesystem::create_directory(&child))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &outside.join("hidden"),
      b"",
    ))?;

    let Ok(walk) = LocalDirectories::run(recursive(&at, |path| {
      let replaced = LocalFiles::run(filesystem::remove_directory(path))
        .and_then(|()| LocalFiles::run(filesystem::symbolic_link(&outside, path)));

      assert!(matches!(replaced, Ok(())), "{replaced:?}");

      Descend::Into
    }));
    let found: Vec<Entry> = walk.collect();

    assert!(matches!(
      found.as_slice(),
      [Ok(_path), Err(_refused_directory)]
    ));

    check_child(child, found)
  }

  #[cfg(test)]
  fn check_child(
    child: PathBuf,
    found: Vec<core::result::Result<PathBuf, Unlisted>>,
  ) -> Result<(), Failure> {
    for entry in found {
      match entry {
        Ok(path) => assert_eq!(path, child),
        Err(fault) => assert_eq!(fault.directory, child),
      }
    }

    Ok(())
  }

  #[test]
  fn links_to_missing_files_are_still_files() -> Result<(), Failure> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("listing-dangling"),
    )?;
    let link = at.join("dangling");

    LocalFiles::run(filesystem::symbolic_link(at.join("missing"), &link))?;

    let Ok(found) = LocalDirectories::run(files(&at));

    assert_eq!(found, vec![link]);

    Ok(())
  }

  #[test]
  fn names_that_are_not_utf8_are_preserved() -> Result<(), Failure> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("listing-non-utf8"),
    )?;
    let name = std::ffi::OsStr::from_bytes(b"\xff");
    let path = at.join(name);

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(&path, b""))?;

    let Ok(found) = LocalDirectories::run(files(&at));

    assert_eq!(found, vec![path]);

    Ok(())
  }

  #[test]
  fn a_directory_that_is_not_there_is_one_entry_saying_so() {
    let Ok(walk) =
      LocalDirectories::run(recursive(Path::new("/nowhere/at/all"), |_| Descend::Into));
    let found: Vec<Entry> = walk.collect();

    assert_eq!(found.len(), 1);
    assert!(matches!(found.first(), Some(Err(Unlisted { .. }))));
  }
}
