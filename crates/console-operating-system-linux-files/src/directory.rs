//! Operations on a pinned directory. Every mutation takes a single checked
//! leaf. Walking a tree never follows links or crosses a mount boundary.
use crate::selection::{self, Name, Purpose};
use crate::transactions::{ReadMode, open_read_only_beneath};
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};
use std::fs::File;
use std::io;
use std::path::Path;

pub struct Directory(File);

#[derive(Clone, Copy)]
pub enum Placement {
  Vacant,
  Replace,
  Exchange,
}

fn leaf(name: &Path) -> io::Result<Name<'_>> {
  Name::checked(name.as_os_str())
}

impl Directory {
  pub fn open(path: &Path) -> io::Result<Self> {
    selection::direct(path, Purpose::List).map(Self)
  }

  #[must_use]
  pub fn handle(&self) -> &File {
    &self.0
  }

  pub fn read(&self, path: &Path) -> io::Result<File> {
    open_read_only_beneath(&self.0, path, ReadMode::Nonblocking)
  }

  pub fn directory(&self, path: &Path) -> io::Result<Self> {
    let file = self.read(path)?;
    let entry = fs::fstat(&file)?;

    match fs::FileType::from_raw_mode(entry.st_mode) {
      fs::FileType::Directory => Ok(Self(file)),
      _ => Err(io::Error::from(io::ErrorKind::NotADirectory)),
    }
  }

  pub fn create(&self, name: &Path) -> io::Result<File> {
    let checked = leaf(name)?;
    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::CLOEXEC;
    let fd = fs::openat(&self.0, checked.as_ref(), flags, Mode::RUSR | Mode::WUSR)?;
    Ok(File::from(fd))
  }

  pub fn mkdir(&self, name: &Path) -> io::Result<Self> {
    let checked = leaf(name)?;
    fs::mkdirat(&self.0, checked.as_ref(), Mode::RWXU)?;
    self.0.sync_all()?;
    self.directory(name)
  }

  pub fn ensure(&self, path: &Path) -> io::Result<Self> {
    let directory = selection::reopen_directory(&self.0)?;
    let mut current = Self(directory);
    for part in path.iter() {
      let name = Path::new(part);
      let _checked = leaf(name)?;
      current = match current.directory(name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => current.mkdir(name)?,
        Ok(found) => found,
        Err(error) => return Err(error),
      };
    }
    Ok(current)
  }

  pub fn remove(&self, name: &Path) -> io::Result<()> {
    let checked = leaf(name)?;
    fs::unlinkat(&self.0, checked.as_ref(), AtFlags::empty())?;
    self.0.sync_all()
  }

  pub fn place(
    &self,
    from: &Path,
    to: &Self,
    target: &Path,
    placement: Placement,
  ) -> io::Result<()> {
    let source = leaf(from)?;
    let destination = leaf(target)?;
    let flags = match placement {
      Placement::Vacant => RenameFlags::NOREPLACE,
      Placement::Replace => RenameFlags::empty(),
      Placement::Exchange => RenameFlags::EXCHANGE,
    };
    fs::renameat_with(&self.0, source.as_ref(), &to.0, destination.as_ref(), flags)?;
    to.0.sync_all()?;
    self.0.sync_all()
  }
}
