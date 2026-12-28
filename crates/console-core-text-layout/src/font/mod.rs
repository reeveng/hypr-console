use console_core_bytes::Bytes;
use console_core_font_metrics::console_core_font_reading::ReadError;
#[cfg(feature = "monospace_fallback")]
use console_core_font_metrics::console_core_font_reading::TableProvider;
use console_core_font_metrics::{metrics::Metrics, prelude::*};
use console_core_text_shaping::Shaper;

pub use console_core_font_metrics;

use core::fmt;

use alloc::sync::Arc;
#[cfg(feature = "monospace_fallback")]
use console_core_font_database::Pitch;
use console_core_font_database::Style;

pub mod fallback;
pub use fallback::{Fallback, PlatformFallback};

pub use self::system::*;
mod system;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "these immutable bytes come from the font database and must remain mapped while the borrowed shaper is alive"
  )
)]
enum FontBytes {
  Owned(Bytes),
  Shared(Arc<dyn AsRef<[u8]> + Send + Sync>),
}

impl FontBytes {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "a shaper keeps the database's existing immutable shared backing alive across database eviction and shutdown"
    )
  )]
  fn open(
    source: &console_core_font_database::Source,
  ) -> Result<Option<Self>, console_core_never::Never> {
    Ok(match source {
      console_core_font_database::Source::Binary(bytes)
      | console_core_font_database::Source::SharedFile(_, bytes) => {
        Some(Self::Shared(Arc::clone(bytes)))
      }
      console_core_font_database::Source::File(path) => {
        match console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::read(path),
        ) {
          Ok(bytes) => Some(Self::Owned(Bytes::from(bytes))),
          Err(fault) => {
            console_core_logging::warn!("Cannot read font '{}': {fault}", path.display());
            None
          }
        }
      }
    })
  }

  fn bytes(&self) -> Result<&[u8], console_core_never::Never> {
    Ok(match self {
      Self::Owned(bytes) => bytes.as_ref(),
      Self::Shared(bytes) => bytes.as_ref().as_ref(),
    })
  }
}

#[must_use]
struct OwnedFaceData {
  data: FontBytes,
  shaper_data: console_core_text_shaping::ShaperData,
  shaper_instance: console_core_text_shaping::ShaperInstance,
  metrics: Metrics,
}

mod owned {
  #![cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    allow(
      explicit002_infallible_result,
      reason = "self_cell generates owner accessors whose signatures are fixed by its self-referential storage contract"
    )
  )]

  use super::{OwnedFaceData, Shaper};

  self_cell::self_cell!(
    pub(super) struct OwnedFace {
      owner: OwnedFaceData,

      #[covariant]
      dependent: Shaper,
    }
  );
}

use owned::OwnedFace;

#[cfg(feature = "monospace_fallback")]
pub(crate) fn font_scripts(font: &FontRef<'_>) -> Result<Vec<[u8; 4]>, ReadError> {
  let positioning = font.gpos()?;
  let positioning_scripts = positioning.script_list()?;
  let substitution = font.gsub()?;
  let substitution_scripts = substitution.script_list()?;

  let Ok(positioning_records) = positioning_scripts.script_records();
  let Ok(substitution_records) = substitution_scripts.script_records();
  Ok(
    positioning_records
      .iter()
      .chain(substitution_records.iter())
      .map(|script| {
        let Ok(adapted) = ({
          let Ok(tag) = script.script_tag();
          tag
        })
        .into_bytes();
        adapted
      })
      .collect(),
  )
}

struct FontMonospaceFallback {
  monospace_em_width: Option<f32>,
  scripts: Vec<[u8; 4]>,
  unicode_codepoints: Vec<u32>,
}

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "Italic styling and optional monospace fallback metadata answer independent font properties; either style can have or lack that metadata."
  )
)]
pub struct Font {
  index: u32,
  harfrust: OwnedFace,
  id: console_core_font_database::ID,
  monospace_fallback: Option<FontMonospaceFallback>,
  pub(crate) italic_or_oblique: bool,
}

impl fmt::Debug for Font {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Font")
      .field("id", &self.id)
      .finish_non_exhaustive()
  }
}

impl Font {
  pub const fn id(&self) -> Result<console_core_font_database::ID, console_core_never::Never> {
    Ok(self.id)
  }

  pub fn monospace_em_width(&self) -> Result<Option<f32>, console_core_never::Never> {
    {
      Ok(
        self
          .monospace_fallback
          .as_ref()
          .and_then(|x| x.monospace_em_width),
      )
    }
  }

  pub fn scripts(&self) -> Result<&[[u8; 4]], console_core_never::Never> {
    Ok(self.monospace_fallback.as_ref().map_or(&[], |x| &x.scripts))
  }

  pub fn unicode_codepoints(&self) -> Result<&[u32], console_core_never::Never> {
    {
      Ok(
        self
          .monospace_fallback
          .as_ref()
          .map_or(&[], |x| &x.unicode_codepoints),
      )
    }
  }

  pub fn data(&self) -> Result<&[u8], console_core_never::Never> {
    self.harfrust.borrow_owner().data.bytes()
  }

  pub fn shaper(
    &self,
  ) -> Result<&console_core_text_shaping::Shaper<'_>, console_core_never::Never> {
    Ok(self.harfrust.borrow_dependent())
  }

  pub(crate) fn shaper_instance(
    &self,
  ) -> Result<&console_core_text_shaping::ShaperInstance, console_core_never::Never> {
    Ok(&self.harfrust.borrow_owner().shaper_instance)
  }

  pub fn metrics(&self) -> Result<&Metrics, console_core_never::Never> {
    Ok(&self.harfrust.borrow_owner().metrics)
  }

  pub fn face(&self) -> Result<Option<FontRef<'_>>, console_core_never::Never> {
    let Ok(bytes) = self.data();

    Ok(match FontRef::from_index(bytes, self.index) {
      Ok(face) => Some(face),
      Err(_unread) => None,
    })
  }
}

pub(crate) fn glyph_in(
  charmap: &console_core_font_metrics::charmap::Charmap<'_>,
  letter: char,
) -> Result<u16, console_core_never::Never> {
  Ok(
    match ({
      let Ok(explicit_value) = charmap.map(letter);
      explicit_value
    })
    .map(|glyph| {
      u16::try_from({
        let Ok(adapted) = glyph.to_u32();
        adapted
      })
    }) {
      Some(Ok(glyph)) => glyph,
      Some(Err(_too_many_glyphs)) => 0,
      None => 0,
    },
  )
}

pub(crate) fn advance_in(
  advances: &console_core_font_metrics::metrics::GlyphMetrics<'_>,
  glyph: u16,
) -> Result<f32, console_core_never::Never> {
  Ok({
    let Ok(explicit_value) = advances.advance_width({
      let Ok(converted_glyph) = GlyphId::new(u32::from(glyph));
      converted_glyph
    });

    match explicit_value {
      Some(advance) => advance,
      None => 0.0,
    }
  })
}

pub(crate) fn advances_per_em<'a>(
  face: &FontRef<'a>,
) -> Result<console_core_font_metrics::metrics::GlyphMetrics<'a>, console_core_never::Never> {
  Ok(face.glyph_metrics(
    {
      let Ok(explicit_value) = Size::new(1.0);
      explicit_value
    },
    LocationRef::default(),
  ))
}

impl Font {
  pub fn new(
    db: &console_core_font_database::Database,
    id: console_core_font_database::ID,
    weight: console_core_font_database::Weight,
  ) -> Result<Option<Self>, console_core_never::Never> {
    let Ok(source) = open_font_bytes(db, id);
    let opened = match source {
      Some(bytes) => bytes,
      None => return Ok(None),
    };
    let Ok(parsed) = parse_opened_font(&opened.data, opened.index);
    let font = match parsed {
      Some(face) => face,
      None => return Ok(None),
    };
    let Ok(weight_tag) = Tag::new(b"wght");
    let Ok(location) = font.axes().location([(weight_tag, f32::from(weight.0))]);
    let Ok(size) = Size::unscaled();
    let metrics = font.metrics(size, &location);

    #[cfg(feature = "monospace_fallback")]
    let Ok(monospace_fallback) = monospace_data(
      &font,
      &font.glyph_metrics(size, &location),
      opened.pitch,
      metrics.units_per_em,
    );
    #[cfg(not(feature = "monospace_fallback"))]
    let monospace_fallback = None;

    let Ok(coordinates) = location.coords();
    let coords: Vec<_> = coordinates.iter().copied().collect();

    finish_font(opened, metrics, coords, monospace_fallback)
  }
}

fn finish_font(
  opened: OpenedFont,
  metrics: Metrics,
  coords: Vec<console_core_font_metrics::instance::NormalizedCoord>,
  monospace_fallback: Option<FontMonospaceFallback>,
) -> Result<Option<Font>, console_core_never::Never> {
  let Ok(parsed) = parse_opened_font(&opened.data, opened.index);
  let font = match parsed {
    Some(font) => font,
    None => return Ok(None),
  };
  let Ok(shaper_instance) =
    console_core_text_shaping::ShaperInstance::from_coords(&font, coords.iter().copied());
  let Ok(shaper_data) = console_core_text_shaping::ShaperData::new(&font);
  let source = OwnedFaceData {
    data: opened.data,
    shaper_data,
    shaper_instance,
    metrics,
  };
  let Ok(harfrust) = owned_shaper(source, opened.index);

  match harfrust {
    Some(dep) => {
      let italic_or_oblique = matches!(opened.style, Style::Italic | Style::Oblique);

      Ok(Some(Font {
        id: opened.id,
        monospace_fallback,
        index: opened.index,
        harfrust: dep,
        italic_or_oblique,
      }))
    }
    None => Ok(None),
  }
}

struct OpenedFont {
  id: console_core_font_database::ID,
  index: u32,
  #[cfg(feature = "monospace_fallback")]
  pitch: console_core_font_database::Pitch,
  style: Style,
  data: FontBytes,
}

fn open_font_bytes(
  db: &console_core_font_database::Database,
  id: console_core_font_database::ID,
) -> Result<Option<OpenedFont>, console_core_never::Never> {
  let Ok(face) = db.face(id);
  let info = match face {
    Some(info) => info,
    None => return Ok(None),
  };
  let Ok(opened) = FontBytes::open(&info.source);

  Ok(match opened {
    Some(data) => Some(OpenedFont {
      id: info.id,
      index: info.index,
      #[cfg(feature = "monospace_fallback")]
      pitch: info.pitch,
      style: info.style,
      data,
    }),
    None => None,
  })
}

fn parse_opened_font(
  data: &FontBytes,
  index: u32,
) -> Result<Option<FontRef<'_>>, console_core_never::Never> {
  let Ok(bytes) = data.bytes();

  Ok(match FontRef::from_index(bytes, index) {
    Ok(font) => Some(font),
    Err(fault) => {
      console_core_logging::debug!("Font metadata unavailable: {fault:?}");
      None
    }
  })
}

fn owned_shaper(
  source: OwnedFaceData,
  index: u32,
) -> Result<Option<OwnedFace>, console_core_never::Never> {
  Ok(
    match OwnedFace::try_new(source, move |owner| build_owned_shaper(owner, index)) {
      Ok(dep) => Some(dep),
      Err(fault) => {
        console_core_logging::debug!("Font metadata unavailable: {fault:?}");
        None
      }
    },
  )
}

fn build_owned_shaper(owner: &OwnedFaceData, index: u32) -> Result<Shaper<'_>, ReadError> {
  let Ok(font_bytes) = owner.data.bytes();
  let parsed = FontRef::from_index(font_bytes, index)?;
  let Ok(shaper_builder) = owner.shaper_data.shaper(&parsed);
  let Ok(instanced_builder) = shaper_builder.instance(Some(&owner.shaper_instance));
  let Ok(shaper) = instanced_builder.build();

  Ok(shaper)
}

#[cfg(feature = "monospace_fallback")]
fn monospace_data(
  font: &FontRef<'_>,
  glyph_metrics: &console_core_font_metrics::metrics::GlyphMetrics<'_>,
  pitch: Pitch,
  units_per_em: u16,
) -> Result<Option<FontMonospaceFallback>, console_core_never::Never> {
  let charmap = font.charmap();
  let width = match pitch {
    Pitch::Fixed => {
      let Ok(space) = charmap.map(' ');
      let advance = space.and_then(|glyph| {
        let Ok(value) = glyph_metrics.advance_width(glyph);
        value
      });

      match advance {
        Some(value) => Some(value / f32::from(units_per_em)),
        None => return Ok(None),
      }
    }
    Pitch::Proportional => None,
  };

  finish_monospace_fallback(font, &charmap, width)
}

#[cfg(feature = "monospace_fallback")]
fn finish_monospace_fallback(
  font: &FontRef<'_>,
  charmap: &console_core_font_metrics::charmap::Charmap<'_>,
  monospace_em_width: Option<f32>,
) -> Result<Option<FontMonospaceFallback>, console_core_never::Never> {
  let scripts = match font_scripts(font) {
    Ok(scripts) => scripts,
    Err(fault) => {
      console_core_logging::debug!("Font has no usable fallback script tables: {fault:?}");
      return Ok(None);
    }
  };
  let mut unicode_codepoints: Vec<_> = ({
    let Ok(explicit_value) = charmap.mappings();
    explicit_value
  })
  .map(|(codepoint, _)| codepoint)
  .collect();
  unicode_codepoints.shrink_to_fit();

  Ok(Some(FontMonospaceFallback {
    monospace_em_width,
    scripts,
    unicode_codepoints,
  }))
}

#[cfg(test)]
mod test {
  #[test]
  fn font_bytes_survive_database_drop() -> Result<(), std::io::Error> {
    let mut database = {
      let Ok(adapted) = console_core_font_database::Database::new();
      adapted
    };

    console_core_font_database::LocalFontSources::run(database.load_font_file(concat!(
      env!("CARGO_MANIFEST_DIR"),
      "/fonts/Inter-Regular.ttf"
    )))?;

    let face = ({
      let Ok(adapted) = (database).faces();
      adapted
    })
    .next()
    .ok_or_else(|| std::io::Error::other("fixture has no font face"))?;
    let Ok(font) = super::Font::new(
      &database,
      face.id,
      console_core_font_database::Weight::NORMAL,
    );
    let loaded = font.ok_or_else(|| std::io::Error::other("fixture cannot be shaped"))?;

    drop(database);

    let Ok(bytes) = loaded.data();
    let _parsed = console_core_font_metrics::FontRef::from_index(bytes, 0)
      .map_err(|error| std::io::Error::other(format!("Owned font is invalid: {error:?}")))?;

    assert!(
      !bytes.is_empty(),
      "font owns its bytes independently of the database"
    );

    Ok(())
  }
}
