//! Drawing one arrangement onto one frame.
//!
//! Everything here is decided somewhere else: `layout` says which keys there
//! are and `layout::layout_keys` says where, `configuration` says what color they are and
//! what font is on them, and `drawing` rasterizes them. This is the half page
//! that puts those together, and it is separate from all three because it is
//! the only part that has to happen inside a frame the compositor is waiting
//! for.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_finite_numbers::{FiniteF64, ParseError};
use console_core_fonts::{Font, Weight};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_draw_painting::text::Style;

use crate::configuration::{Configuration, Scheme};
use crate::drawing::{FontDescription, Letter, LogicalPixels, Rectangle, Surface, inset};
use crate::layout::{Key, Kind, Layout, Placed, modifiers};

const NO_LANGUAGE_NAMED: &str = "";

const EDGE: LogicalPixels = LogicalPixels(2.0);

pub struct Look<'a> {
  pub configuration: &'a Configuration,
  pub layout: &'a Layout,
  pub keys: &'a [Placed],
  pub pressed: Option<u32>,
  pub held: u8,
  pub selected: Option<u32>,
  pub language: Option<&'a str>,
  pub room: Size<f64>,
}

fn configured_font(description: &str) -> Result<FontDescription, Never> {
  let Ok((name, height)) = sized_font(description.trim());
  let Ok((family, weight, style)) = styled_font(name);

  Ok(FontDescription {
    font: Font {
      family: family.to_string(),
      height: height.max(1),
    },
    weight,
    style,
  })
}

const PIXELS_PER_POINT: f64 = 96.0 / 72.0;

fn font_height(suffix: &str) -> Result<u32, ParseError> {
  let (number, factor) = match suffix.strip_suffix("px") {
    Some(pixels) => (pixels, 1.0),
    None => (suffix, PIXELS_PER_POINT),
  };
  let value = number.parse::<FiniteF64>()?;
  let Ok(height) = console_core_number_conversion::whole_u32(f64::from(value) * factor);

  Ok(height)
}

fn sized_font(family: &str) -> Result<(&str, u32), Never> {
  let Ok(default) = console_core_number_conversion::whole_u32(16.0 * PIXELS_PER_POINT);
  let (name, last) = match family.rsplit_once(' ') {
    Some(parts) => parts,
    None => return Ok((family, default)),
  };

  match font_height(last) {
    Ok(height) => Ok((name, height)),
    Err(fault) => {
      console_core_logging::debug!("using the default size for font {family:?}: {fault}");

      Ok((family, default))
    }
  }
}

fn styled_font(description: &str) -> Result<(&str, Weight, Style), Never> {
  let mut family = description;
  let mut weight = Weight::Plain;
  let mut style = Style::Normal;

  for _word in description.split_whitespace().rev() {
    let Ok(step) = style_word(family, weight, style);

    match step {
      StyleStep::Stop => break,
      StyleStep::Again(before, weight_2, style_2) => {
        family = before;
        weight = weight_2;
        style = style_2;
      }
    }
  }

  Ok((family, weight, style))
}

enum StyleStep<'a> {
  Stop,
  Again(&'a str, Weight, Style),
}

fn style_word<'a>(family: &'a str, weight: Weight, style: Style) -> Result<StyleStep<'a>, Never> {
  let (before, last) = match family.rsplit_once(' ') {
    Some(parts) => parts,
    None => return Ok(StyleStep::Stop),
  };

  style_name((before, last), weight, style)
}

fn style_name<'a>(
  (before, last): (&'a str, &str),
  weight: Weight,
  style: Style,
) -> Result<StyleStep<'a>, Never> {
  match last.to_ascii_lowercase().as_str() {
    "bold" => Ok(StyleStep::Again(before, Weight::Bold, style)),
    "italic" => Ok(StyleStep::Again(before, weight, Style::Italic)),
    "oblique" => Ok(StyleStep::Again(before, weight, Style::Oblique)),
    "normal" | "regular" => Ok(StyleStep::Again(before, weight, style)),
    _family => Ok(StyleStep::Stop),
  }
}

pub fn keyboard(onto: &mut Surface<'_>, look: &Look) -> Result<(), Never> {
  let Look {
    configuration,
    layout,
    keys,
    pressed,
    held,
    selected,
    language,
    room,
  } = *look;
  let Ok(font) = configured_font(&configuration.font);

  let Ok(()) = fill_background(onto, configuration, room);

  for placed in keys {
    let Ok(()) = paint_key(
      onto,
      KeyPaint {
        configuration,
        layout,
        placed: *placed,
        pressed,
        selected,
        held,
        language,
        font: &font,
      },
    );
  }

  Ok(())
}

fn fill_background(
  onto: &mut Surface<'_>,
  configuration: &Configuration,
  room: Size<f64>,
) -> Result<(), Never> {
  match configuration.schemes.first() {
    Some(first) => onto.fill_rectangle(
      first.background,
      Rectangle {
        origin: Point { x: 0.0, y: 0.0 },
        size: room,
      },
      0,
    ),
    None => Ok(()),
  }
}

struct KeyPaint<'a> {
  configuration: &'a Configuration,
  layout: &'a Layout,
  placed: Placed,
  pressed: Option<u32>,
  selected: Option<u32>,
  held: u8,
  language: Option<&'a str>,
  font: &'a FontDescription,
}

fn paint_key(onto: &mut Surface<'_>, paint: KeyPaint<'_>) -> Result<(), Never> {
  let Ok(at) = index(paint.placed.at);
  let key = match paint.layout.keys.get(at) {
    Some(key) => key,
    None => return Ok(()),
  };
  let Ok(schemes) = fitted::<_, u32>(paint.configuration.schemes.len());
  let Ok(wanted) = index(u32::from(key.scheme).min(schemes.within_limits_subtract(1)));
  let scheme = match paint.configuration.schemes.get(wanted) {
    Some(scheme) => scheme,
    None => return Ok(()),
  };
  let Ok(showing) = showing_of(paint.pressed, paint.selected, paint.placed.at);
  let Ok(rounding) = fitted(paint.configuration.rounding);

  one(
    onto,
    key,
    &paint.placed,
    &DrawingContext {
      scheme,
      showing,
      held: paint.held,
      language: paint.language,
      font: paint.font,
      rounding,
    },
  )
}

fn showing_of(pressed: Option<u32>, selected: Option<u32>, at: u32) -> Result<Showing, Never> {
  Ok(match (pressed == Some(at), selected == Some(at)) {
    (true, _) => Showing::Pressed,
    (false, true) => Showing::Under,
    (false, false) => Showing::Plain,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Showing {
  Pressed,
  Under,
  Plain,
}

struct DrawingContext<'a> {
  scheme: &'a Scheme,
  showing: Showing,
  held: u8,
  language: Option<&'a str>,
  font: &'a FontDescription,
  rounding: i32,
}

fn face_of(showing: Showing, scheme: &Scheme) -> Result<crate::configuration::Color, Never> {
  Ok(match showing {
    Showing::Pressed => scheme.high,
    Showing::Under => scheme.selected,
    Showing::Plain => scheme.foreground,
  })
}

fn text_of(showing: Showing, scheme: &Scheme) -> Result<crate::configuration::Color, Never> {
  Ok(match showing {
    Showing::Pressed => scheme.text_press,
    Showing::Under => scheme.text_selected,
    Showing::Plain => scheme.text,
  })
}

fn key_label<'a>(key: &'a Key, held: u8, language: Option<&'a str>) -> Result<&'a str, Never> {
  match key.kind {
    Kind::Language => language_label(language),
    Kind::Pad
    | Kind::Code { .. }
    | Kind::Mod(_)
    | Kind::Copy { .. }
    | Kind::Layout(_)
    | Kind::Back
    | Kind::Next
    | Kind::Symbols
    | Kind::Compose
    | Kind::EndRow => shifted_label(key, held),
  }
}

fn language_label(language: Option<&str>) -> Result<&str, Never> {
  Ok(match language {
    Some(language_2) => language_2,
    None => NO_LANGUAGE_NAMED,
  })
}

fn shifted_label(key: &Key, held: u8) -> Result<&str, Never> {
  Ok(
    match (held & (modifiers::SHIFT | modifiers::CAPS_LOCK), key.shift) {
      (0, _) | (_, "") => key.label,
      (_, shifted) => shifted,
    },
  )
}

fn one(
  onto: &mut Surface<'_>,
  key: &Key,
  placed: &Placed,
  ink: &DrawingContext,
) -> Result<(), Never> {
  let DrawingContext {
    scheme,
    showing,
    held,
    language,
    font,
    rounding,
  } = *ink;
  let at = placed.bounds;
  let Ok(face) = face_of(showing, scheme);
  let Ok(face_bounds) = inset(at, EDGE);
  let Ok(()) = onto.fill_rectangle(face, face_bounds, rounding);

  let Ok(label) = key_label(key, held, language);

  match label.len() {
    0 => return Ok(()),
    1.. => {}
  }

  let Ok(ink_2) = text_of(showing, scheme);
  let Ok(()) = onto.draw_text(Letter {
    color: ink_2,
    at,
    border: EDGE,
    label,
    font,
  });

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::layout::{find_layout, layout_keys, of};

  #[test]
  fn nonfinite_font_sizes_fall_back_to_the_default_height() {
    let Ok(default) = configured_font("Noto Sans");

    for description in ["Noto Sans NaN", "Noto Sans infpx", "Noto Sans 1e999"] {
      let Ok(font) = configured_font(description);
      assert_eq!(font.font.height, default.font.height);
    }
  }

  #[test]
  fn configured_fonts_keep_their_family_size_and_style() {
    let Ok(default) = configured_font("Noto Sans 16");
    let Ok(pixels) = configured_font("Noto Sans Bold Italic 20px");
    let Ok(family) = configured_font("Noto Sans");

    assert_eq!(default.font.family, "Noto Sans");
    assert_eq!(default.font.height, 21);
    assert_eq!(
      pixels.font,
      Font {
        family: "Noto Sans".to_string(),
        height: 20
      }
    );
    assert_eq!(pixels.weight, Weight::Bold);
    assert_eq!(pixels.style, Style::Italic);
    assert_eq!(family.font.family, "Noto Sans");
  }

  #[test]
  fn what_is_drawn_is_inside_the_keyboard() -> Result<(), &'static str> {
    let Ok(name) = find_layout("full");
    let name_2 = name.ok_or("a layout called full")?;
    let Ok(layout) = of(name_2);
    let Ok(keys) = layout_keys(
      layout,
      Size {
        width: 1024.0,
        height: 260.0,
      },
    );

    for key in &keys {
      let Ok(Rectangle { origin, size }) = inset(key.bounds, EDGE);

      assert!(
        size.width > 0.0 && size.height > 0.0,
        "a key with no face left after its border"
      );
      assert!(origin.x >= 0.0);
      assert!(origin.y >= 0.0);
      assert!(origin.x + size.width <= 1024.0);
      assert!(origin.y + size.height <= 260.0);
    }

    Ok(())
  }

  #[test]
  fn the_gap_between_two_keys_is_a_border_from_each() {
    let size = Size {
      width: 100.0,
      height: 50.0,
    };
    let Ok(left) = inset(
      Rectangle {
        origin: Point { x: 0.0, y: 0.0 },
        size,
      },
      EDGE,
    );
    let Ok(right) = inset(
      Rectangle {
        origin: Point { x: 100.0, y: 0.0 },
        size,
      },
      EDGE,
    );
    let gap = right.origin.x - (left.origin.x + left.size.width);
    assert!((gap - EDGE.0 * 2.0).abs() < 0.001, "the gap is {gap}");
  }
}
