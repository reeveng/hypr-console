//! The file action menu and the labels used by the button guide.
//! Files supplies the selection's properties after checking its content type.

use console_core_never::Never;
use console_core_words::Words;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum FileAction {
  #[words(says = "Copy")]
  Copy,
  #[words(says = "Delete")]
  Delete,
  #[words(says = "Edit")]
  Edit,
  #[words(says = "Edit with")]
  EditWith,
  #[words(says = "Move")]
  Move,
  #[words(says = "Open")]
  Open,
  #[words(says = "Open with")]
  OpenWith,
  #[words(says = "Rename")]
  Rename,
  #[words(says = "Select")]
  Select,
  #[words(says = "Send to device")]
  SendToDevice,
  #[words(says = "Unzip")]
  Unzip,
  #[words(says = "Use as wallpaper")]
  Wallpaper,
}

impl FileAction {
  pub fn wants(self) -> Result<Wants, Never> {
    Ok(match self {
      FileAction::Wallpaper => Wants::APicture,
      FileAction::Unzip => Wants::AnArchive,
      FileAction::Edit | FileAction::EditWith => Wants::AnEditor,
      FileAction::Open | FileAction::OpenWith | FileAction::SendToDevice => Wants::AFile,
      FileAction::Copy
      | FileAction::Delete
      | FileAction::Move
      | FileAction::Rename
      | FileAction::Select => Wants::Anything,
    })
  }

  pub fn asks(self) -> Result<Asks, Never> {
    Ok(match self {
      FileAction::Delete => Asks::First,
      FileAction::Copy
      | FileAction::Edit
      | FileAction::EditWith
      | FileAction::Move
      | FileAction::Open
      | FileAction::OpenWith
      | FileAction::Rename
      | FileAction::Select
      | FileAction::SendToDevice
      | FileAction::Unzip
      | FileAction::Wallpaper => Asks::None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants {
  APicture,
  AnArchive,
  AnEditor,
  AFile,
  Anything,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
  First,
  None,
}

pub const EVERY: [FileAction; 12] = [
  FileAction::Open,
  FileAction::OpenWith,
  FileAction::Edit,
  FileAction::EditWith,
  FileAction::SendToDevice,
  FileAction::Unzip,
  FileAction::Select,
  FileAction::Rename,
  FileAction::Copy,
  FileAction::Move,
  FileAction::Wallpaper,
  FileAction::Delete,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Still {
  APicture,
  NotOne,
}

impl From<Still> for Availability {
  fn from(still: Still) -> Self {
    match still {
      Still::APicture => Self::Available,
      Still::NotOne => Self::Unavailable,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packed {
  AnArchive,
  NotOne,
}

impl From<Packed> for Availability {
  fn from(packed: Packed) -> Self {
    match packed {
      Packed::AnArchive => Self::Available,
      Packed::NotOne => Self::Unavailable,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editable {
  Yes,
  No,
}

impl From<Editable> for Availability {
  fn from(editable: Editable) -> Self {
    match editable {
      Editable::Yes => Self::Available,
      Editable::No => Self::Unavailable,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
  Folder,
  File {
    still: Still,
    packed: Packed,
    editable: Editable,
  },
}

enum Availability {
  Available,
  Unavailable,
}

impl Target {
  pub fn ways(&self) -> Result<Vec<FileAction>, Never> {
    let mut ways = Vec::new();

    for action in EVERY {
      let Ok(wants) = action.wants();
      let Ok(available) = self.availability(wants);

      match available {
        Availability::Available => ways.push(action),
        Availability::Unavailable => {}
      }
    }

    Ok(ways)
  }

  fn availability(&self, wants: Wants) -> Result<Availability, Never> {
    Ok(match self {
      Self::Folder => match wants {
        Wants::Anything => Availability::Available,
        Wants::AFile | Wants::APicture | Wants::AnArchive | Wants::AnEditor => {
          Availability::Unavailable
        }
      },
      Self::File {
        still,
        packed,
        editable,
      } => {
        return file_availability(wants, *still, *packed, *editable);
      }
    })
  }
}

fn file_availability(
  wants: Wants,
  still: Still,
  packed: Packed,
  editable: Editable,
) -> Result<Availability, Never> {
  Ok(match wants {
    Wants::Anything | Wants::AFile => Availability::Available,
    Wants::APicture => Availability::from(still),
    Wants::AnArchive => Availability::from(packed),
    Wants::AnEditor => Availability::from(editable),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn folders_only_offer_actions_for_any_item() {
    let Ok(actions) = Target::Folder.ways();

    assert_eq!(
      actions,
      [
        FileAction::Select,
        FileAction::Rename,
        FileAction::Copy,
        FileAction::Move,
        FileAction::Delete,
      ]
    );
  }

  #[test]
  fn a_picture_without_an_editor_can_still_be_wallpaper() {
    let Ok(actions) = Target::File {
      still: Still::APicture,
      packed: Packed::NotOne,
      editable: Editable::No,
    }
    .ways();

    assert_eq!(
      actions,
      [
        FileAction::Open,
        FileAction::OpenWith,
        FileAction::SendToDevice,
        FileAction::Select,
        FileAction::Rename,
        FileAction::Copy,
        FileAction::Move,
        FileAction::Wallpaper,
        FileAction::Delete,
      ]
    );
  }

  #[test]
  fn only_delete_requests_confirmation() {
    let confirmed: Vec<_> = EVERY
      .into_iter()
      .flat_map(|action| match action.asks() {
        Ok(Asks::First) => Some(action),
        Ok(Asks::None) => None,
      })
      .collect();

    assert_eq!(confirmed, [FileAction::Delete]);
  }
}
