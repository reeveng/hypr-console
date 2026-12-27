//! Helper for loading (possibly variable) horizontal glyph metrics.

use console_core_font_reading::{
  FontRef, TableProvider,
  tables::{hmtx::Hmtx, hvar::Hvar},
  types::{F2Dot14, GlyphId},
};

#[doc = " Access to horizontal glyph metrics."]
#[derive(Clone)]
pub(crate) struct GlyphHMetrics<'a> {
  pub hmtx: Hmtx<'a>,
  pub hvar: Option<Hvar<'a>>,
}

impl<'a> GlyphHMetrics<'a> {
  #[must_use]
  pub fn new(
    font: &FontRef<'a>,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let hmtx = match match font.hmtx() {
      ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Self::new_with_hmtx(font, hmtx)
  }

  fn new_with_hmtx(
    font: &FontRef<'a>,
    hmtx: Hmtx<'a>,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let hvar = match font.hvar() {
      ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
    };

    Ok(Some(Self { hmtx, hvar }))
  }

  #[doc = " Returns the advance width (in font units) for the given glyph and"]
  #[doc = " the location in variation space represented by the set of normalized"]
  #[doc = " coordinates in 2.14 fixed point."]
  #[must_use]
  pub fn advance_width(
    &self,
    gid: GlyphId,
    coords: &'a [F2Dot14],
  ) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(advance) = console_core_number_conversion::wrapped::<_, i32>(
      match match self.hmtx.advance(gid) {
        Ok(value) => value,
        Err(_missing_glyph_metric) => Default::default(),
      } {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      },
    );

    let Ok(advance_2) = self.advance_width_delta(gid, coords, advance);

    Ok(advance_2)
  }

  fn advance_width_delta(
    &self,
    gid: GlyphId,
    coords: &'a [F2Dot14],
    advance: i32,
  ) -> core::result::Result<i32, console_core_never::Never> {
    match (coords.is_empty(), &self.hvar) {
      (false, Some(hvar)) => {
        let amount = match hvar.advance_width_delta(gid, coords).map(|delta| {
          let Ok(value) = delta.to_i32();
          value
        }) {
          Ok(value) => value,
          Err(_missing_variation_delta) => 0,
        };

        Ok(i32::wrapping_add(advance, amount))
      }
      _ => Ok(advance),
    }
  }

  #[doc = " Returns the left side bearing (in font units) for the given glyph and"]
  #[doc = " the location in variation space represented by the set of normalized"]
  #[doc = " coordinates in 2.14 fixed point.    "]
  #[must_use]
  pub fn lsb(
    &self,
    gid: GlyphId,
    coords: &'a [F2Dot14],
  ) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(lsb) = console_core_number_conversion::wrapped::<_, i32>(
      match match self.hmtx.side_bearing(gid) {
        Ok(value) => value,
        Err(_missing_glyph_metric) => Default::default(),
      } {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      },
    );

    let Ok(lsb_2) = self.lsb_delta(gid, coords, lsb);

    Ok(lsb_2)
  }

  fn lsb_delta(
    &self,
    gid: GlyphId,
    coords: &'a [F2Dot14],
    lsb: i32,
  ) -> core::result::Result<i32, console_core_never::Never> {
    match (coords.is_empty(), &self.hvar) {
      (false, Some(hvar)) => {
        let amount = match hvar.lsb_delta(gid, coords).map(|delta| {
          let Ok(value) = delta.to_i32();
          value
        }) {
          Ok(value) => value,
          Err(_missing_variation_delta) => 0,
        };

        Ok(i32::wrapping_add(lsb, amount))
      }
      _ => Ok(lsb),
    }
  }
}
