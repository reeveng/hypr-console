use crate::{BootReport, tablet};
use console_kernel::events::KeyEdge;

pub enum Turn {
  Tap(tablet::Raw),
  Key {
    code: u16,
    edge: KeyEdge,
    report: BootReport,
  },
  Idle,
}
