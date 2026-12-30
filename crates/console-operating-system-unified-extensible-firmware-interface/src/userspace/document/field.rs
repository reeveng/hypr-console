//! The page has room for fifteen ASCII characters and a visible cursor.
//! Focus belongs to the document machine. The byte buffer only reflects it.

use console_core_state_machine::Never;
use console_operating_system_consoleos::input::BootReport;
use console_operating_system_consoleos::keyboard::character;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Edit {
  Focus,
  Blur,
  Backspace,
  Insert(u8),
}

const CURSOR: u8 = b'_';

impl Edit {
  pub(super) fn key(code: u16, report: BootReport) -> Result<Option<Self>, Never> {
    let Ok(shift) = report.shifted();
    let Ok(key) = character(code, shift);

    Ok(match code {
      0x2a => Some(Self::Backspace),
      _ => match key.map(u8::try_from) {
        Some(Ok(byte)) => Some(Self::Insert(byte)),
        Some(Err(_unsupported)) => None,
        None => None,
      },
    })
  }

  pub(super) fn apply(self, field: &mut [u8; 16]) -> Result<(), Never> {
    let (before, tail) = match field.iter().position(|byte| *byte == CURSOR) {
      Some(at) => field.split_at_mut(at),
      None => return self.unfocused(field),
    };

    self.focused(before, tail)
  }

  fn focused(self, before: &mut [u8], tail: &mut [u8]) -> Result<(), Never> {
    match (self, before, tail) {
      (Self::Blur, _, [current, ..]) => *current = 0,
      (Self::Backspace, [.., previous], [current, ..]) => {
        *previous = CURSOR;
        *current = 0;
      }
      (Self::Insert(byte), _, [current, next, ..]) => {
        *current = byte;
        *next = CURSOR;
      }
      _ => {}
    }

    Ok(())
  }

  fn unfocused(self, field: &mut [u8; 16]) -> Result<(), Never> {
    match (self, field.iter_mut().find(|byte| **byte == 0)) {
      (Self::Focus, Some(empty)) => *empty = CURSOR,
      _ => {}
    }

    Ok(())
  }
}
