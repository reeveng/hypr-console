use console_operating_system_consoleos::{events::KeyEdge, input::BootReport};

pub(crate) enum Turn {
  #[cfg(feature = "consoleos")]
  Tap(console_operating_system_consoleos::input::tablet::Raw),
  Key {
    code: u16,
    edge: KeyEdge,
    report: BootReport,
  },
  Idle,
}
