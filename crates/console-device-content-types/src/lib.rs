//! Read installed MIME patterns with a supplied file reader.
#![forbid(unsafe_code)]
pub use console_core_content_types::{MimeType, Table};
use console_core_never::Never;
use console_operating_system_atomic_writes::{Effect, Reader, read_text};
use std::path::{Path, PathBuf};

pub const GLOBS: &str = "/usr/share/mime/globs2";

#[derive(Debug)]
pub enum TableError {
  Read(PathBuf, std::io::Error),
}

impl core::fmt::Display for TableError {
  fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      TableError::Read(at, why) => write!(to, "{}: {why}", at.display()),
    }
  }
}

impl core::error::Error for TableError {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      TableError::Read(_, fault) => Some(fault),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: Reader>(at: &Path) -> impl Effect<Table, TableError, Dependency> {
  move |files: &mut Dependency| {
    let read = read_text(at)
      .run(files)
      .map_err(|fault| (fault.kind(), fault));
    let said = match read {
      Ok(said) => said,
      Err((std::io::ErrorKind::NotFound, _missing)) => return Ok(Table::default()),
      Err((_kind, fault)) => return Err(TableError::Read(at.to_path_buf(), fault)),
    };
    let Ok(table) = Table::parse(&said);

    Ok(table)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn here<Dependency: Reader>() -> impl Effect<Table, TableError, Dependency> {
  read(Path::new(GLOBS))
}

pub fn mime_at<'table>(
  table: &'table Table,
  path: &Path,
) -> Result<Option<&'table MimeType>, Never> {
  match path.file_name().and_then(|name| name.to_str()) {
    Some(name) => table.mime(name),
    None => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;
  #[test]
  fn an_absent_table_is_empty_and_a_read_failure_keeps_its_kind() -> Result<(), TableError> {
    use std::io::{self, ErrorKind};

    struct ReadError(ErrorKind);

    impl Reader for ReadError {
      fn bytes_up_to(&mut self, _: &Path, _: u64) -> io::Result<Vec<u8>> {
        Err(io::Error::from(self.0))
      }
    }

    let at = Path::new("globs2");
    let empty = read(at).run(&mut ReadError(ErrorKind::NotFound))?;

    assert_eq!(empty, Table::default());
    assert_eq!(mime_at(&empty, Path::new("/home/someone/notes")), Ok(None));
    let denied = read(at).run(&mut ReadError(ErrorKind::PermissionDenied));
    assert_eq!(
      denied.map_err(|TableError::Read(path, fault)| (path, fault.kind())),
      Err((at.to_path_buf(), ErrorKind::PermissionDenied))
    );

    Ok(())
  }

  #[test]
  fn the_table_the_machine_carries_is_the_one_a_folder_is_read_with() -> Result<(), Box<dyn Error>>
  {
    let here = console_operating_system_atomic_writes::LocalFiles::run(here())?;

    assert_eq!(here.of("beach.jpg"), Ok(Some("image/jpeg")));
    assert_eq!(here.of("song.flac"), Ok(Some("audio/flac")));
    let Ok(film) = here.of("film.mkv");
    let subtype = film.and_then(|said| said.strip_prefix("video/"));
    let matched = subtype.and_then(|name| name.strip_suffix("matroska"));
    assert_eq!(
      matched.map(|_| ()),
      Some(()),
      "unexpected film type {film:?}"
    );

    Ok(())
  }
}
