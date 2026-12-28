#[path = "../src/generation/shortcuts.rs"]
mod shortcuts;

use console_operating_system_consoleos::input::{Shift, character};
use shortcuts::{
  App::{Audio, Calendar, Files, Packages, Settings},
  BINDINGS, CalendarAction, DisplayChange, Edit, FileAction, Mutation, PackageAction, Setting,
  Shortcut::{Global, Launcher},
  System, lookup,
};

#[test]
fn each_usage_has_at_most_one_handler_and_the_launcher_only_owns_letters() {
  let mut seen = std::collections::BTreeSet::new();

  for &(usage, target) in BINDINGS {
    assert!(seen.insert(usage), "competing shortcuts for {usage:#x}");
    assert_eq!(lookup(usage), Ok(Some(target)));

    match target {
      Global(_) => assert!((0x3f..=0x47).contains(&usage)),
      Launcher(_) => assert!((0x04..=0x1d).contains(&usage)),
      #[cfg(feature = "consoleos-test")]
      shortcuts::Shortcut::NativeTest => assert_eq!(usage, 0x1e),
    }
  }

  for usage in 0..=u16::MAX {
    let Ok(bound) = lookup(usage);
    assert_eq!(bound.is_some(), seen.contains(&usage));
  }
}

#[test]
fn only_session_shortcuts_bypass_the_workspace() {
  for (code, system) in [
    (0x3f, System::Network),
    (0x40, System::Input),
    (0x43, System::Stream),
    (0x44, System::Fault),
    (0x47, System::SwapScreen),
  ] {
    assert_eq!(lookup(code), Ok(Some(Global(system))));
  }

  for code in [0x29, 0x3a, 0x3b, 0x3e, 0x42, 0x45] {
    assert_eq!(lookup(code), Ok(None));
  }

  #[cfg(feature = "consoleos-test")]
  assert_eq!(lookup(0x1e), Ok(Some(shortcuts::Shortcut::NativeTest)));
  #[cfg(not(feature = "consoleos-test"))]
  assert_eq!(lookup(0x1e), Ok(None));
}

#[test]
fn launcher_commands_agree_with_the_keyboard_legends() {
  use FileAction::{CopyPart, Download, OpenVolume};
  use PackageAction::Change;
  use Setting::{Appearance, RestoreLayout, SaveLayout};
  let expected = [
    ('a', Audio),
    ('b', Files(Download)),
    ('d', Calendar(CalendarAction::Advance)),
    ('e', Files(FileAction::Edit(Edit::Extract))),
    ('g', Files(OpenVolume)),
    ('h', Files(CopyPart)),
    ('i', Packages(Change(Mutation::Install))),
    ('j', Files(FileAction::Edit(Edit::Delete))),
    ('k', Calendar(CalendarAction::Visit)),
    ('l', Packages(PackageAction::List)),
    ('m', Files(FileAction::Edit(Edit::Move))),
    ('n', Files(FileAction::Edit(Edit::Rename))),
    ('o', Files(FileAction::Edit(Edit::Copy))),
    ('p', Packages(PackageAction::Resume)),
    ('q', Settings(RestoreLayout)),
    ('r', Packages(Change(Mutation::Uninstall))),
    ('t', Calendar(CalendarAction::Arm)),
    ('u', Packages(Change(Mutation::Update))),
    ('v', Files(FileAction::List)),
    ('w', Settings(SaveLayout)),
    ('x', Packages(PackageAction::Close)),
    ('y', Settings(Appearance(DisplayChange::Intensity))),
    ('z', Settings(Appearance(DisplayChange::TextSize))),
  ];

  for usage in 0x04..=0x1d {
    let Ok(letter) = character(usage, Shift::Clear);
    let command = expected
      .iter()
      .find_map(|&(key, app)| (letter == Some(key)).then_some(Launcher(app)));
    assert_eq!(lookup(usage), Ok(command), "{letter:?}");
  }
}
