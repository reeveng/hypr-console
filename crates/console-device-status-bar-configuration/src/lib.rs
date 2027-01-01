//! Status bar preferences, widget order, settings indicators and installed applets.

pub mod applets;
pub mod arrangement;
pub mod preferences;
pub mod settings;

use console_core_effect_hosted::filesystem::{
  LinkResolution, PlatformError, SystemError, open_nonblocking_read, read_text,
};
use console_core_effect_hosted::portable::Effect;
use console_operating_system::files::LocalFileDescriptors;
use std::io;
use std::path::Path;

fn read_optional(at: &Path, limit: u32) -> io::Result<Option<String>> {
  let file = match LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::Follow)) {
    Ok(file) => file,
    Err(PlatformError::SystemError {
      kind: SystemError::NotFound,
      ..
    }) => return Ok(None),
    Err(error) => return Err(io::Error::from(error)),
  };

  read_regular(file, limit)
}

fn read_regular(mut file: std::fs::File, limit: u32) -> io::Result<Option<String>> {
  read_run_shared(&file)?;

  let contents = read_text(limit).run(&mut file)?;
  Ok(Some(contents))
}

fn read_run_shared(file: &std::fs::File) -> io::Result<()> {
  let metadata = console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::file_metadata(),
    file,
  )?;

  match RegularFile::from(metadata.is_file()) {
    RegularFile::Regular => {}
    RegularFile::Other => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "expected a regular file",
      ));
    }
  }

  Ok(())
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
