//! The compositor publishes its control endpoint beside the switch socket.
//! A missing record can be distinguished from an unreadable or malformed one.

use crate::Effect;
use console_operating_system_atomic_writes::{Reader, Writer, read_bounded_text, whole};
use console_core_never::Never;
use std::io;
use std::path::{Path, PathBuf};

pub const CONTROL_RECORD: &str = "control";
const CONTROL_BYTES: u32 = 512;

#[doc = "The native login publishes its control address beside this launch's switch socket."]
#[doc = "Only a missing record can establish that publication has yet to happen."]
pub struct ControlRecord(PathBuf);

impl ControlRecord {
  pub fn beside(socket: &Path) -> Result<Self, Never> {
    Ok(Self(socket.with_extension(CONTROL_RECORD)))
  }

  #[must_use]
  pub fn publish<Files: Writer>(&self, control: &Path) -> impl Effect<(), io::Error, Files> {
    move |files: &mut Files| {
      let text = control
        .to_str()
        .ok_or_else(|| io::Error::other("the compositor control path must be UTF-8"))?;
      let length = u32::try_from(text.len())
        .map_err(|_too_long| io::Error::from(io::ErrorKind::FileTooLarge))?;
      let () = validate(control)?;

      match length.cmp(&CONTROL_BYTES) {
        std::cmp::Ordering::Less | std::cmp::Ordering::Equal => whole(&self.0, text.as_bytes())
          .run(files)
          .map_err(io::Error::other),
        std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
      }
    }
  }

  #[must_use]
  pub fn read<Files: Reader>(&self) -> impl Effect<Option<PathBuf>, io::Error, Files> {
    move |files: &mut Files| match read_bounded_text(&self.0, CONTROL_BYTES).run(files) {
      Ok(text) => {
        let control = PathBuf::from(text);
        let () = validate(&control)?;
        Ok(Some(control))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
      },
    }
  }
}

fn validate(control: &Path) -> io::Result<()> {
  control
    .is_absolute()
    .then_some(())
    .ok_or_else(|| io::Error::other("the Console compositor control path is relative"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn both_processes_use_the_same_launch_record() -> Result<(), Box<dyn std::error::Error>> {
    let directory = LocalTemporaryDirectories::run(private("switch-record"))?;
    let result = exercise(&directory);
    let removed = LocalFiles::run(filesystem::remove_folder_tree(directory));
    result?;
    removed?;
    Ok(())
  }

  fn exercise(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let socket = directory.join("s");
    let Ok(record) = ControlRecord::beside(&socket);
    let mut files = LocalFiles;
    let endpoint = directory.join("desktop.control");
    let control = endpoint.as_path();
    let publish = record.publish(control);
    let missing = record.read().run(&mut files)?;
    assert_eq!(missing, None);

    publish.run(&mut files)?;
    let Ok(reader) = ControlRecord::beside(&socket);
    let observed = reader.read().run(&mut files)?;
    assert_eq!(observed.as_deref(), Some(control));

    limits(&reader, &mut files)?;

    malformed(directory, &reader, &mut files)
  }

  fn malformed(
    directory: &Path,
    reader: &ControlRecord,
    files: &mut LocalFiles,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let at = directory.join("s.control");
    whole(&at, b"relative").run(files)?;
    assert!(
      reader
        .read()
        .run(files)
        .is_err_and(|fault| fault.kind() == io::ErrorKind::Other)
    );
    Ok(())
  }

  fn limits(record: &ControlRecord, files: &mut LocalFiles) -> io::Result<()> {
    let path = format!("/{}", "x".repeat(511));
    let longest = Path::new(&path);
    record.publish(longest).run(files)?;
    let oversized = format!("{path}x");
    let refused = record.publish(Path::new(&oversized)).run(files);
    assert!(refused.is_err_and(|fault| fault.kind() == io::ErrorKind::FileTooLarge));
    assert!(
      record
        .publish(Path::new("relative"))
        .run(files)
        .is_err_and(|fault| fault.kind() == io::ErrorKind::Other)
    );
    let preserved = record.read().run(files)?;
    assert_eq!(preserved.as_deref(), Some(longest));
    Ok(())
  }
}
