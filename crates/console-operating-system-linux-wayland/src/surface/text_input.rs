//! Wayland text input keeps the published editor, focus, and commit serial
//! together. Password prompts publish content hints and cursor geometry.

use crate::protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
  ContentHint, ContentPurpose, ZwpTextInputV3,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_state_machine::SingleEffectMachine;

use super::Part;

mod editor;

use crate::heard::TextInput;
use editor::{Change, Editor, Request, Work};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composition {
  pub text: String,
  pub cursor_begin: i32,
  pub cursor_end: i32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TextInputChange {
  pub preedit: Option<Composition>,
  pub commit: Option<String>,
  pub delete_before: u32,
  pub delete_after: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputState {
  pub content: InputContent,
  pub cursor: Option<Part>,
  pub identity: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputContent {
  Plain(Option<Surrounding>),
  Password,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surrounding {
  pub text: String,
  pub cursor: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum TextFocus {
  Entered,
  Left,
}

pub(crate) struct Input {
  protocol: ZwpTextInputV3,
  editor: Editor,
}

impl Input {
  pub(crate) fn new(protocol: ZwpTextInputV3) -> Result<Self, Never> {
    Ok(Self {
      protocol,
      editor: Editor::default(),
    })
  }

  pub(crate) fn focus(&mut self, focused: TextFocus) -> Result<(), Never> {
    self.dispatch(Request::Focus(focused))
  }

  pub(crate) fn set(&mut self, desired: Option<TextInputState>) -> Result<(), Never> {
    self.dispatch(Request::Set(desired))
  }

  pub(crate) fn edited(&mut self, edit: TextInput) -> Result<(), Never> {
    let change = match edit {
      TextInput::PreeditString {
        text,
        cursor_begin,
        cursor_end,
      } => Change::Preedit(
        text
          .reject(|value| value.is_empty())
          .map(|value| Composition {
            text: value,
            cursor_begin,
            cursor_end,
          }),
      ),
      TextInput::CommitString { text } => Change::Commit(text),
      TextInput::DeleteSurroundingText {
        before_length,
        after_length,
      } => Change::Delete {
        before: before_length,
        after: after_length,
      },
      TextInput::Done { serial } => Change::Done(serial),
      TextInput::Enter { .. } | TextInput::Leave | TextInput::Other => return Ok(()),
    };
    self.dispatch(Request::Change(change))
  }

  pub(crate) fn take(&mut self) -> Result<Vec<TextInputChange>, Never> {
    self.editor.take()
  }

  fn dispatch(&mut self, request: Request) -> Result<(), Never> {
    let Ok(work) = Editor::apply_to(&mut self.editor, request);

    match work {
      None => return Ok(()),
      Some(Work::Disable) => self.protocol.disable(),
      Some(Work::Enable(editor)) => {
        self.protocol.enable();
        let Ok(()) = content_type(&self.protocol, &editor.content);
        let Ok(()) = update_editor(&self.protocol, &editor);
      }
      Some(Work::Edit(editor)) => {
        let Ok(()) = update_editor(&self.protocol, &editor);
      }
    }

    self.protocol.commit();
    Ok(())
  }
}

fn content_type(protocol: &ZwpTextInputV3, content: &InputContent) -> Result<(), Never> {
  let (hints, purpose) = match content {
    InputContent::Plain(_) => (ContentHint::None, ContentPurpose::Normal),
    InputContent::Password => (
      ContentHint::HiddenText | ContentHint::SensitiveData,
      ContentPurpose::Password,
    ),
  };
  protocol.set_content_type(hints, purpose);
  Ok(())
}

fn update_editor(protocol: &ZwpTextInputV3, editor: &TextInputState) -> Result<(), Never> {
  match &editor.content {
    InputContent::Plain(Some(Surrounding { text, cursor })) => match surrounding(text, *cursor) {
      Ok(Some((window, position))) => {
        protocol.set_surrounding_text(window.to_owned(), position, position)
      }
      Ok(None) => {}
    },
    InputContent::Plain(None) | InputContent::Password => {}
  }

  update_cursor(protocol, editor)
}

fn update_cursor(protocol: &ZwpTextInputV3, editor: &TextInputState) -> Result<(), Never> {
  match editor.cursor {
    Some(cursor) => {
      let max = i32::MAX.unsigned_abs();
      let Ok(wide) = fitted::<_, i32>(cursor.size.width.min(max));
      let Ok(tall) = fitted::<_, i32>(cursor.size.height.min(max));
      protocol.set_cursor_rectangle(cursor.at.x, cursor.at.y, wide, tall);
    }
    None => {}
  }

  Ok(())
}

enum SurroundingText {
  Valid,
  Invalid,
}

impl From<bool> for SurroundingText {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

fn surrounding(text: &str, cursor: u32) -> Result<Option<(&str, i32)>, Never> {
  let Ok(cursor_index) = index(cursor);

  let is_char_boundary_surrounding_text =
    match SurroundingText::from(text.is_char_boundary(cursor_index)) {
      SurroundingText::Valid => SurroundingText::from(!text.contains('\0')),
      SurroundingText::Invalid => SurroundingText::Invalid,
    };

  match is_char_boundary_surrounding_text {
    SurroundingText::Valid => {}
    SurroundingText::Invalid => return Ok(None),
  }

  let Ok(start) =
    fixed_index(text.ceil_char_boundary(cursor_index.within_limits_subtract(2_000)));
  let Ok(from) = index(start);
  let Ok(end) =
    fixed_index(text.floor_char_boundary(text.len().min(from.within_limits_add(4_000))));
  let Ok(through) = index(end);
  let Ok(relative) = fitted::<_, i32>(u64::from(cursor).within_limits_subtract(start));

  Ok(text.get(from..through).map(|window| (window, relative)))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn surrounding_rejects_invalid_cursor_boundaries_and_nuls() {
    assert_eq!(surrounding("café", 3), Ok(Some(("café", 3))));
    assert_eq!(surrounding("café", 4), Ok(None));
    assert_eq!(surrounding("café", u32::MAX), Ok(None));
    assert_eq!(surrounding("a\0b", 1), Ok(None));
  }

  #[test]
  fn surrounding_clips_to_whole_scalars_on_both_sides() {
    let text = "€".repeat(2_000);
    let Ok(window) = surrounding(&text, 3_000);
    let expected = "€".repeat(1_333);
    assert_eq!(window, Some((expected.as_str(), 1_998)));
  }
}
