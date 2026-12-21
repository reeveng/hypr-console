use crate::{GlyphNames, color::ColorPalettes};

use super::{
  FontRef,
  attribute::Attributes,
  charmap::Charmap,
  color::ColorGlyphCollection,
  instance::{LocationRef, Size},
  metrics::{GlyphMetrics, Metrics},
  outline::OutlineGlyphCollection,
  string::{LocalizedStrings, NameId},
  variation::{AxisCollection, NamedInstanceCollection},
};
use crate::bitmap::BitmapStrikes;

#[doc = " Interface for types that can provide font metadata."]
pub trait MetadataProvider<'a>: Sized {
  #[doc = " Returns the primary attributes for font classification-- stretch,"]
  #[doc = " style and weight."]
  fn attributes(&self) -> Attributes;

  #[doc = " Returns the collection of variation axes."]
  fn axes(&self) -> AxisCollection<'a>;

  #[doc = " Returns the collection of named variation instances."]
  fn named_instances(&self) -> NamedInstanceCollection<'a>;

  #[doc = " Returns an iterator over the collection of localized strings for the"]
  #[doc = " given informational string identifier."]
  fn localized_strings(&self, id: NameId) -> LocalizedStrings<'a>;

  #[doc = " Returns the mapping from glyph identifiers to names."]
  fn glyph_names(&self) -> GlyphNames<'a>;

  #[doc = " Returns the global font metrics for the specified size and location in"]
  #[doc = " normalized variation space."]
  fn metrics(&self, size: Size, location: impl Into<LocationRef<'a>>) -> Metrics;

  #[doc = " Returns the glyph specific metrics for the specified size and location"]
  #[doc = " in normalized variation space."]
  fn glyph_metrics(&self, size: Size, location: impl Into<LocationRef<'a>>) -> GlyphMetrics<'a>;

  #[doc = " Returns the character to nominal glyph identifier mapping."]
  fn charmap(&self) -> Charmap<'a>;

  #[doc = " Returns the collection of scalable glyph outlines."]
  #[doc = ""]
  #[doc = " If the font contains multiple outline sources, this method prioritizes"]
  #[doc = " `glyf`, `CFF2` and `CFF` in that order. To select a specific outline"]
  #[doc = " source, use the [`OutlineGlyphCollection::with_format`] method."]
  fn outline_glyphs(&self) -> OutlineGlyphCollection<'a>;

  #[doc = " Returns a collection of paintable color glyphs."]
  fn color_glyphs(&self) -> ColorGlyphCollection<'a>;

  #[doc = " Returns a collection of color palettes for color glyphs."]
  fn color_palettes(&self) -> ColorPalettes<'a>;

  #[doc = " Returns a collection of bitmap strikes."]
  fn bitmap_strikes(&self) -> BitmapStrikes<'a>;
}

impl<'a> MetadataProvider<'a> for FontRef<'a> {
  #[doc = " Returns the primary attributes for font classification-- stretch,"]
  #[doc = " style and weight."]
  fn attributes(&self) -> Attributes {
    let Ok(explicit_value) = Attributes::new(self);
    explicit_value
  }

  #[doc = " Returns the collection of variation axes."]
  fn axes(&self) -> AxisCollection<'a> {
    let Ok(explicit_value) = AxisCollection::new(self);
    explicit_value
  }

  #[doc = " Returns the collection of named variation instances."]
  fn named_instances(&self) -> NamedInstanceCollection<'a> {
    let Ok(explicit_value) = NamedInstanceCollection::new(self);
    explicit_value
  }

  #[doc = " Returns an iterator over the collection of localized strings for the"]
  #[doc = " given informational string identifier."]
  fn localized_strings(&self, id: NameId) -> LocalizedStrings<'a> {
    let Ok(explicit_value) = LocalizedStrings::new(self, id);
    explicit_value
  }

  #[doc = " Returns the mapping from glyph identifiers to names."]
  fn glyph_names(&self) -> GlyphNames<'a> {
    let Ok(explicit_value) = GlyphNames::new(self);
    explicit_value
  }

  #[doc = " Returns the global font metrics for the specified size and location in"]
  #[doc = " normalized variation space."]
  fn metrics(&self, size: Size, location: impl Into<LocationRef<'a>>) -> Metrics {
    let Ok(explicit_value) = Metrics::new(self, size, location);
    explicit_value
  }

  #[doc = " Returns the glyph specific metrics for the specified size and location"]
  #[doc = " in normalized variation space."]
  fn glyph_metrics(&self, size: Size, location: impl Into<LocationRef<'a>>) -> GlyphMetrics<'a> {
    let Ok(explicit_value) = GlyphMetrics::new(self, size, location);
    explicit_value
  }

  #[doc = " Returns the character to nominal glyph identifier mapping."]
  fn charmap(&self) -> Charmap<'a> {
    let Ok(explicit_value) = Charmap::new(self);
    explicit_value
  }

  #[doc = " Returns the collection of scalable glyph outlines."]
  #[doc = ""]
  #[doc = " If the font contains multiple outline sources, this method prioritizes"]
  #[doc = " `glyf`, `CFF2` and `CFF` in that order. To select a specific outline"]
  #[doc = " source, use the [`OutlineGlyphCollection::with_format`] method."]
  fn outline_glyphs(&self) -> OutlineGlyphCollection<'a> {
    let Ok(explicit_value) = OutlineGlyphCollection::new(self);
    explicit_value
  }

  fn color_glyphs(&self) -> ColorGlyphCollection<'a> {
    let Ok(explicit_value) = ColorGlyphCollection::new(self);
    explicit_value
  }

  #[doc = " Returns a collection of color palettes for color glyphs."]
  fn color_palettes(&self) -> ColorPalettes<'a> {
    let Ok(explicit_value) = ColorPalettes::new(self);
    explicit_value
  }

  #[doc = " Returns a collection of bitmap strikes."]
  fn bitmap_strikes(&self) -> BitmapStrikes<'a> {
    let Ok(explicit_value) = BitmapStrikes::new(self);
    explicit_value
  }
}
