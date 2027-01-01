//! Font discovery order for the target desktop. The caller supplies the
//! environment and retains control over file access and discovery budgets.

use console_core_never::Never;
use std::ffi::OsString;
use std::path::PathBuf;
use std::vec::Vec;

pub fn search(variable: impl Fn(&str) -> Option<OsString>) -> Result<Vec<PathBuf>, Never> {
  cfg_select! {
    windows => {
      let mut roots = Vec::new();
      roots.extend(variable("WINDIR").map(|root| PathBuf::from(root).join("Fonts")));
      roots.extend(variable("LOCALAPPDATA").map(|root| PathBuf::from(root).join("Microsoft/Windows/Fonts")));
      Ok(roots)
    }
    target_os = "macos" => {
      let mut roots = std::vec![
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
      ];
      let home = variable(console_device_locations::HOME).map(PathBuf::from);
      roots.extend(home.map(|root| root.join("Library/Fonts")));
      Ok(roots)
    }
    unix => {
      let mut roots = std::vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
      ];
      let home = variable(console_device_locations::HOME).map(PathBuf::from);
      roots.extend(home.as_ref().map(|root| root.join(".fonts")));

      let base = console_device_locations::Base::Share;
      let Ok(name) = base.called();
      let configured = variable(name).map(PathBuf::from);
      let Ok(data) = base.resolve_path(home.as_deref(), configured.as_deref());
      roots.extend(data.map(|root| root.join("fonts")));

      Ok(roots)
    }
    _ => {
      let _ = variable;
      Ok(Vec::new())
    }
  }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
  use super::*;

  #[test]
  fn user_directories_follow_the_shared_roots() {
    let Ok(shared) = search(|_| None);
    let Ok(defaults) =
      search(|key| (key == console_device_locations::HOME).then(|| OsString::from("/home/me")));
    let Ok(custom) = search(|key| match key {
      console_device_locations::HOME => Some(OsString::from("/home/me")),
      "XDG_DATA_HOME" => Some(OsString::from("/data")),
      _ => None,
    });
    assert!(defaults.starts_with(&shared));
    assert!(custom.starts_with(&shared));
    assert!(defaults.ends_with(&[
      PathBuf::from("/home/me/.fonts"),
      PathBuf::from("/home/me/.local/share/fonts"),
    ]));
    assert!(custom.ends_with(&[
      PathBuf::from("/home/me/.fonts"),
      PathBuf::from("/data/fonts")
    ]));
  }

  #[test]
  fn an_absolute_data_directory_is_independent_of_home() {
    let Ok(shared) = search(|_| None);
    let Ok(relative) = search(|key| (key == "XDG_DATA_HOME").then(|| OsString::from("here")));
    let Ok(absolute) = search(|key| (key == "XDG_DATA_HOME").then(|| OsString::from("/data")));
    assert_eq!(relative, shared);
    assert!(absolute.ends_with(&[PathBuf::from("/data/fonts")]));
  }
}
