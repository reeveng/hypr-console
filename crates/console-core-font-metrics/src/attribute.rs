//! Primary attributes typically used for font classification and selection.

use console_core_font_reading::{
  FontRef, TableProvider,
  tables::{
    head::{Head, MacStyle},
    os2::{Os2, SelectionFlags},
    post::Post,
  },
};

#[doc = " Stretch, style and weight attributes of a font."]
#[doc = ""]
#[doc = " Variable fonts may contain axes that modify these attributes. The"]
#[doc = " [new](Self::new) method on this type returns values for the default"]
#[doc = " instance."]
#[doc = ""]
#[doc = " These are derived from values in the"]
#[doc = " [OS/2](https://learn.microsoft.com/en-us/typography/opentype/spec/os2) if"]
#[doc = " available. Otherwise, they are retrieved from the"]
#[doc = " [head](https://learn.microsoft.com/en-us/typography/opentype/spec/head)"]
#[doc = " table."]
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Attributes {
  pub stretch: Stretch,
  pub style: Style,
  pub weight: Weight,
}

impl Attributes {
  #[doc = " Extracts the stretch, style and weight attributes for the default"]
  #[doc = " instance of the given font."]
  #[must_use]
  pub fn new(font: &FontRef) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match font.os2() {
      Ok(os2) => {
        let Ok(explicit_value) = Self::from_os2_post(
          os2,
          match font.post() {
            Ok(value) => Some(value),
            Err(_missing_post_table) => None,
          },
        );
        explicit_value
      }
      Err(_missing_os2_table) => {
        let Ok(explicit_value) = Self::new_step(font);
        explicit_value
      },
    })
  }

  fn new_step(font: &FontRef) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match font.head() {
      Ok(head) => {
        let Ok(explicit_value) = Self::from_head(head);
        explicit_value
      }
      Err(_missing_head_table) => Self::default(),
    })
  }

  #[must_use]
  fn from_os2_post(
    os2: Os2,
    post: Option<Post>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(us_width_class) = os2.us_width_class();
    let Ok(stretch) = Stretch::from_width_class(us_width_class);

    let Ok(fs_selection) = os2.fs_selection();
    let Ok(contains) = fs_selection.contains(SelectionFlags::ITALIC);
    let style = match contains {
      console_core_font_reading::Presence::Present => Style::Italic,
      console_core_font_reading::Presence::Absent => {
        let Ok(fs_selection_contains) = fs_selection.contains(SelectionFlags::OBLIQUE);

        match fs_selection_contains {
          console_core_font_reading::Presence::Present => {
            let angle = post.map(|post_2| {
              let Ok(_converted_number) =
                ::console_core_number_conversion::nearest_f32_from_f64({
                  let Ok(italic_angle) = post_2.italic_angle();
                  let Ok(value) = italic_angle.to_f64();
                  value
                });
              _converted_number
            });
            Style::Oblique(angle)
          }
          console_core_font_reading::Presence::Absent => Style::Normal,
        }
      }
    };

    let Ok(us_weight_class) = os2.us_weight_class();
    let weight = Weight(f32::from(us_weight_class));

    Ok(Self {
      stretch,
      style,
      weight,
    })
  }

  #[must_use]
  fn from_head(head: Head) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(mac_style) = head.mac_style();
    let Ok(italic) = mac_style.contains(MacStyle::ITALIC);
    let style = match italic {
      console_core_font_reading::Presence::Present => Style::Italic,
      console_core_font_reading::Presence::Absent => Default::default(),
    };
    let Ok(bold) = mac_style.contains(MacStyle::BOLD);
    let weight = match bold {
      console_core_font_reading::Presence::Present => Weight::BOLD,
      console_core_font_reading::Presence::Absent => Default::default(),
    };

    Ok(Self {
      stretch: Stretch::default(),
      style,
      weight,
    })
  }
}

#[doc = " Visual width of a font-- a relative change from the normal aspect"]
#[doc = " ratio, typically in the range 0.5 to 2.0."]
#[doc = ""]
#[doc = " In variable fonts, this can be controlled with the `wdth` axis."]
#[doc = ""]
#[doc = " See <https://fonts.google.com/knowledge/glossary/width>"]
#[derive(Copy, Clone, PartialEq, PartialOrd, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "Stretch stores a dimensionless ratio to normal glyph width"
  )
)]
pub struct Stretch(f32);

impl Stretch {
  #[doc = " Width that is 50% of normal."]
  pub const ULTRA_CONDENSED: Self = Self(0.5);

  #[doc = " Width that is 62.5% of normal."]
  pub const EXTRA_CONDENSED: Self = Self(0.625);

  #[doc = " Width that is 75% of normal."]
  pub const CONDENSED: Self = Self(0.75);

  #[doc = " Width that is 87.5% of normal."]
  pub const SEMI_CONDENSED: Self = Self(0.875);

  #[doc = " Width that is 100% of normal."]
  pub const NORMAL: Self = Self(1.0);

  #[doc = " Width that is 112.5% of normal."]
  pub const SEMI_EXPANDED: Self = Self(1.125);

  #[doc = " Width that is 125% of normal."]
  pub const EXPANDED: Self = Self(1.25);

  #[doc = " Width that is 150% of normal."]
  pub const EXTRA_EXPANDED: Self = Self(1.5);

  #[doc = " Width that is 200% of normal."]
  pub const ULTRA_EXPANDED: Self = Self(2.0);
}

impl Stretch {
  #[doc = " Creates a new stretch attribute with the given ratio."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "This constructor turns the dimensionless width ratio into Stretch"
    )
  )]
  pub const fn new(ratio: f32) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self(ratio))
  }

  #[doc = " Creates a new stretch attribute from the"]
  #[doc = " [usWidthClass](<https://learn.microsoft.com/en-us/typography/opentype/spec/os2#uswidthclass>)"]
  #[doc = " field of the OS/2 table."]
  #[must_use]
  fn from_width_class(width_class: u16) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match width_class {
      0..=1 => Stretch::ULTRA_CONDENSED,
      2 => Stretch::EXTRA_CONDENSED,
      3 => Stretch::CONDENSED,
      4 => Stretch::SEMI_CONDENSED,
      width_class_2 => {
        let Ok(explicit_value) = Self::from_width_class_rest(width_class_2);
        explicit_value
      }
    })
  }

  fn from_width_class_rest(
    width_class: u16,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match width_class {
      5 => Stretch::NORMAL,
      6 => Stretch::SEMI_EXPANDED,
      7 => Stretch::EXPANDED,
      8 => Stretch::EXTRA_EXPANDED,
      _ => Stretch::ULTRA_EXPANDED,
    })
  }

  #[doc = " Returns the stretch attribute as a ratio."]
  #[doc = ""]
  #[doc = " This is a linear scaling factor with 1.0 being \"normal\" width."]
  #[must_use]
  pub const fn ratio(self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.0)
  }

  #[doc = " Returns the stretch attribute as a percentage value."]
  #[doc = ""]
  #[doc = " This is generally the value associated with the `wdth` axis."]
  #[must_use]
  pub fn percentage(self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.0 * 100.0)
  }
}

impl Default for Stretch {
  fn default() -> Self {
    Self::NORMAL
  }
}

#[doc = " Visual style or 'slope' of a font."]
#[doc = ""]
#[doc = " In variable fonts, this can be controlled with the `ital`"]
#[doc = " and `slnt` axes for italic and oblique styles, respectively."]
#[doc = ""]
#[doc = " See <https://fonts.google.com/knowledge/glossary/style>"]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
pub enum Style {
  #[doc = " An upright or \"roman\" style."]
  #[default]
  Normal,
  #[doc = " Generally a slanted style, originally based on semi-cursive forms."]
  #[doc = " This often has a different structure from the normal style."]
  Italic,
  #[doc = " Oblique (or slanted) style with an optional angle in degrees,"]
  #[doc = " counter-clockwise from the vertical."]
  Oblique(Option<f32>),
}

#[doc = " Visual weight class of a font, typically on a scale from 1.0 to 1000.0."]
#[doc = ""]
#[doc = " In variable fonts, this can be controlled with the `wght` axis."]
#[doc = ""]
#[doc = " See <https://fonts.google.com/knowledge/glossary/weight>"]
#[derive(Copy, Clone, PartialEq, PartialOrd, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The OpenType weight axis is a dimensionless class number"
  )
)]
pub struct Weight(f32);

impl Weight {
  #[doc = " Weight value of 100."]
  pub const THIN: Self = Self(100.0);

  #[doc = " Weight value of 200."]
  pub const EXTRA_LIGHT: Self = Self(200.0);

  #[doc = " Weight value of 300."]
  pub const LIGHT: Self = Self(300.0);

  #[doc = " Weight value of 350."]
  pub const SEMI_LIGHT: Self = Self(350.0);

  #[doc = " Weight value of 400."]
  pub const NORMAL: Self = Self(400.0);

  #[doc = " Weight value of 500."]
  pub const MEDIUM: Self = Self(500.0);

  #[doc = " Weight value of 600."]
  pub const SEMI_BOLD: Self = Self(600.0);

  #[doc = " Weight value of 700."]
  pub const BOLD: Self = Self(700.0);

  #[doc = " Weight value of 800."]
  pub const EXTRA_BOLD: Self = Self(800.0);

  #[doc = " Weight value of 900."]
  pub const BLACK: Self = Self(900.0);

  #[doc = " Weight value of 950."]
  pub const EXTRA_BLACK: Self = Self(950.0);
}

impl Weight {
  #[doc = " Creates a new weight attribute with the given value."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "This constructor turns a numeric weight class into Weight"
    )
  )]
  pub const fn new(weight: f32) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self(weight))
  }

  #[doc = " Returns the underlying weight value."]
  #[must_use]
  pub const fn value(self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.0)
  }
}

impl Default for Weight {
  fn default() -> Self {
    Self::NORMAL
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::prelude::*;

  #[test]
  fn missing_os2() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP12_FONT1)?;
    let attrs = font.attributes();
    assert_eq!(attrs.stretch, Stretch::NORMAL);
    assert_eq!(attrs.style, Style::Italic);
    assert_eq!(attrs.weight, Weight::BOLD);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn so_stylish() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP14_FONT1)?;
    let attrs = font.attributes();
    assert_eq!(attrs.stretch, Stretch::SEMI_CONDENSED);
    assert_eq!(attrs.style, Style::Oblique(Some(-14.0)));
    assert_eq!(attrs.weight, Weight::EXTRA_BOLD);
    ::core::result::Result::Ok(())
  }
}
