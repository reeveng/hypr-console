use super::*;
use console_core_effect::filesystem::{DirectoryEntry, Item, SystemError, Version};
use console_program_contract::services::Grant;

struct Listing;
const ROOT: File = File {
  namespace: 1,
  identity: [0; 16],
};
const FOLDER: Opened = Opened {
  grant: Grant(3),
  version: Version {
    file: ROOT,
    revision: [2; 32],
  },
};

impl DirectoryListing for Listing {
  type Error = SystemError;
  fn next_child<'a>(
    &mut self,
    parent: Opened,
    after: Option<File>,
    _: &'a mut [u8],
  ) -> Result<Option<DirectoryEntry<'a>>, SystemError> {
    match parent == FOLDER {
      false => return Err(SystemError::PermissionDenied),
      true => {}
    }
    let entries = [
      ("beta.TXT", ItemKind::File),
      ("alpha.txt", ItemKind::File),
      ("sub", ItemKind::Directory),
      (".private", ItemKind::File),
      ("other.jpg", ItemKind::File),
    ];
    for ((name, kind), n) in entries.into_iter().zip(1_u8..) {
      let file = File {
        identity: [n; 16],
        ..ROOT
      };
      match after.is_none_or(|key| key < file) {
        true => {
          return Ok(Some(DirectoryEntry {
            item: Item { file, kind },
            name,
          }));
        }
        false => {}
      }
    }
    Ok(None)
  }
}

fn picker(mode: Mode) -> Result<Picker<'static, File>, Refused> {
  native(
    Request {
      mode,
      extensions: &["txt"],
    },
    FOLDER,
  )
  .run(&mut Listing)
  .map_err(|_| Refused::Unavailable)
}

#[test]
fn folders_survive_filters_and_multiple_selection_is_explicit() -> Result<(), Refused> {
  let mut dialog = picker(Mode::Multiple)?;
  let Ok(lines) = dialog.lines(0, 8);
  assert_eq!(
    lines,
    [
      "Open selected files",
      ">     sub/",
      "[ ] alpha.txt",
      "[ ] beta.TXT"
    ]
  );
  assert_eq!(dialog.apply(Action::Accept), Err(Refused::Empty));
  dialog.apply(Action::Select(2))?;
  dialog.apply(Action::Select(1))?;
  dialog.apply(Action::Select(1))?;
  dialog.apply(Action::Select(1))?;
  let mut dialog = dialog.with_parent(ROOT).with_parent(ROOT);
  assert_eq!(dialog.rows().count(), 4);
  assert_eq!(dialog.focused(), Some(2));
  let a = File {
    identity: [2; 16],
    ..ROOT
  };
  let b = File {
    identity: [1; 16],
    ..ROOT
  };
  assert_eq!(
    dialog.apply(Action::Accept)?,
    Choice::Open(alloc::vec![b, a])
  );
  assert_eq!(dialog.apply(Action::Accept), Err(Refused::Closed));
  let mut single = picker(Mode::Open)?;
  assert_eq!(
    single.apply(Action::Select(1))?,
    Choice::Open(alloc::vec![a])
  );
  let mut browse = picker(Mode::Open)?;
  assert_eq!(
    browse.apply(Action::Select(0))?,
    Choice::Browse(File {
      identity: [3; 16],
      ..ROOT
    })
  );
  Ok(())
}

#[test]
fn a_new_name_or_cancellation_retires_confirmation() -> Result<(), Refused> {
  let mut dialog = picker(Mode::Save)?;
  for bad in ["../bad.txt", "/.txt", "secret.exe", "id_rsa", ".hidden.txt"] {
    dialog.apply(Action::Name(bad))?;
    assert!(dialog.apply(Action::Accept).is_err());
  }
  dialog.apply(Action::Select(1))?;
  let a = File {
    identity: [2; 16],
    ..ROOT
  };
  assert_eq!(dialog.apply(Action::Accept)?, Choice::ConfirmReplacement(a));
  dialog.apply(Action::Name("new.txt"))?;
  assert_eq!(dialog.apply(Action::Confirm), Err(Refused::Unavailable));
  assert_eq!(
    dialog.apply(Action::Accept)?,
    Choice::Create {
      folder: ROOT,
      name: String::from("new.txt")
    }
  );
  let mut replacement = picker(Mode::Save)?;
  replacement.apply(Action::Select(1))?;
  replacement.apply(Action::Accept)?;
  assert_eq!(replacement.apply(Action::Confirm)?, Choice::Replace(a));
  let mut cancelled = picker(Mode::Save)?;
  cancelled.apply(Action::Select(1))?;
  cancelled.apply(Action::Accept)?;
  assert_eq!(cancelled.apply(Action::Cancel)?, Choice::Cancelled);
  assert_eq!(cancelled.apply(Action::Confirm), Err(Refused::Closed));
  let expired = Opened {
    grant: Grant(4),
    ..FOLDER
  };
  let result = native(
    Request {
      mode: Mode::Open,
      extensions: &[],
    },
    expired,
  )
  .run(&mut Listing);
  assert!(matches!(
    result,
    Err(Failure::Listing(SystemError::PermissionDenied))
  ));
  Ok(())
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
#[test]
fn linux_selects_only_visible_regular_files() -> std::io::Result<()> {
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
  use std::{fs, io};
  let folder = LocalTemporaryDirectories::run(private("picker")).map_err(io::Error::other)?;
  let result = (|| {
    let path = folder.join("example.txt");
    fs::write(&path, "hello")?;
    fs::write(folder.join(".hidden.txt"), "hidden")?;
    std::os::unix::fs::symlink(&path, folder.join("link.txt"))?;
    let dialog = LocalFiles::run(linux::browse(
      Request {
        mode: Mode::Open,
        extensions: &["txt"],
      },
      folder.clone(),
    ));
    let mut dialog = dialog.map_err(|_| io::Error::other("listing failed"))?;
    assert_eq!(dialog.rows().count(), 1);
    let view = linux::View {
      at: Point { x: 1, y: 2 },
      size: console_core_geometry::Size {
        width: 200,
        height: 84,
      },
      first: 0,
      font: console_core_shapes::Font {
        family: String::from("Sans"),
        height: 18,
      },
    };
    assert_eq!(view.hit(Point { x: 2, y: 5 }), None);
    assert_eq!(view.hit(Point { x: 2, y: 30 }), Some(0));
    let mut shapes = Vec::new();
    let Ok(()) = view.paint(&dialog, console_core_color::Oklch::WHITE, &mut shapes);
    assert_eq!(shapes.len(), 2);
    assert_eq!(
      dialog.apply(Action::Select(0)),
      Ok(Choice::Open(alloc::vec![path]))
    );
    Ok(())
  })();
  fs::remove_dir_all(&folder)?;
  result
}

#[test]
fn keyboard_open_follows_scroll_and_cannot_reopen_after_completion() -> Result<(), Refused> {
  let mut dialog = picker(Mode::Open)?;
  let scroll = dialog.move_focus(Movement::PageDown, 0, 2)?;
  assert_eq!(scroll, 1);
  let Ok(lines) = dialog.lines(scroll, 2);
  assert_eq!(lines, ["Open file", "[ ] alpha.txt", "> [ ] beta.TXT"]);
  assert_eq!(
    dialog.apply(Action::Activate)?,
    Choice::Open(alloc::vec![File {
      identity: [1; 16],
      ..ROOT
    }])
  );
  assert_eq!(
    dialog.move_focus(Movement::Up, scroll, 2),
    Err(Refused::Closed)
  );
  Ok(())
}

#[test]
fn invalid_listing_cursors_and_oversized_filters_are_refused() {
  struct Repeated;

  impl DirectoryListing for Repeated {
    type Error = SystemError;

    fn next_child<'a>(
      &mut self,
      _: Opened,
      _: Option<File>,
      _: &'a mut [u8],
    ) -> Result<Option<DirectoryEntry<'a>>, SystemError> {
      Ok(Some(DirectoryEntry {
        item: Item {
          file: ROOT,
          kind: ItemKind::File,
        },
        name: "same",
      }))
    }
  }

  let mut request = Request {
    mode: Mode::Open,
    extensions: &[],
  };
  assert!(matches!(
    native(request, FOLDER).run(&mut Repeated),
    Err(Failure::Refused(Refused::Unavailable))
  ));
  request.extensions = &["txt"; 33];
  assert!(matches!(
    native(request, FOLDER).run(&mut Repeated),
    Err(Failure::Refused(Refused::Capacity))
  ));
}
