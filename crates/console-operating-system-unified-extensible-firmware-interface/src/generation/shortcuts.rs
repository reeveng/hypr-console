//! Global shortcuts preempt the workspace. Launcher shortcuts only apply
//! after the workspace declines the key. Unbound keys reach the calculator
//! launcher, including Escape. No shortcut is active inside the calculator.

use console_core_state_machine::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
  Global(System),
  Launcher(App),
  #[cfg(feature = "test-program")]
  NativeTest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum System {
  Network,
  Input,
  Stream,
  Fault,
  SwapScreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum App {
  Files(FileAction),
  Packages(PackageAction),
  Calendar(CalendarAction),
  Settings(Setting),
  Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Setting {
  SaveLayout,
  RestoreLayout,
  Appearance(DisplayChange),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DisplayChange {
  TextSize,
  Intensity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalendarAction {
  Visit,
  Arm,
  Advance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileAction {
  OpenVolume,
  CopyPart,
  Download,
  List,
  Edit(Edit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
  Extract,
  Rename,
  Copy,
  Move,
  Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mutation {
  Install,
  Update,
  Uninstall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PackageAction {
  Change(Mutation),
  List,
  Resume,
  Close,
}

use App::{Audio, Calendar, Files, Packages, Settings};
use Shortcut::{Global, Launcher};

pub(super) const BINDINGS: &[(u16, Shortcut)] = &[
  #[cfg(feature = "test-program")]
  (0x1e, Shortcut::NativeTest),
  (0x47, Global(System::SwapScreen)),
  (0x3f, Global(System::Network)),
  (0x40, Global(System::Input)),
  (0x43, Global(System::Stream)),
  (0x44, Global(System::Fault)),
  (0x0a, Launcher(Files(FileAction::OpenVolume))),
  (0x0b, Launcher(Files(FileAction::CopyPart))),
  (0x05, Launcher(Files(FileAction::Download))),
  (0x19, Launcher(Files(FileAction::List))),
  (0x08, Launcher(Files(FileAction::Edit(Edit::Extract)))),
  (0x11, Launcher(Files(FileAction::Edit(Edit::Rename)))),
  (0x12, Launcher(Files(FileAction::Edit(Edit::Copy)))),
  (0x10, Launcher(Files(FileAction::Edit(Edit::Move)))),
  (0x0d, Launcher(Files(FileAction::Edit(Edit::Delete)))),
  (0x1a, Launcher(Settings(Setting::SaveLayout))),
  (0x14, Launcher(Settings(Setting::RestoreLayout))),
  (
    0x1d,
    Launcher(Settings(Setting::Appearance(DisplayChange::TextSize))),
  ),
  (
    0x1c,
    Launcher(Settings(Setting::Appearance(DisplayChange::Intensity))),
  ),
  (0x04, Launcher(Audio)),
  (
    0x0c,
    Launcher(Packages(PackageAction::Change(Mutation::Install))),
  ),
  (
    0x18,
    Launcher(Packages(PackageAction::Change(Mutation::Update))),
  ),
  (
    0x15,
    Launcher(Packages(PackageAction::Change(Mutation::Uninstall))),
  ),
  (0x0f, Launcher(Packages(PackageAction::List))),
  (0x13, Launcher(Packages(PackageAction::Resume))),
  (0x1b, Launcher(Packages(PackageAction::Close))),
  (0x0e, Launcher(Calendar(CalendarAction::Visit))),
  (0x17, Launcher(Calendar(CalendarAction::Arm))),
  (0x07, Launcher(Calendar(CalendarAction::Advance))),
];

pub(super) fn lookup(code: u16) -> Result<Option<Shortcut>, Never> {
  use console_core_state_machine::portable::run_shared;
  use console_operating_system_consoleos::keyboard;

  run_shared(keyboard::lookup(code), BINDINGS)
}
