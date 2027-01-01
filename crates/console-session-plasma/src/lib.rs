//! PlasmaLogin's choice of the next desktop session.

use std::io;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_initialization_files::{Key, Under, field};
use console_core_never::Never;
use console_session_contract::{DESKTOP_ENTRY, LoginBackend};

const CHOSEN: &str = "/etc/plasmalogin.conf.d/zz-steamos-autologin.conf";

const AUTOLOGIN: Under<'static> = Under("Autologin");

const SESSION: Key<'static> = Key("Session");

fn parse_session(said: Option<&str>) -> Result<String, Never> {
  let Ok(named) = parse_named(said);

  Ok(match named.map(str::trim) {
    Some("") | None => DESKTOP_ENTRY.to_string(),
    Some(named_2) => match SuffixMatch::from(named_2.ends_with(".desktop")) {
      SuffixMatch::Found => named_2.to_string(),
      SuffixMatch::Absent => format!("{named}.desktop", named = named_2),
    },
  })
}

fn parse_named(said: Option<&str>) -> Result<Option<&str>, Never> {
  Ok(match said {
    Some(said_2) => {
      let Ok(named) = field(said_2, AUTOLOGIN, SESSION);

      named
    }
    None => None,
  })
}

pub struct PlasmaLogin;

impl LoginBackend for PlasmaLogin {
  fn next_entry(&mut self) -> Result<String, Never> {
    match LocalFiles::run(filesystem::read_text(CHOSEN)) {
      Ok(text) => parse_session(Some(&text)),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => parse_session(None),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          console_core_logging::warn!(
            "cannot read {CHOSEN}, so the Console desktop starts: {fault}"
          );
          parse_session(None)
        }
      },
    }
  }
}

enum SuffixMatch {
  Found,
  Absent,
}

impl ::core::convert::From<bool> for SuffixMatch {
  fn from(suffix_matches: bool) -> Self {
    match suffix_matches {
      true => Self::Found,
      false => Self::Absent,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_machine_that_never_chose_starts_this_desktop() {
    let Ok(none) = parse_session(None);
    let Ok(empty) = parse_session(Some("[Autologin]\nSession=\n"));

    assert_eq!(none, DESKTOP_ENTRY);
    assert_eq!(empty, DESKTOP_ENTRY);
  }

  #[test]
  fn game_mode_is_the_session_the_switch_wrote() {
    let Ok(named) = parse_session(Some("[Autologin]\nSession=gamescope-session-steam\n"));

    assert_eq!(named, "gamescope-session-steam.desktop");
  }
}
