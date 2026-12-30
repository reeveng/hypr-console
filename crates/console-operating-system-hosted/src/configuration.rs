//! No user record store is installed. No file handle can be created.

use console_program_contract::configuration::{Error, File};

pub enum ConfigurationFile {}

impl File for ConfigurationFile {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    match *self {}
  }

  fn replace(&mut self, _bytes: &[u8]) -> Result<(), Error> {
    match *self {}
  }
}

pub struct RecordLocation<'a> {
  pub application: &'a str,
  pub record: &'a str,
}

pub fn user_record(location: RecordLocation<'_>) -> Result<Option<ConfigurationFile>, Error> {
  let _selection = (location.application, location.record);
  Ok(None)
}

#[cfg(test)]
mod tests {
  #[test]
  fn no_store_does_not_issue_a_file() {
    assert!(matches!(
      super::user_record(super::RecordLocation {
        application: "example",
        record: "settings"
      }),
      Ok(None)
    ));
  }
}
