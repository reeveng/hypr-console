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

pub(super) fn file(path: &Path) -> bool {
  LocalFiles::run(fs::metadata(path)).is_ok_and(|meta| meta.is_file())
}

pub(super) fn text(path: impl AsRef<Path>) -> Result<String> {
  let path = path.as_ref();
  LocalFiles::run(fs::read_text(path))
    .map_err(|error| format!("{} — {error}", path.display()).into())
}

pub(super) fn existing(path: &Path) -> Result<Option<Metadata>> {
  match LocalFiles::run(fs::link_metadata(path)) {
    Ok(meta) => Ok(Some(meta)),
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error.into()),
  }
}

pub(super) fn optional(path: impl AsRef<Path>) -> Result<String> {
  let path = path.as_ref();
  match existing(path)? {
    Some(_) => text(path),
    None => Ok(String::new()),
  }
}

pub(super) fn paths(at: &Path) -> Result<Vec<PathBuf>> {
  let listing = match LocalFiles::run(fs::read_directory(at)) {
    Ok(entries) => entries,
    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(error.into()),
  };
  let mut names = Vec::new();
  for entry in listing {
    names.push(entry?.path());
  }
  names.sort();
  Ok(names)
}

pub(super) fn current(path: &Path) -> Result<Entry> {
  match existing(path)? {
    None => Ok(Entry::Absent),
    Some(meta) if meta.is_symlink() => Ok(Entry::Link(LocalFiles::run(fs::read_link(path))?)),
    Some(meta) if meta.is_file() => Ok(Entry::Data(LocalFiles::run(fs::read(path))?)),
    Some(_) => Err(format!("Review unexpected file type at {}", path.display()).into()),
  }
}

pub(super) fn parent(path: &Path) -> Result<&Path> {
  path
    .parent()
    .ok_or_else(|| "Missing parent directory".into())
}

pub(super) fn trusted(path: &Path) -> Result<()> {
  for part in path.ancestors() {
    let meta = LocalFiles::run(fs::link_metadata(part))?;
    require(
      meta.uid() == 0 && meta.mode() & 0o022 == 0 && !meta.is_symlink(),
      format!("Expected a root-controlled path at {}", part.display()),
    )?;
  }
  Ok(())
}

pub(super) fn private(at: &Path, name: &str) -> Result<PathBuf> {
  Ok(LocalTemporaryDirectories::run(private_under(at, name))?)
}

pub(super) fn archive(at: &Path, label: &str) -> Result<PathBuf> {
  let folder = private(parent(at)?, label)?;
  LocalFiles::run(fs::rename(at, &folder))?;
  Ok(folder)
}

pub(super) fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
  LocalFiles::run(
    console_core_atomic_writes::whole_with_folders_and_permissions(
      path,
      bytes,
      Permissions::from_mode(mode),
    ),
  )?;
  Ok(())
}

pub(super) fn put(path: &Path, item: &Entry, mode: u32) -> Result<()> {
  match item {
    Entry::Absent => LocalFiles::run(fs::remove_file_if_present(path))?,
    Entry::Data(_) | Entry::Link(_) => {
      let directory = parent(path)?;
      LocalFiles::run(fs::create_folders(directory))?;
      let stage = private(directory, "setup")?;
      let Ok(work) = fs::TemporaryPath::directory(stage, |path, error| {
        eprintln!("Could not clear {} — {error}", path.display())
      });
      let temporary = work.join("item");
      match item {
        Entry::Data(content) => write(&temporary, content, mode)?,
        Entry::Link(target) => LocalFiles::run(fs::symbolic_link(target, &temporary))?,
        Entry::Absent => return Err("Missing staged item".into()),
      }
      LocalFiles::run(fs::rename(temporary, path))?;
    }
  }
  Ok(())
}

pub(super) fn user_path(home: &Path, rel: &str) -> Result<PathBuf> {
  require(
    !rel.is_empty()
      && Path::new(rel)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_))),
    "Invalid desktop path",
  )?;
  let path = home.join(rel);
  for part in parent(&path)?.ancestors() {
    match existing(part)? {
      Some(meta) => require(meta.is_dir(), format!("Review {}", part.display()))?,
      None => {}
    }
  }
  Ok(path)
}

pub(super) fn contents(user: &Account, section: &str) -> Result<Vec<String>> {
  let manifest = text(user.release.join("desktop.conf"))?;
  let Ok(lines) = ini::lines(&manifest, ini::Under(section));
  let mut result = Vec::new();
  for line in lines {
    let Ok(value) = ini::without_a_comment(line);
    match value.split_whitespace().next() {
      Some(name) => result.push(name.to_owned()),
      None => {}
    }
  }
  Ok(result)
}
