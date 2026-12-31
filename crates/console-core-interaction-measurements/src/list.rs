//! The same state transitions, label revisions and indicator locations on every backend.
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_number_conversion::index;
use core::fmt;

pub const ROWS: u32 = 8;
pub const ROW_HEIGHT: u32 = 60;
pub const WIDTH: u32 = 800;
pub const INDICATOR_X: u32 = 680;
pub const INDICATOR_Y_OFFSET: u32 = 14;
pub const INDICATOR_WIDTH: u32 = 80;
pub const INDICATOR_HEIGHT: u32 = 32;
pub const SAMPLES: u32 = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowActive {
  #[default]
  Off,
  On,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Row {
  active: RowActive,
  revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
  number: u32,
  pub active: RowActive,
  revision: u64,
}

impl fmt::Display for Item {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let status = match self.active {
      RowActive::On => "Active",
      RowActive::Off => "Idle",
    };
    write!(out, "Item {} — {status} (#{})", self.number, self.revision)
  }
}

#[derive(Debug)]
pub struct MissingRow(u32);

impl fmt::Display for MissingRow {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(out, "row {} is outside the list", self.0)
  }
}

impl core::error::Error for MissingRow {}

#[derive(Default)]
pub struct ListState {
  selected: u32,
  rows: [Row; 8],
}

impl ListState {
  pub fn selected(&self) -> Result<u32, Never> {
    Ok(self.selected)
  }

  pub fn row(&self, row: u32) -> Result<Item, MissingRow> {
    let Ok(slot) = index(row);
    let state = self.rows.get(slot).ok_or(MissingRow(row))?;
    Ok(Item {
      number: row.within_limits_add(1),
      active: state.active,
      revision: state.revision,
    })
  }

  pub fn advance(&mut self) -> Result<[u32; 2], MissingRow> {
    let previous = self.selected;
    let next = previous.wrapping_add(1).wrapping_rem(ROWS);
    let Ok(slot) = index(next);
    let row = self.rows.get_mut(slot).ok_or(MissingRow(next))?;
    row.revision = row.revision.within_limits_add(1);
    row.active = match row.active {
      RowActive::Off => RowActive::On,
      RowActive::On => RowActive::Off,
    };
    self.selected = next;
    Ok([previous, next])
  }
}
