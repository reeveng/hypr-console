//! The single-line editor shared by panels and application toolbars.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Clip, Edge, Panel, Round, Shape, Text, Weight};
use console_draw_painting::{Run, measure_text};
use console_draw_surface::{
  Composition, InputContent, KeyPress, Part, Surrounding, TextInputState,
};
pub use console_input_text::{
  Collaborator, InputDeletion, InvalidPresence, Row, TextArea, TextField, Typed, Way, utf16,
};

use console_panel_user_interface_canvas::canvas::{Area, AreaLayout};
use console_panel_user_interface_strip::strip;

pub const HEIGHT: i32 = strip::HEIGHT;
const PADDING: i32 = 16;
const CARET_WIDTH: u32 = 2;

#[derive(Clone, Copy)]
pub enum FocusShortcut {
  Slash,
  Location,
}

impl FocusShortcut {
  pub fn slash(press: KeyPress) -> Result<Option<()>, Never> {
    use console_panel_user_interface_strip::keys::panel;
    let Ok(command) = panel::search(press);
    Ok((command == panel::Search::Start).then_some(()))
  }

  fn badge(self) -> Result<(&'static str, i32), Never> {
    Ok(match self {
      Self::Slash => ("/", 28),
      Self::Location => ("Ctrl+L", 54),
    })
  }
}

pub enum Content<'a> {
  Value(&'a str),
  Placeholder(&'a str),
}

#[derive(Clone, Copy)]
pub enum Editing {
  Inactive,
  Selected,
  Range {
    caret: u32,
    start: u32,
    end: u32,
  },
  Active {
    caret: Option<u32>,
    preedit: Option<(u32, u32)>,
  },
}

pub mod area;
pub mod clipboard;
pub mod gesture;
pub mod menu;

pub enum Editor<'a> {
  Field(&'a mut TextField),
  Password(&'a mut TextField),
  Area(&'a mut TextArea),
}

impl Editor<'_> {
  pub fn select(self, position: u32, selection: gesture::Selection) -> Result<Typed, Never> {
    use gesture::Selection;

    match (self, selection) {
      (Self::Password(field), Selection::Word) => field.moved_to(position),
      (Self::Field(field) | Self::Password(field), Selection::Place) => field.moved_to(position),
      (Self::Field(field) | Self::Password(field), Selection::Extend) => {
        field.extended_to(position)
      }
      (Self::Field(field), Selection::Word) => field.select_word(position),
      (Self::Area(area), mode) => Self::select_area(area, position, mode),
    }
  }

  fn select_area(
    area: &mut TextArea,
    position: u32,
    selection: gesture::Selection,
  ) -> Result<Typed, Never> {
    use gesture::Selection;

    match selection {
      Selection::Place => area.placed(position),
      Selection::Extend => area.extended_to(position),
      Selection::Word => area.select_word(position),
    }
  }

  pub fn perform(
    self,
    effect: menu::Effect,
    clipboard: &mut clipboard::Clipboard,
  ) -> Result<Typed, Never> {
    use menu::Effect;

    match effect {
      Effect::Redraw => Ok(Typed::None),
      Effect::CopyAll => {
        let Ok(text) = self.copyable_text();

        Self::perform_copy_all(clipboard, text)
      }
      Effect::Copy | Effect::Cut => {
        let Ok(()) = self.copy(effect, clipboard);
        Ok(Typed::None)
      }
      Effect::Paste => {
        let Ok(()) = clipboard.paste();
        Ok(Typed::None)
      }
      Effect::Edit(edit) => {
        let Ok(()) = clipboard.cancel();
        let Ok(press) = edit.press();

        self.perform_edit(press)
      }
    }
  }

  fn perform_copy_all(
    clipboard: &mut clipboard::Clipboard,
    text: Option<&str>,
  ) -> Result<Typed, Never> {
    match text {
      Some(contents) => {
        let Ok(()) = clipboard.copy(contents);
      }
      None => {}
    }

    Ok(Typed::None)
  }

  fn perform_edit(self, press: KeyPress) -> Result<Typed, Never> {
    match self {
      Self::Field(field) | Self::Password(field) => field.typed_press(press),
      Self::Area(area) => area.typed_press(press, &[]),
    }
  }

  fn copyable_text(&self) -> Result<Option<&str>, Never> {
    let Ok(text) = match self {
      Self::Field(field) => field.text(),
      Self::Area(area) => area.text(),
      Self::Password(_) => return Ok(None),
    };
    Ok((!text.is_empty()).then_some(text))
  }

  fn copy(self, effect: menu::Effect, clipboard: &mut clipboard::Clipboard) -> Result<(), Never> {
    let Ok(selected) = match &self {
      Self::Field(field) => field.selected_text(),
      Self::Area(area) => area.selected_text(),
      Self::Password(_) => Ok(None),
    };

    Self::copy_effect(effect, clipboard, selected)
  }

  fn copy_effect(
    effect: menu::Effect,
    clipboard: &mut clipboard::Clipboard,
    selected: Option<&str>,
  ) -> Result<(), Never> {
    match (selected, effect) {
      (Some(text), menu::Effect::Copy) => clipboard.copy(text),
      (Some(text), menu::Effect::Cut) => clipboard.cut(text),
      _ => Ok(()),
    }
  }

  pub fn change(self, change: clipboard::Change) -> Result<Typed, Never> {
    match (self, change) {
      (Self::Field(field) | Self::Password(field), clipboard::Change::Paste(text)) => {
        field.paste(&text)
      }
      (Self::Area(area), clipboard::Change::Paste(text)) => area.paste(&text),
      (Self::Field(field), clipboard::Change::Cut) => field.delete_selection(),
      (Self::Area(area), clipboard::Change::Cut) => area.delete_selection(),
      (Self::Password(_), clipboard::Change::Cut) => Ok(Typed::None),
    }
  }
}

#[derive(Clone, Copy)]
pub struct TextParts<'a> {
  pub before: &'a str,
  pub after: &'a str,
}

impl<'a> TextParts<'a> {
  pub fn from_field(field: &'a TextField) -> Result<Self, Never> {
    let Ok(text) = field.text();
    let Ok(before) = field.before_caret();
    let after = match text.get(before.len()..) {
      Some(after) => after,
      None => "",
    };
    Ok(Self { before, after })
  }

  #[doc = "Share committed plain text with the input method. Password fields must send only InputContent::Password."]
  pub fn plain_content(self) -> Result<InputContent, Never> {
    let Ok(cursor) = fitted(self.before.len());
    Ok(InputContent::Plain(Some(Surrounding {
      text: format!("{}{}", self.before, self.after),
      cursor,
    })))
  }

  pub fn plain_input(self, cursor: Option<Part>, identity: u64) -> Result<TextInputState, Never> {
    let Ok(content) = self.plain_content();
    Ok(TextInputState {
      content,
      cursor,
      identity,
    })
  }
}

pub struct Draft {
  pub text: String,
  pub editing: Editing,
}

impl Draft {
  pub fn from_field(field: &TextField, preedit: Option<&Composition>) -> Result<Self, Never> {
    let Ok(text) = field.text();
    let Ok(parts) = TextParts::from_field(field);
    let Ok(mut draft) = Self::new(parts, preedit);
    let Ok(selection) = field.selection();

    match (preedit, selection, draft.editing) {
      (
        None,
        Some(range),
        Editing::Active {
          caret: Some(caret), ..
        },
      ) => {
        let Ok(start) = console_input_text::between(text, 0..range.start);
        let Ok(end) = console_input_text::between(text, 0..range.end);
        let Ok(from) = measure(start);
        let Ok(through) = measure(end);
        draft.editing = Editing::Range {
          caret,
          start: from.width,
          end: through.width,
        };
      }
      _ => {}
    }

    Ok(draft)
  }

  #[must_use]
  pub fn new(parts: TextParts<'_>, preedit: Option<&Composition>) -> Result<Self, Never> {
    let TextParts { before, after } = parts;
    let Ok(start) = measure(before);
    let (text, editing) = match preedit {
      Some(composition) => {
        let inserted = format!("{before}{}", composition.text);
        let Ok(end) = measure(&inserted);
        let caret = match (composition.cursor_begin, composition.cursor_end) {
          (0.., _) | (_, 0..) => {
            let Ok(prefix) = Self::from_composition(composition);
            let Ok(through) = measure(&format!("{before}{prefix}"));
            Some(through.width)
          }
          (..=-1, ..=-1) => None,
        };
        (
          format!("{inserted}{after}"),
          Editing::Active {
            caret,
            preedit: Some((start.width, end.width)),
          },
        )
      }
      None => (
        format!("{before}{after}"),
        Editing::Active {
          caret: Some(start.width),
          preedit: None,
        },
      ),
    };
    Ok(Self { text, editing })
  }

  fn from_composition(composition: &Composition) -> Result<&str, Never> {
    let Ok(offset) = index(composition.cursor_end.max(0));
    Ok(match composition.text.get(..offset) {
      Some(prefix) => prefix,
      None => composition.text.as_str(),
    })
  }
}

pub struct Field<'a> {
  pub area: Area,
  pub trailing: i32,
  pub shortcut: FocusShortcut,
  pub content: Content<'a>,
  pub editing: Editing,
}

#[must_use]
pub fn measure(said: &str) -> Result<Size<u32>, Never> {
  let Ok(font) = TextStyle::Body.font();
  measure_text(
    Run {
      said,
      weight: Weight::Plain,
      width: u32::MAX,
    },
    &font,
  )
}

struct Line {
  area: Area,
  origin: Point<i32>,
  height: u32,
}

impl Line {
  fn at(&self, width: u32) -> Result<Point<i32>, Never> {
    let Ok(offset) = fitted::<u32, i32>(width);
    Ok(Point {
      x: self.origin.x.within_limits_add(offset),
      y: self.origin.y,
    })
  }
}

impl Field<'_> {
  pub fn caret_at(&self, said: &str, point: Point<i32>) -> Result<u32, Never> {
    let Ok(line) = self.layout();
    let Ok(font) = TextStyle::Body.font();
    let x = point
      .x
      .within_limits_subtract(line.origin.x)
      .max(0)
      .unsigned_abs();
    area::caret_position(said, &font, Weight::Plain, x)
  }

  fn layout(&self) -> Result<Line, Never> {
    let Ok(metrics) = measure("M");
    let Ok(height) = fitted::<u32, i32>(metrics.height);
    let Ok((_, badge)) = self.shortcut.badge();
    let line = Area {
      origin: Point {
        x: self.area.origin.x.within_limits_add(PADDING),
        y: self.area.origin.y,
      },
      size: Size {
        width: self
          .area
          .size
          .width
          .within_limits_subtract(PADDING.within_limits_multiply(2))
          .within_limits_subtract(self.trailing)
          .within_limits_subtract(badge)
          .max(0),
        height: self.area.size.height,
      },
    };
    let caret = match self.editing {
      Editing::Active {
        caret: Some(width), ..
      } => width,
      Editing::Range { caret, .. } => caret,
      Editing::Active { caret: None, .. } | Editing::Inactive | Editing::Selected => 0,
    };
    let overflow = caret.within_limits_subtract(
      line
        .size
        .width
        .unsigned_abs()
        .within_limits_subtract(CARET_WIDTH),
    );
    let Ok(shift) = fitted::<u32, i32>(overflow);
    Ok(Line {
      area: line,
      origin: Point {
        x: line.origin.x.within_limits_subtract(shift),
        y: line.origin.y.within_limits_add(
          line
            .size
            .height
            .within_limits_subtract(height)
            .within_limits_divide(2),
        ),
      },
      height: metrics.height,
    })
  }

  fn cursor(&self, line: &Line) -> Result<Option<Part>, Never> {
    Ok(match self.editing {
      Editing::Active {
        caret: Some(width), ..
      } => {
        let Ok(at) = line.at(width);
        Some(Part {
          at,
          size: Size {
            width: CARET_WIDTH,
            height: line.height,
          },
        })
      }
      Editing::Active { caret: None, .. }
      | Editing::Inactive
      | Editing::Selected
      | Editing::Range { .. } => None,
    })
  }

  #[must_use]
  pub fn caret(&self) -> Result<Option<Part>, Never> {
    let Ok(line) = self.layout();
    self.cursor(&line)
  }

  pub fn paint(&self, shapes: &mut Vec<Shape>, colors: &Wearing) -> Result<Option<Part>, Never> {
    let Ok(size) = self.area.pixel_size();
    let edge = match self.editing {
      Editing::Inactive => Edge::Of {
        wide: 1,
        color: colors.panel,
      },
      Editing::Selected | Editing::Active { .. } | Editing::Range { .. } => Edge::Of {
        wide: 2,
        color: colors.pink,
      },
    };
    shapes.push(Shape::Panel(Panel {
      at: self.area.origin,
      size,
      round: Round(strip::ROUND),
      fill: colors.night,
      edge,
    }));
    let Ok(line) = self.layout();
    let Ok(clip_size) = line.area.pixel_size();
    shapes.push(Shape::Clip(Clip::To {
      at: line.area.origin,
      size: clip_size,
    }));
    let (said, ink) = match self.content {
      Content::Value(written) => (written, colors.text),
      Content::Placeholder(hint) => (hint, colors.soft),
    };

    let Ok(font) = self.paint_font(shapes, colors, &line, said);
    shapes.push(Shape::Text(Text {
      at: line.origin,
      width: u32::MAX,
      said: said.to_owned(),
      weight: Weight::Plain,
      font,
      ink,
    }));

    let Ok(cursor) = self.paint_cursor(shapes, colors, &line);

    shapes.push(Shape::Clip(Clip::Lifted));
    let Ok(()) = self.paint_shortcut(shapes, colors);
    Ok(cursor)
  }

  fn paint_font(
    &self,
    shapes: &mut Vec<Shape>,
    colors: &Wearing,
    line: &Line,
    said: &str,
  ) -> Result<console_core_fonts::Font, Never> {
    let highlight = match self.editing {
      Editing::Selected => {
        let Ok(width) = measure(said);
        Some((0, width.width))
      }
      Editing::Range { start, end, .. } => Some((start, end)),
      Editing::Active { .. } | Editing::Inactive => None,
    };

    match highlight {
      Some((start, end)) => {
        let Ok(at) = line.at(start);
        shapes.push(Shape::Panel(Panel {
          at,
          size: Size {
            width: end.within_limits_subtract(start),
            height: line.height,
          },
          round: Round(2),
          fill: colors.fill,
          edge: Edge::None,
        }));
      }
      None => {}
    }

    TextStyle::Body.font()
  }

  fn paint_cursor(
    &self,
    shapes: &mut Vec<Shape>,
    colors: &Wearing,
    line: &Line,
  ) -> Result<Option<Part>, Never> {
    match self.editing {
      Editing::Active {
        preedit: Some((start, end)),
        ..
      } => {
        let Ok(from) = line.at(start);
        let Ok(height) = fitted::<u32, i32>(line.height);
        let at = Point {
          x: from.x,
          y: from.y.within_limits_add(height),
        };
        shapes.push(Shape::Panel(Panel {
          at,
          size: Size {
            width: end.within_limits_subtract(start),
            height: 2,
          },
          round: Round(0),
          fill: colors.pink,
          edge: Edge::None,
        }));
      }
      Editing::Active { preedit: None, .. }
      | Editing::Selected
      | Editing::Inactive
      | Editing::Range { .. } => {}
    }

    let Ok(cursor) = self.cursor(line);

    match cursor.as_ref() {
      Some(part) => shapes.push(Shape::Panel(Panel {
        at: part.at,
        size: part.size,
        round: Round(0),
        fill: colors.pink,
        edge: Edge::None,
      })),
      None => {}
    }

    Ok(cursor)
  }

  fn paint_shortcut(&self, shapes: &mut Vec<Shape>, colors: &Wearing) -> Result<(), Never> {
    let Ok((label, badge_width)) = self.shortcut.badge();
    let Ok(right) = self.area.right();
    let gap = 8;
    let height = 26_i32.min(self.area.size.height);
    let at = Point {
      x: right
        .within_limits_subtract(self.trailing)
        .within_limits_subtract(gap)
        .within_limits_subtract(badge_width),
      y: self.area.origin.y.within_limits_add(
        self
          .area
          .size
          .height
          .within_limits_subtract(height)
          .within_limits_divide(2),
      ),
    };

    match (at.x.cmp(&self.area.origin.x), height) {
      (core::cmp::Ordering::Equal | core::cmp::Ordering::Greater, 1..) => {}
      (core::cmp::Ordering::Less, _) | (_, ..=0) => return Ok(()),
    }

    let size = Size {
      width: badge_width.unsigned_abs(),
      height: height.unsigned_abs(),
    };
    shapes.push(Shape::Panel(Panel {
      at,
      size,
      round: Round(6),
      fill: colors.ground,
      edge: Edge::None,
    }));
    let Ok(font) = TextStyle::Caption.font();
    let Ok(metrics) = measure_text(
      Run {
        said: label,
        weight: Weight::Plain,
        width: size.width,
      },
      &font,
    );
    let Ok(x) = fitted::<u32, i32>(
      size
        .width
        .within_limits_subtract(metrics.width)
        .within_limits_divide(2),
    );
    let Ok(y) = fitted::<u32, i32>(
      size
        .height
        .within_limits_subtract(metrics.height)
        .within_limits_divide(2),
    );
    shapes.push(Shape::Text(Text {
      at: Point {
        x: at.x.within_limits_add(x),
        y: at.y.within_limits_add(y),
      },
      width: size.width,
      said: label.to_owned(),
      weight: Weight::Plain,
      font,
      ink: colors.soft,
    }));
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn surrounding_text_uses_the_byte_offset_of_the_grapheme_caret() {
    let Ok(mut field) = TextField::holding("a👋b");
    let Ok(_) = field.moved_to(2);
    let Ok(parts) = TextParts::from_field(&field);
    let Ok(input) = parts.plain_input(None, 42);
    assert_eq!(input.identity, 42);
    assert_eq!(
      input.content,
      InputContent::Plain(Some(Surrounding {
        text: "a👋b".to_owned(),
        cursor: 5,
      }))
    );
  }

  #[test]
  fn copy_all_preserves_the_selection_and_excludes_passwords() {
    let Ok(mut field) = TextField::holding("a👋b");
    let Ok(_) = field.extended_to(1);
    assert_eq!(Editor::Field(&mut field).copyable_text(), Ok(Some("a👋b")));
    assert_eq!(field.selected_text(), Ok(Some("👋b")));
    assert_eq!(Editor::Password(&mut field).copyable_text(), Ok(None));
    let Ok(mut area) = TextArea::holding("one\ntwo");
    assert_eq!(
      Editor::Area(&mut area).copyable_text(),
      Ok(Some("one\ntwo"))
    );
    assert_eq!(
      Editor::Field(&mut TextField::default()).copyable_text(),
      Ok(None)
    );
  }
}
