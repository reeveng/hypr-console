//! Admission to the local seat. The boot adapter checks the disk before any session dispatch.

#![no_std]
#![forbid(unsafe_code)]

pub mod desktop;
pub mod layout;
pub mod seat;

use console_core_computer_concepts::Equality;
use console_program_contract::configuration::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
  Fresh,
  Resume,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
  Program,
  Settings(Error),
}

pub fn validate_image(image: &[u8]) -> Result<(), Refused> {
  match image.len() {
    1..=4096 => Ok(()),
    _ => Err(Refused::Program),
  }
}

fn verify(approved: &[u8], installed: &[u8]) -> Result<(), Refused> {
  validate_image(approved)?;

  match Equality::from(approved == installed) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Refused::Program),
  }
}

#[doc = "Check the installed executable before requesting settings from its scoped provider."]
pub fn admit<T>(
  approved: &[u8],
  installed: &[u8],
  settings: impl FnOnce() -> Result<(Option<u64>, T), Error>,
) -> Result<(Admission, T), Refused> {
  verify(approved, installed)?;
  let (revision, value) = settings().map_err(Refused::Settings)?;

  match revision {
    None => Ok((Admission::Fresh, value)),
    Some(1..) => Ok((Admission::Resume, value)),
    Some(0) => Err(Refused::Settings(Error::InvalidData)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use core::cell::Cell;

  #[test]
  fn refusal_precedes_settings_access() {
    let empty: &[u8] = &[];
    let page: &[u8] = &[1; 4096];
    let oversized: &[u8] = &[1; 4097];

    for (approved, installed, permitted) in [
      (empty, empty, false),
      (empty, &[2], false),
      (&[1], &[1], true),
      (&[1], &[2], false),
      (page, page, true),
      (page, &[2], false),
      (oversized, oversized, false),
      (oversized, &[2], false),
    ] {
      for (settings, accepted) in [
        (Ok(None), Ok(Admission::Fresh)),
        (Ok(Some(0)), Err(Refused::Settings(Error::InvalidData))),
        (Ok(Some(1)), Ok(Admission::Resume)),
        (Ok(Some(u64::MAX)), Ok(Admission::Resume)),
        (
          Err(Error::Unavailable),
          Err(Refused::Settings(Error::Unavailable)),
        ),
        (
          Err(Error::InvalidData),
          Err(Refused::Settings(Error::InvalidData)),
        ),
        (
          Err(Error::DurabilityUnknown),
          Err(Refused::Settings(Error::DurabilityUnknown)),
        ),
        (Err(Error::Full), Err(Refused::Settings(Error::Full))),
      ] {
        let asked = Cell::new(false);
        let decision = admit(approved, installed, || {
          asked.set(true);
          settings.map(|revision| (revision, ()))
        })
        .map(|(choice, ())| choice);
        assert_eq!(asked.get(), permitted);
        let expected = permitted
          .then_some(accepted)
          .ok_or(Refused::Program)
          .flatten();
        assert_eq!(decision, expected);
      }
    }
  }
}
