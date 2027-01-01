//! Compose and edit search and prompt text, including preedit and masked input.

use super::activation::narrowed;
use super::measurement::sized_as;
use super::navigation::driving;
use super::prompts::{Secret, asked_at, asked_wide};
use super::{
  BETWEEN_ROWS, Card, Dirty, OVER_ROWS, Opened, State, inside_left, inside_right, width,
};
use crate::keys::Driving;
use crate::{fitting, marks};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Shape, Weight};
use console_draw_surface::{Composition, InputContent, TextInputState};
use console_input_text::{InputDeletion, TextField, Typed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filled {
  Typed,
  Empty,
}

pub(super) fn in_the_line(state: &State) -> Result<(String, String, Filled), Never> {
  match &state.asking {
    Some(asking) => {
      let Ok((typed, before)) = editing_line(&asking.typed, state.preedit.as_ref());
      let (said, before_2) = match asking.secret {
        Secret::Hidden => {
          let Ok(letters) = console_input_text::grapheme_count(&typed);
          let Ok(caret) = console_input_text::grapheme_count(&before);
          let Ok(letters_2) = index(letters);
          let Ok(caret_2) = index(caret);

          (
            marks::HIDDEN.repeat(letters_2),
            marks::HIDDEN.repeat(caret_2),
          )
        }
        Secret::Shown | Secret::No => (typed, before),
      };
      let Ok(filled) = in_the_line_for_asking(&said);

      return Ok((said, before_2, filled));
    }
    None => {}
  }

  in_the_line_editing_line(state)
}

fn in_the_line_for_asking(said: &str) -> Result<Filled, Never> {
  Ok(match said.len() {
    0 => Filled::Empty,
    1.. => Filled::Typed,
  })
}

fn in_the_line_editing_line(state: &State) -> Result<(String, String, Filled), Never> {
  let Ok(search) = state.search();
  let about = search.map(|sought| sought.about.clone());
  let Ok((typed, before)) = editing_line(&state.typed, state.preedit.as_ref());

  Ok(match (typed.is_empty(), about) {
    (false, _) => (typed, before, Filled::Typed),
    (true, Some(about_2)) => (about_2, String::new(), Filled::Empty),
    (true, None) => (String::new(), String::new(), Filled::Empty),
  })
}

fn editing_line(
  field: &TextField,
  preedit: Option<&Composition>,
) -> Result<(String, String), Never> {
  let Ok(text) = field.text();
  let Ok(prefix) = field.before_caret();

  let preedit_2 = match preedit {
    Some(matched_preedit) => matched_preedit,
    ::core::option::Option::None => return Ok((text.to_owned(), prefix.to_owned())),
  };

  let mut text_2 = text.to_owned();
  text_2.insert_str(prefix.len(), &preedit_2.text);
  let Ok(relative) = index(preedit_2.cursor_end.max(0));
  let before = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(preedit_2.cursor_end),
    &::core::convert::identity(0),
  ) {
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => preedit_2
      .text
      .get(..relative)
      .map_or(preedit_2.text.as_str(), |composed| composed),
    ::core::cmp::Ordering::Less => preedit_2.text.as_str(),
  };
  Ok((text_2, format!("{prefix}{before}")))
}

fn input_content(field: &TextField, secret: Secret) -> Result<InputContent, Never> {
  match secret {
    Secret::Hidden | Secret::Shown => Ok(InputContent::Password),
    Secret::No => {
      let Ok(parts) = crate::field::TextParts::from_field(field);
      parts.plain_content()
    }
  }
}

#[must_use]
pub(super) fn text_input_state(
  state: &State,
  card: &Card,
) -> Result<Option<TextInputState>, Never> {
  let (field, at, wide, secret, identity) = match (&state.sure, state.asking.as_ref()) {
    (Some(_), _) => return Ok(None),
    (None, Some(prompt)) => {
      let Ok(at) = asked_at(card);
      let Ok(wide) = asked_wide(card);
      let at_2 = Point {
        x: at.x,
        y: at.y.within_limits_add(fitting::ROW),
      };
      (
        &prompt.typed,
        at_2,
        wide,
        prompt.secret,
        ::core::primitive::u64::wrapping_shl(1_u64, 32_u32) | u64::from(prompt.identity),
      )
    }
    (None, None) => {
      let Ok(mode) = driving(state);

      match mode {
        Driving::Search => {}
        Driving::Panel | Driving::Question | Driving::Sure => return Ok(None),
      }

      let Ok((at, wide)) = search_line(card, state.opened);
      (&state.typed, at, wide, Secret::No, u64::from(state.here))
    }
  };
  let Ok(content) = input_content(field, secret);
  let Ok(typed) = measured_line(state);
  let Ok(area) = line_area(at, wide);
  let Ok(cursor) = crate::field::Field {
    area,
    trailing: 0,
    shortcut: crate::field::FocusShortcut::Slash,
    content: crate::field::Content::Value(""),
    editing: typed,
  }
  .caret();
  Ok(Some(TextInputState {
    content,
    cursor,
    identity,
  }))
}

pub(super) fn apply_text_input(
  state: &mut State,
  change: console_draw_surface::TextInputChange,
) -> Result<Dirty, Never> {
  let Ok(driving) = driving(state);
  let changed = state.preedit != change.preedit;
  state.preedit = change.preedit;
  let composed = match change.commit.as_deref() {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => "",
  };
  let deletion = InputDeletion {
    before: change.delete_before,
    after: change.delete_after,
  };
  let Ok(edited) = apply_edited(state, driving, composed, deletion);
  Ok(match edited {
    Typed::Edited => Dirty::Yes,
    Typed::Moved | Typed::None => Dirty::from(changed),
  })
}

fn apply_edited(
  state: &mut State,
  driving: Driving,
  composed: &str,
  deletion: InputDeletion,
) -> Result<Typed, Never> {
  Ok(match (driving, state.asking.as_mut()) {
    (Driving::Question, Some(prompt)) => {
      let Ok(typed) = prompt.typed.apply_input(deletion, composed);

      typed
    }
    (Driving::Search, _) => {
      let Ok(typed) = state.typed.apply_input(deletion, composed);

      match typed {
        Typed::Edited => {
          let Ok(()) = narrowed(&mut state.model, &state.rows);
        }
        Typed::Moved | Typed::None => {}
      }

      typed
    }
    _ => {
      state.preedit = None;
      Typed::None
    }
  })
}

fn preedit_underline(state: &State, preedit: &Composition) -> Result<(u32, u32), Never> {
  let (field, masked) = state
    .asking
    .as_ref()
    .map_or((&state.typed, false), |prompt| {
      (&prompt.typed, prompt.secret == Secret::Hidden)
    });
  let Ok(before) = field.before_caret();
  let through = format!("{before}{}", preedit.text);
  let width = |text: &str| -> Result<u32, Never> {
    let display = match masked.then_some(marks::HIDDEN) {
      Some(mark) => {
        let Ok(many) = console_input_text::grapheme_count(text);
        let Ok(many_2) = index(many);
        mark.repeat(many_2)
      }
      None => text.to_owned(),
    };
    let Ok(measured) = sized_as(&display, Weight::Plain, TextStyle::Body);
    Ok(measured.width)
  };
  let Ok(start) = width(before);
  let Ok(end) = width(&through);

  Ok((start, end))
}

pub(super) fn measured_line(state: &State) -> Result<crate::field::Editing, Never> {
  let Ok(mode) = driving(state);

  match mode {
    Driving::Panel | Driving::Sure => return Ok(crate::field::Editing::Inactive),
    Driving::Question | Driving::Search => {}
  }

  let Ok((said, before, _)) = in_the_line(state);
  let Ok(measured) = crate::field::measure(&before);
  let field = state
    .asking
    .as_ref()
    .map_or(&state.typed, |prompt| &prompt.typed);
  let Ok(selection) = field.selection();

  match (state.preedit.as_ref(), selection) {
    (None, Some(range)) => {
      let Ok(start) = console_input_text::between(&said, 0..range.start);
      let Ok(end) = console_input_text::between(&said, 0..range.end);
      let Ok(from) = crate::field::measure(start);
      let Ok(through) = crate::field::measure(end);
      return Ok(crate::field::Editing::Range {
        caret: measured.width,
        start: from.width,
        end: through.width,
      });
    }
    _ => {}
  }

  measured_line_preedit(state, measured)
}

fn measured_line_preedit(
  state: &State,
  measured: Size<u32>,
) -> Result<crate::field::Editing, Never> {
  let (caret, preedit) = match state.preedit.as_ref() {
    Some(preedit) => {
      let Ok(underline) = preedit_underline(state, preedit);
      let visibility =
        (preedit.cursor_begin.max(preedit.cursor_end) >= 0).then_some(measured.width);
      (visibility, Some(underline))
    }
    None => (Some(measured.width), None),
  };
  Ok(crate::field::Editing::Active { caret, preedit })
}

pub(super) fn line_area(at: Point<i32>, wide: u32) -> Result<crate::canvas::Area, Never> {
  let Ok(width) = fitted::<u32, i32>(wide);
  Ok(crate::canvas::Area {
    origin: at,
    size: Size {
      width,
      height: crate::field::HEIGHT,
    },
  })
}

pub(super) fn search_line(card: &Card, opened: Opened) -> Result<(Point<i32>, u32), Never> {
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let top = match opened {
    Opened::Expanded => card.y.within_limits_subtract(fitting::ROW),
    Opened::No => card
      .y
      .within_limits_add(fitting::STRIP)
      .within_limits_add(OVER_ROWS),
  };

  Ok((
    Point {
      x: left,
      y: top.within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
    },
    wide,
  ))
}

pub(super) fn line_shapes(
  state: &State,
  typed: crate::field::Editing,
  at: Point<i32>,
  wide: u32,
  wearing: &Wearing,
) -> Result<Vec<Shape>, Never> {
  let Ok((said, _, filled)) = in_the_line(state);
  let content = match filled {
    Filled::Typed => crate::field::Content::Value(&said),
    Filled::Empty => crate::field::Content::Placeholder(&said),
  };
  let Ok(area) = line_area(at, wide);
  let mut shapes = Vec::new();
  let Ok(_cursor) = crate::field::Field {
    area,
    trailing: 0,
    shortcut: crate::field::FocusShortcut::Slash,
    content,
    editing: typed,
  }
  .paint(&mut shapes, wearing);
  Ok(shapes)
}
