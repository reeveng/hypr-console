use std::sync::Arc;

use console_core_computer_concepts::Equality;
use console_core_font_database::{Database, ID};
use console_core_scalable_vector_graphics_values::FontFamily;

use self::layout::DatabaseExt;
use crate::{Cache, Font, FontStyle, Text};

pub(crate) mod flatten;
pub(crate) mod transform;

mod colr;

pub mod layout;

pub(crate) const OPSZ: console_core_font_metrics::Tag = {
  let Ok(explicit_value) = console_core_font_metrics::Tag::from_be_bytes(*b"opsz");
  explicit_value
};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GlyphId(pub u32);

impl From<GlyphId> for console_core_font_metrics::console_core_font_reading::types::GlyphId {
  fn from(value: GlyphId) -> Self {
    let Ok(glyph_id) = Self::new(value.0);

    glyph_id
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The public callback can extend its private copy of the immutable font catalogue before selecting a face"
  )
)]
pub type FontSelectionFn<'a> =
  Box<dyn Fn(&Font, &mut Arc<Database>) -> Option<ID> + Send + Sync + 'a>;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The public fallback callback can extend its private copy of the immutable font catalogue before selecting a face"
  )
)]
pub type FallbackSelectionFn<'a> =
  Box<dyn Fn(char, &[ID], &mut Arc<Database>) -> Option<ID> + Send + Sync + 'a>;

pub struct FontResolver<'a> {
  pub select_font: FontSelectionFn<'a>,

  pub select_fallback: FallbackSelectionFn<'a>,
}

impl Default for FontResolver<'_> {
  fn default() -> Self {
    FontResolver {
      select_font: FontResolver::default_font_selector(),
      select_fallback: FontResolver::default_fallback_selector(),
    }
  }
}

impl FontResolver<'_> {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "The public resolver factory returns a ready-to-install font selection callback"
    )
  )]
  pub fn default_font_selector() -> FontSelectionFn<'static> {
    Box::new(move |font, console_core_font_database| {
      let Ok(id) = select_default_font(font, console_core_font_database);

      id.or_else(|| {
        console_core_logging::warn!(
          "No match for '{}' font-family.",
          font
            .families
            .iter()
            .map(|f| f.to_string())
            .collect::<Vec<_>>()
            .join(", ")
        );

        None
      })
    })
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "The public resolver factory returns a ready-to-install fallback callback"
    )
  )]
  pub fn default_fallback_selector() -> FallbackSelectionFn<'static> {
    Box::new(|c, exclude_fonts, console_core_font_database| {
      let Ok(chosen) = fallback_face(c, exclude_fonts, console_core_font_database);

      chosen
    })
  }
}

fn select_default_font(
  font: &Font,
  database: &Database,
) -> core::result::Result<Option<ID>, console_core_never::Never> {
  let mut name_list = Vec::new();

  for family in &font.families {
    let Ok(mapped) = database_family(family);
    name_list.push(mapped);
  }

  name_list.push(console_core_font_database::Family::Serif);
  let stretch = console_core_font_database::Stretch::from(font.stretch);
  let Ok(style) = database_style(font.style);
  let query = console_core_font_database::Query {
    families: &name_list,
    weight: console_core_font_database::Weight(font.weight),
    stretch,
    style,
  };

  database.query(&query)
}

fn database_family(
  family: &FontFamily,
) -> core::result::Result<console_core_font_database::Family<'_>, console_core_never::Never> {
  Ok(match family {
    FontFamily::Serif => console_core_font_database::Family::Serif,
    FontFamily::SansSerif => console_core_font_database::Family::SansSerif,
    FontFamily::Cursive => console_core_font_database::Family::Cursive,
    FontFamily::Fantasy => console_core_font_database::Family::Fantasy,
    FontFamily::Monospace | FontFamily::Named(_) => {
      let Ok(mapped) = database_family_tail(family);

      mapped
    }
  })
}

fn database_family_tail(
  family: &FontFamily,
) -> core::result::Result<console_core_font_database::Family<'_>, console_core_never::Never> {
  Ok(match family {
    FontFamily::Monospace => console_core_font_database::Family::Monospace,
    FontFamily::Named(name) => console_core_font_database::Family::Name(name),
    FontFamily::Serif | FontFamily::SansSerif | FontFamily::Cursive | FontFamily::Fantasy => {
      let Ok(mapped) = database_family_known(family);

      mapped
    }
  })
}

fn database_family_known(
  family: &FontFamily,
) -> core::result::Result<console_core_font_database::Family<'_>, console_core_never::Never> {
  use crate::Presence;

  match Presence::from(matches!(family, FontFamily::Serif)) {
    Presence::Present => Ok(console_core_font_database::Family::Serif),
    Presence::Absent => database_family_sans(family),
  }
}

fn database_family_sans(
  family: &FontFamily,
) -> core::result::Result<console_core_font_database::Family<'_>, console_core_never::Never> {
  use crate::Presence;

  match Presence::from(matches!(family, FontFamily::SansSerif)) {
    Presence::Present => Ok(console_core_font_database::Family::SansSerif),
    Presence::Absent => database_family_cursive(family),
  }
}

fn database_family_cursive(
  family: &FontFamily,
) -> core::result::Result<console_core_font_database::Family<'_>, console_core_never::Never> {
  use crate::Presence;

  match Presence::from(matches!(family, FontFamily::Cursive)) {
    Presence::Present => Ok(console_core_font_database::Family::Cursive),
    Presence::Absent => Ok(console_core_font_database::Family::Fantasy),
  }
}

fn database_style(
  style: FontStyle,
) -> core::result::Result<console_core_font_database::Style, console_core_never::Never> {
  Ok(match style {
    FontStyle::Normal => console_core_font_database::Style::Normal,
    FontStyle::Italic => console_core_font_database::Style::Italic,
    FontStyle::Oblique => console_core_font_database::Style::Oblique,
  })
}

struct FallbackBase<'a> {
  style: console_core_font_database::Style,
  weight: console_core_font_database::Weight,
  stretch: console_core_font_database::Stretch,
  excluded: std::collections::HashSet<ID>,
  base_family: Option<&'a (String, console_core_font_database::Language)>,
}

fn fallback_face(
  character: char,
  exclude_fonts: &[ID],
  database: &Database,
) -> core::result::Result<Option<ID>, console_core_never::Never> {
  let base = match fallback_base(exclude_fonts, database) {
    Ok(None) => return Ok(None),
    Ok(Some(base)) => base,
  };
  let Ok(faces) = database.faces();

  for face in faces {
    let Ok(chosen) = consider_fallback(character, &base, face, database);

    match chosen {
      Some(id) => return Ok(Some(id)),
      None => {}
    }
  }

  Ok(None)
}

fn fallback_base<'a>(
  exclude_fonts: &[ID],
  database: &'a Database,
) -> core::result::Result<Option<FallbackBase<'a>>, console_core_never::Never> {
  let base_font_id = match exclude_fonts.first().copied() {
    Some(id) => id,
    None => return Ok(None),
  };
  let Ok(base_face_lookup) = database.face(base_font_id);
  let base_face = match base_face_lookup {
    Some(face) => face,
    None => return Ok(None),
  };
  let excluded = exclude_fonts.iter().copied().collect();
  let english = console_core_font_database::Language::English_UnitedStates;
  let base_family = base_face
    .families
    .iter()
    .find(|family| family.1 == english)
    .or_else(|| base_face.families.first());

  Ok(Some(FallbackBase {
    style: base_face.style,
    weight: base_face.weight,
    stretch: base_face.stretch,
    excluded,
    base_family,
  }))
}

fn consider_fallback(
  character: char,
  base: &FallbackBase,
  face: &console_core_font_database::FaceInfo,
  database: &Database,
) -> core::result::Result<Option<ID>, console_core_never::Never> {
  base.excluded.get(&face.id).map_or_else(
    || matching_fallback(character, base, face, database),
    |_| Ok(None),
  )
}

fn matching_fallback(
  character: char,
  base: &FallbackBase,
  face: &console_core_font_database::FaceInfo,
  database: &Database,
) -> core::result::Result<Option<ID>, console_core_never::Never> {
  match (
    Equality::from(base.style == face.style),
    Equality::from(base.weight == face.weight),
    Equality::from(base.stretch == face.stretch),
  ) {
    (Equality::Unequal, Equality::Unequal, Equality::Unequal) => Ok(None),
    (_, _, _) => covered_fallback(character, base, face, database),
  }
}

fn covered_fallback(
  character: char,
  base: &FallbackBase,
  face: &console_core_font_database::FaceInfo,
  database: &Database,
) -> core::result::Result<Option<ID>, console_core_never::Never> {
  match database.glyph_coverage(face.id, character) {
    crate::Presence::Absent => Ok(None),
    crate::Presence::Present => {
      let Ok(()) = note_fallback(base.base_family, face);

      Ok(Some(face.id))
    }
  }
}

fn note_fallback(
  base_family: Option<&(String, console_core_font_database::Language)>,
  face: &console_core_font_database::FaceInfo,
) -> Result<(), console_core_never::Never> {
  let english = console_core_font_database::Language::English_UnitedStates;

  match base_family {
    Some(previous_family) => {
      let mut new_family = previous_family;
      let mut found = Equality::Unequal;

      for family in &face.families {
        match (found, Equality::from(family.1 == english)) {
          (Equality::Unequal, Equality::Equal) => {
            new_family = family;
            found = Equality::Equal;
          }
          (Equality::Equal, _) | (Equality::Unequal, Equality::Unequal) => {}
        }
      }

      console_core_logging::warn!("Fallback from {} to {}.", previous_family.0, new_family.0);
    }
    None => {}
  }

  Ok(())
}

impl std::fmt::Debug for FontResolver<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("FontResolver { .. }")
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Flattened color glyph documents enter the same SVG document depth limit"
  )
)]
pub(crate) fn convert(
  text: &mut Text,
  resolver: &FontResolver,
  cache: &mut Cache,
) -> Result<Option<()>, console_core_never::Never> {
  let Ok(layout) = layout::layout_text(text, resolver, &mut cache.console_core_font_database);

  match layout {
    Some(layout_2) => store_layouted_text(text, layout_2, cache),
    None => Ok(None),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Flattened color glyphs that contain SVG enter the document depth guard before converting their own text"
  )
)]
fn store_layouted_text(
  text: &mut Text,
  layout: (Vec<layout::Span>, crate::NonZeroRect),
  cache: &mut Cache,
) -> core::result::Result<Option<()>, console_core_never::Never> {
  let (text_fragments, bbox) = layout;
  text.layouted = text_fragments;
  let Ok(rect) = bbox.to_rect();
  text.bounding_box = rect;
  let Ok(transform) = bbox.transform(text.abs_transform);
  let absolute = match transform {
    Some(bounds) => bounds,
    None => return Ok(None),
  };
  let Ok(absolute_box) = absolute.to_rect();
  text.abs_bounding_box = absolute_box;

  store_flattened_text(text, cache)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Flattened color glyphs that contain SVG enter the document depth guard before converting their own text"
  )
)]
fn store_flattened_text(
  text: &mut Text,
  cache: &mut Cache,
) -> core::result::Result<Option<()>, console_core_never::Never> {
  let Ok(flattened) = flatten::flatten(text, cache);
  let (group, stroke_bbox) = match flattened {
    Some(group) => group,
    None => return Ok(None),
  };
  *text.flattened = group;
  let Ok(stroke_box) = stroke_bbox.to_rect();
  text.stroke_bounding_box = stroke_box;
  let Ok(stroke_transform) = stroke_bbox.transform(text.abs_transform);
  let absolute_stroke = match stroke_transform {
    Some(bounds) => bounds,
    None => return Ok(None),
  };
  let Ok(stroke_bounds) = absolute_stroke.to_rect();
  text.abs_stroke_bounding_box = stroke_bounds;

  Ok(Some(()))
}
