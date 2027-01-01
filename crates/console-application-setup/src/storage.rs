use super::*;
use std::fs::{Metadata, Permissions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Entry {
  Absent,
  Data(Vec<u8>),
  Link(PathBuf),
}

impl From<String> for Entry {
  fn from(text: String) -> Self {
    Self::Data(text.into_bytes())
  }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(super) enum Presence {
  Present,
  Absent,
}

impl From<bool> for Presence {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

pub(super) fn file(path: &Path) -> Result<Presence, Never> {
  Ok(Presence::from(
    LocalFiles::run(filesystem::metadata(path)).is_ok_and(|meta| meta.is_file()),
  ))
}

pub(super) fn under(root: &Path, relative: impl AsRef<Path>) -> Result<PathBuf> {
  let name = RelativePath::new(relative.as_ref())?;
  Ok(root.join(name))
}

pub(super) fn text(path: impl AsRef<Path>) -> Result<String> {
  let source = path.as_ref();
  LocalFiles::run(filesystem::read_text(source)).map_err(|error| {
    Box::<dyn std::error::Error>::from(format!("{} — {error}", source.display()))
  })
}

fn missing<T>(error: io::Error, fallback: T) -> Result<T> {
  match Equality::from(error.kind() == io::ErrorKind::NotFound) {
    Equality::Equal => Ok(fallback),
    Equality::Unequal => Err(Box::<dyn std::error::Error>::from(error)),
  }
}

pub(super) fn existing(path: &Path) -> Result<Option<Metadata>> {
  match LocalFiles::run(filesystem::link_metadata(path)) {
    Ok(meta) => Ok(Some(meta)),
    Err(error) => missing(error, None),
  }
}

pub(super) fn optional(path: impl AsRef<Path>) -> Result<String> {
  let source = path.as_ref();

  match LocalFiles::run(filesystem::read_text(source)) {
    Ok(data) => Ok(data),
    Err(error) => {
      let entry = existing(source)?;
      entry
        .is_none()
        .require(format!("Cannot read {} — {error}", source.display()))?;
      missing(error, String::new())
    }
  }
}

pub(super) fn paths(at: &Path) -> Result<Vec<PathBuf>> {
  let listing = match LocalFiles::run(filesystem::read_directory(at)) {
    Ok(entries) => entries,
    Err(error) => return missing(error, Vec::new()),
  };
  let mut names = Vec::new();

  for entry in listing {
    let child = entry?;
    names.push(child.path());
  }

  names.sort();
  Ok(names)
}

pub(super) fn current(path: &Path) -> Result<Entry> {
  let observed = existing(path)?;

  match observed {
    Some(meta) => read_entry(path, meta),
    None => Ok(Entry::Absent),
  }
}

fn read_entry(path: &Path, meta: Metadata) -> Result<Entry> {
  match (meta.is_symlink(), meta.is_file()) {
    (true, _) => LocalFiles::run(filesystem::read_link(path))
      .map(Entry::Link)
      .map_err(From::from),
    (false, true) => LocalFiles::run(filesystem::read(path))
      .map(Entry::Data)
      .map_err(From::from),
    (false, false) => Err(Box::<dyn std::error::Error>::from(format!(
      "Review unexpected file type at {}",
      path.display()
    ))),
  }
}

pub(super) fn parent(path: &Path) -> Result<&Path> {
  path
    .parent()
    .ok_or_else(|| Box::<dyn std::error::Error>::from("Missing parent directory"))
}

pub(super) fn trusted(path: &Path) -> Result<()> {
  for part in path.ancestors() {
    let meta = LocalFiles::run(filesystem::link_metadata(part))?;
    (matches!(
      (meta.uid(), meta.mode() & 0o022, meta.is_symlink()),
      (0, 0, false)
    ))
    .require(format!(
      "Expected a root-controlled path at {}",
      part.display()
    ))?;
  }

  Ok(())
}

pub(super) fn private(at: &Path, name: &str) -> Result<PathBuf> {
  LocalTemporaryDirectories::run(private_under(at, name)).map_err(From::from)
}

pub(super) fn archive(at: &Path, label: &str) -> Result<PathBuf> {
  let directory = parent(at)?;
  let folder = private(directory, label)?;
  LocalFiles::run(filesystem::rename(at, &folder))?;
  Ok(folder)
}

pub(super) fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
  LocalFiles::run(
    console_operating_system_atomic_writes::whole_with_folders_and_permissions(
      path,
      bytes,
      Permissions::from_mode(mode),
    ),
  )?;
  Ok(())
}

fn stage(path: &Path, item: &Entry, mode: u32) -> Result<()> {
  match item {
    Entry::Data(content) => write(path, content, mode),
    Entry::Link(target) => {
      LocalFiles::run(filesystem::symbolic_link(target, path)).map_err(From::from)
    }
    Entry::Absent => Err(Box::<dyn std::error::Error>::from("Missing staged item")),
  }
}

fn replace(path: &Path, item: &Entry, mode: u32) -> Result<()> {
  let directory = parent(path)?;
  LocalFiles::run(filesystem::create_folders(directory))?;
  let staging = private(directory, "setup")?;
  let Ok(work) = filesystem::TemporaryPath::directory(staging, |at, error| {
    eprintln!("Could not clear {} — {error}", at.display())
  });
  let temporary = work.join("item");
  stage(&temporary, item, mode)?;
  LocalFiles::run(filesystem::rename(temporary, path))?;
  Ok(())
}

pub(super) fn put(path: &Path, item: &Entry, mode: u32) -> Result<()> {
  match item {
    Entry::Absent => {
      LocalFiles::run(filesystem::remove_file_if_present(path)).map_err(From::from)
    }
    Entry::Data(_) | Entry::Link(_) => replace(path, item, mode),
  }
}

fn check_directory(part: &Path) -> Result<()> {
  let entry = existing(part)?;
  entry
    .is_none_or(|meta| meta.is_dir())
    .require(format!("Review {}", part.display()))
}

pub(super) fn user_path(home: &Path, rel: &str) -> Result<PathBuf> {
  let path = under(home, rel)?;
  let directory = parent(&path)?;

  for part in directory.ancestors() {
    check_directory(part)?;
  }

  Ok(path)
}

pub(super) fn contents(user: &Account, section: &str) -> Result<Vec<String>> {
  let manifest = text(user.release.join("desktop.conf"))?;
  let Ok(lines) = console_core_initialization_files::lines(
    &manifest,
    console_core_initialization_files::Under(section),
  );
  let mut result = Vec::new();

  for line in lines {
    let Ok(value) = console_core_initialization_files::without_a_comment(line);

    match value.split_whitespace().next() {
      Some(name) => result.push(name.to_owned()),
      None => {}
    }
  }

  Ok(result)
}
