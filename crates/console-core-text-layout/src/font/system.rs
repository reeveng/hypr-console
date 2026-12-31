//! Platform fonts and their caches. `with_prepared_platform_fonts` gives a
//! drawing thread the same discovered faces and prepared matches.

use crate::{Attrs, Font, FontMatchAttrs, HashMap, ShapeBuffer};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_font_database::{FaceInfo, Pitch, Query, Style};
use console_core_iteration::reject::*;
pub use console_core_localization::Effect;
use console_core_localization::{LocalLocale, locale};
use core::fmt;
use core::ops::{Deref, DerefMut};
use std::collections::hash_map::Entry;

pub use console_core_font_database;
pub use console_core_text_shaping;

use super::fallback::{Fallback, Fallbacks, MonospaceFallbackInfo, PlatformFallback};

pub trait FontEnvironment {
  type Sources: console_core_font_database::FontSources;

  fn locale(&mut self) -> Result<String, console_core_never::Never>;

  fn sources(&mut self) -> &mut Self::Sources;
}

pub struct LocalFontEnvironment(console_core_font_database::LocalFontSources);

impl fmt::Debug for LocalFontEnvironment {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str("LocalFontEnvironment")
  }
}

impl LocalFontEnvironment {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(console_core_font_database::LocalFontSources::default()))
  }
}

impl FontEnvironment for LocalFontEnvironment {
  type Sources = console_core_font_database::LocalFontSources;

  fn locale(&mut self) -> Result<String, console_core_never::Never> {
    LocalLocale::run(locale())
  }

  fn sources(&mut self) -> &mut Self::Sources {
    &mut self.0
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "Emoji classification and variable weight coverage are independent sorting criteria; all four combinations occur for fonts."
  )
)]
pub struct FontMatchKey {
  pub(crate) not_emoji: bool,
  pub(crate) font_weight_diff: u16,
  pub(crate) font_stretch_diff: u16,
  pub(crate) font_style_diff: u8,
  pub(crate) font_weight: u16,
  pub(crate) font_stretch: u16,
  pub(crate) id: console_core_font_database::ID,
  pub(crate) variable_weight_match: bool,
}

impl FontMatchKey {
  fn new(attrs: &Attrs, face: &FaceInfo) -> Result<FontMatchKey, console_core_never::Never> {
    {
      let not_emoji = !face.post_script_name.contains("Emoji");
      let font_weight_diff = attrs.weight.0.abs_diff(face.weight.0);

      let variable_weight_match = match (font_weight_diff, &face.variable_weight) {
        (0, _) | (_, None) => false,
        (_, Some(axis)) => axis.contains(&f32::from(attrs.weight.0)),
      };
      let font_weight = face.weight.0;
      let font_stretch_diff = ({
        let Ok(adapted) = attrs.stretch.to_number();
        adapted
      })
      .abs_diff({
        let Ok(adapted) = face.stretch.to_number();
        adapted
      });
      let font_stretch = {
        let Ok(adapted) = face.stretch.to_number();
        adapted
      };
      let font_style_diff = match (attrs.style, face.style) {
        (Style::Normal, Style::Normal)
        | (Style::Italic, Style::Italic)
        | (Style::Oblique, Style::Oblique) => 0,
        (Style::Italic, Style::Oblique) | (Style::Oblique, Style::Italic) => 1,
        (Style::Normal, Style::Italic)
        | (Style::Normal, Style::Oblique)
        | (Style::Italic, Style::Normal)
        | (Style::Oblique, Style::Normal) => 2,
      };
      let id = face.id;
      Ok(FontMatchKey {
        not_emoji,
        font_weight_diff,
        font_stretch_diff,
        font_style_diff,
        font_weight,
        font_stretch: (font_stretch),
        id,
        variable_weight_match,
      })
    }
  }
}

fn match_candidates(
  attrs: &Attrs<'_>,
  db: &console_core_font_database::Database,
) -> Result<Vec<FontMatchKey>, console_core_never::Never> {
  let Ok(faces) = db.faces();
  let mut candidates: Vec<_> = faces
    .map(|face| {
      let Ok(key) = FontMatchKey::new(attrs, face);
      key
    })
    .collect();
  let query = Query {
    families: &[attrs.family],
    weight: attrs.weight,
    stretch: attrs.stretch,
    style: attrs.style,
  };
  let Ok(default) = db.query(&query);

  match default.reject(|id| candidates.iter().any(|key| key.id == *id)) {
    Some(id) => {
      let Ok(face) = db.face(id);

      match face {
        Some(face_2) => {
          let Ok(key) = FontMatchKey::new(attrs, face_2);
          candidates.push(key);
        }
        None => console_core_logging::error!("Font database returned an unavailable face {id:?}"),
      }
    }
    None => {}
  }

  candidates.sort_by_key(|key| (Some(key.id) != default, *key));

  Ok(candidates)
}

struct FontCachedCodepointSupportInfo {
  supported: BTreeSet<u32>,
  not_supported: BTreeSet<u32>,
}

impl FontCachedCodepointSupportInfo {
  const SUPPORTED_MAX_SZ: u32 = 512;
  const NOT_SUPPORTED_MAX_SZ: u32 = 1024;

  fn new() -> Result<Self, console_core_never::Never> {
    Ok(Self {
      supported: BTreeSet::new(),
      not_supported: BTreeSet::new(),
    })
  }

  fn has_codepoint(
    &mut self,
    font_codepoints: &[u32],
    codepoint: u32,
  ) -> Result<crate::Presence, console_core_never::Never> {
    match (
      self.supported.contains(&codepoint),
      self.not_supported.contains(&codepoint),
    ) {
      (true, _) => return Ok(crate::Presence::Present),
      (false, true) => return Ok(crate::Presence::Absent),
      (false, false) => {}
    }

    Ok(
      match crate::Presence::from(font_codepoints.contains(&codepoint)) {
        crate::Presence::Present => {
          let Ok(()) =
            remember_codepoint::<{ Self::SUPPORTED_MAX_SZ }>(&mut self.supported, codepoint);
          crate::Presence::Present
        }
        crate::Presence::Absent => {
          let Ok(()) = remember_codepoint::<{ Self::NOT_SUPPORTED_MAX_SZ }>(
            &mut self.not_supported,
            codepoint,
          );
          crate::Presence::Absent
        }
      },
    )
  }
}

fn remember_codepoint<const LIMIT: u32>(
  remembered: &mut BTreeSet<u32>,
  codepoint: u32,
) -> Result<(), console_core_never::Never> {
  remembered.insert(codepoint);
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(remembered.len());

  match ::core::cmp::PartialOrd::partial_cmp(&(length), &(LIMIT)) {
    Some(::core::cmp::Ordering::Greater) => {
      let _largest = remembered.pop_last();
    }
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the immutable cached fonts and candidate lists remain borrowed by shaping while the font system mutates its other caches"
  )
)]
pub struct FontSystem {
  locale: String,

  db: console_core_font_database::Database,

  font_cache: HashMap<
    (
      console_core_font_database::ID,
      console_core_font_database::Weight,
    ),
    Option<Arc<Font>>,
  >,

  monospace_font_ids: Vec<console_core_font_database::ID>,

  per_script_monospace_font_ids: HashMap<[u8; 4], Vec<console_core_font_database::ID>>,

  font_codepoint_support_info_cache:
    HashMap<console_core_font_database::ID, FontCachedCodepointSupportInfo>,

  font_matches_cache: HashMap<FontMatchAttrs, Arc<Vec<FontMatchKey>>>,

  pub(crate) shape_buffer: ShapeBuffer,
  pub(crate) words: Option<crate::words::Words>,

  pub(crate) monospace_fallbacks_buffer: BTreeSet<MonospaceFallbackInfo>,

  #[cfg(feature = "shape-run-cache")]
  pub shape_run_cache: crate::ShapeRunCache,

  pub(crate) dyn_fallback: Box<dyn Fallback>,

  pub(crate) fallbacks: Fallbacks,
}

impl fmt::Debug for FontSystem {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("FontSystem")
      .field("locale", &self.locale)
      .field("db", &self.db)
      .finish_non_exhaustive()
  }
}

impl FontSystem {
  const FONT_MATCHES_CACHE_SIZE_LIMIT: u32 = 256;

  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: FontEnvironment>()
  -> impl Effect<Self, console_core_never::Never, Dependency> {
    Self::new_with_fonts(core::iter::empty())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn new_with_fonts<Dependency: FontEnvironment>(
    fonts: impl IntoIterator<Item = console_core_font_database::Source>,
  ) -> impl Effect<Self, console_core_never::Never, Dependency> {
    move |environment: &mut Dependency| Self::discover_with(fonts, environment)
  }

  fn discover_with(
    fonts: impl IntoIterator<Item = console_core_font_database::Source>,
    environment: &mut impl FontEnvironment,
  ) -> Result<Self, console_core_never::Never> {
    {
      let Ok(locale) = environment.locale();
      console_core_logging::debug!("Locale: {locale}");

      let mut db = {
        let Ok(adapted) = console_core_font_database::Database::new();
        adapted
      };

      match Self::load_fonts(&mut db, fonts.into_iter(), environment.sources()) {
        Ok(value) => value,
      };

      ({
        let Ok(adapted) = (db).set_monospace_family("Noto Sans Mono");
        adapted
      });
      ({
        let Ok(adapted) = (db).set_sans_serif_family("Open Sans");
        adapted
      });
      ({
        let Ok(adapted) = (db).set_serif_family("DejaVu Serif");
        adapted
      });

      Ok(
        match Self::new_with_locale_and_db_and_fallback(locale, db, PlatformFallback) {
          Ok(value) => value,
        },
      )
    }
  }

  #[cfg(feature = "monospace_fallback")]
  fn scripts_by_monospace_font(
    db: &console_core_font_database::Database,
    monospace_font_ids: &[console_core_font_database::ID],
  ) -> Result<HashMap<[u8; 4], Vec<console_core_font_database::ID>>, console_core_never::Never>
  {
    let mut by_script: HashMap<[u8; 4], BTreeSet<console_core_font_database::ID>> =
      HashMap::default();

    for &id in monospace_font_ids {
      let Ok(()) = record_monospace_scripts(db, id, &mut by_script);
    }

    let sorted = by_script
      .into_iter()
      .map(|(tag, ids)| (tag, Vec::from_iter(ids)))
      .collect();
    Ok(sorted)
  }
}

#[cfg(feature = "monospace_fallback")]
fn record_monospace_scripts(
  db: &console_core_font_database::Database,
  id: console_core_font_database::ID,
  by_script: &mut HashMap<[u8; 4], BTreeSet<console_core_font_database::ID>>,
) -> Result<(), console_core_never::Never> {
  let face_scripts = {
    let Ok(adapted) = db.with_face_data(id, |font_data, face_index| {
      let face = console_core_font_metrics::FontRef::from_index(font_data, face_index)?;

      super::font_scripts(&face)
    });
    adapted
  };

  match face_scripts {
    Some(Ok(scripts)) => insert_monospace_scripts(by_script, id, scripts),
    Some(Err(error)) => {
      console_core_logging::debug!("Font has no usable monospace script tables: {error:?}");

      Ok(())
    }
    None => {
      console_core_logging::warn!("Monospace font {id:?} is unavailable");

      Ok(())
    }
  }
}

#[cfg(feature = "monospace_fallback")]
fn insert_monospace_scripts(
  by_script: &mut HashMap<[u8; 4], BTreeSet<console_core_font_database::ID>>,
  id: console_core_font_database::ID,
  scripts: Vec<[u8; 4]>,
) -> Result<(), console_core_never::Never> {
  for script in scripts {
    by_script.entry(script).or_default().insert(id);
  }

  Ok(())
}

impl FontSystem {
  pub fn new_with_locale_and_db_and_fallback(
    locale: String,
    db: console_core_font_database::Database,
    impl_fallback: impl Fallback + 'static,
  ) -> Result<Self, console_core_never::Never> {
    {
      let mut monospace_font_ids = ({
        let Ok(adapted) = db.faces();
        adapted
      })
      .reject(|face_info| face_info.pitch != Pitch::Fixed)
      .reject(|face_info| face_info.post_script_name.contains("Emoji"))
      .map(|face_info| face_info.id)
      .collect::<Vec<_>>();
      monospace_font_ids.sort();

      #[cfg(feature = "monospace_fallback")]
      let Ok(per_script_monospace_font_ids) =
        Self::scripts_by_monospace_font(&db, &monospace_font_ids);
      #[cfg(not(feature = "monospace_fallback"))]
      let per_script_monospace_font_ids = HashMap::default();

      let Ok(fallbacks) = Fallbacks::new(&impl_fallback, &[], &locale);

      Ok(Self {
        locale,
        db,
        monospace_font_ids,
        per_script_monospace_font_ids,
        font_cache: HashMap::default(),
        font_matches_cache: HashMap::default(),
        font_codepoint_support_info_cache: HashMap::default(),
        monospace_fallbacks_buffer: BTreeSet::default(),
        #[cfg(feature = "shape-run-cache")]
        shape_run_cache: crate::ShapeRunCache::default(),
        shape_buffer: ShapeBuffer::default(),
        words: None,
        dyn_fallback: Box::new(impl_fallback),
        fallbacks,
      })
    }
  }

  pub fn new_with_locale_and_db(
    locale: String,
    db: console_core_font_database::Database,
  ) -> Result<Self, console_core_never::Never> {
    {
      Ok(
        match Self::new_with_locale_and_db_and_fallback(locale, db, PlatformFallback) {
          Ok(value) => value,
        },
      )
    }
  }

  pub fn locale(&self) -> Result<&str, console_core_never::Never> {
    Ok(&self.locale)
  }

  pub const fn db(
    &self,
  ) -> Result<&console_core_font_database::Database, console_core_never::Never> {
    Ok(&self.db)
  }

  pub fn db_mut(
    &mut self,
  ) -> Result<&mut console_core_font_database::Database, console_core_never::Never> {
    {
      self.font_matches_cache.clear();
      self.words = None;
      Ok(&mut self.db)
    }
  }

  pub fn into_locale_and_db(
    self,
  ) -> Result<(String, console_core_font_database::Database), console_core_never::Never> {
    Ok((self.locale, self.db))
  }

  pub fn with_prepared_platform_fonts(&self) -> Result<Self, console_core_never::Never> {
    let Ok(mut system) = Self::new_with_locale_and_db(self.locale.clone(), self.db.clone());
    system.font_cache.clone_from(&self.font_cache);
    system
      .font_matches_cache
      .clone_from(&self.font_matches_cache);

    Ok(system)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the returned immutable shaper must remain usable while layout makes further mutable font-system queries"
    )
  )]
  pub fn get_font(
    &mut self,
    id: console_core_font_database::ID,
    weight: console_core_font_database::Weight,
  ) -> Result<Option<Arc<Font>>, console_core_never::Never> {
    let cached = match self.font_cache.entry((id, weight)) {
      Entry::Occupied(held) => held.into_mut(),
      Entry::Vacant(empty) => {
        let Ok(candidate) = load_shaper(&mut self.db, id, weight);

        empty.insert(candidate.map(Arc::new))
      }
    };

    Ok(cached.clone())
  }

  pub fn is_monospace(
    &self,
    id: console_core_font_database::ID,
  ) -> Result<crate::Spacing, console_core_never::Never> {
    {
      Ok(match self.monospace_font_ids.binary_search(&id) {
        Ok(_found) => crate::Spacing::Monospaced,
        Err(_insertion) => crate::Spacing::Proportional,
      })
    }
  }

  pub fn get_monospace_ids_for_scripts(
    &self,
    scripts: impl Iterator<Item = [u8; 4]>,
  ) -> Result<Vec<console_core_font_database::ID>, console_core_never::Never> {
    {
      let mut ret = scripts
        .flat_map(|script| self.per_script_monospace_font_ids.get(&script))
        .flat_map(|ids| ids.iter().copied())
        .collect::<Vec<_>>();
      ret.sort();
      ret.dedup();
      Ok(ret)
    }
  }

  pub fn get_font_supported_codepoints_in_word(
    &mut self,
    id: console_core_font_database::ID,
    weight: console_core_font_database::Weight,
    word: &str,
  ) -> Result<Option<u32>, console_core_never::Never> {
    let Ok(font) = self.get_font(id, weight);
    let font_3 = match font {
      Some(font_2) => font_2,
      None => return Ok(None),
    };
    let Ok(code_points) = font_3.unicode_codepoints();
    let cache = self
      .font_codepoint_support_info_cache
      .entry(id)
      .or_insert_with(|| {
        let Ok(cache) = FontCachedCodepointSupportInfo::new();

        cache
      });
    let mut supported = 0_u32;

    for character in word.chars() {
      let Ok(present) = cache.has_codepoint(code_points, u32::from(character));

      match present {
        crate::Presence::Present => supported = supported.within_limits_add(1),
        crate::Presence::Absent => {}
      }
    }

    Ok(Some(supported))
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "fallback iterates an immutable candidate snapshot while additional font-system queries can clear or rebuild that cache"
    )
  )]
  pub fn get_font_matches(
    &mut self,
    attrs: &Attrs<'_>,
  ) -> Result<Arc<Vec<FontMatchKey>>, console_core_never::Never> {
    let Ok(cache_limit) =
      console_core_number_conversion::index(Self::FONT_MATCHES_CACHE_SIZE_LIMIT);

    match ::core::cmp::PartialOrd::partial_cmp(&(self.font_matches_cache.len()), &(cache_limit)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        console_core_logging::trace!("clear font match cache");
        self.font_matches_cache.clear();
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let matches = self
      .font_matches_cache
      .entry(FontMatchAttrs::from(attrs))
      .or_insert_with(|| {
        let Ok(candidates) = match_candidates(attrs, &self.db);
        Arc::new(candidates)
      });

    Ok(Arc::clone(matches))
  }

  fn load_fonts(
    db: &mut console_core_font_database::Database,
    fonts: impl Iterator<Item = console_core_font_database::Source>,
    sources: &mut impl console_core_font_database::FontSources,
  ) -> Result<(), console_core_never::Never> {
    {
      ({
        let Ok(adapted) = db.load_system_fonts().run(sources);
        adapted
      });

      for source in fonts {
        match source {
          console_core_font_database::Source::File(path) => {
            let _loaded = db.load_font_file(path).run(sources);
          }
          console_core_font_database::Source::Binary(_)
          | console_core_font_database::Source::SharedFile(_, _) => {
            let Ok(_loaded) = db.load_font_source(source);
          }
        }
      }

      console_core_logging::debug!(
        "Parsed {} font faces.",
        ({
          let Ok(value) = db.len();
          value
        })
      );

      Ok(())
    }
  }
}

fn load_shaper(
  db: &mut console_core_font_database::Database,
  id: console_core_font_database::ID,
  weight: console_core_font_database::Weight,
) -> Result<Option<Font>, console_core_never::Never> {
  let Ok(backing) =
    console_core_font_database::LocalFontSources::run(db.make_shared_face_data(id));
  let candidate = backing.and_then(|_| {
    let Ok(found) = Font::new(db, id, weight);
    found
  });

  match crate::Presence::from(candidate.is_some()) {
    crate::Presence::Present => {}
    crate::Presence::Absent => {
      let Ok(face) = db.face(id);

      match face {
        Some(detected) => {
          console_core_logging::warn!("Failed to load font '{}'", detected.post_script_name)
        }
        None => console_core_logging::warn!("Font {id:?} is unavailable"),
      }
    }
  }

  Ok(candidate)
}

#[derive(Debug)]
pub struct BorrowedWithFontSystem<'a, T> {
  pub(crate) inner: &'a mut T,
  pub(crate) font_system: &'a mut FontSystem,
}

impl<T> Deref for BorrowedWithFontSystem<'_, T> {
  type Target = T;

  fn deref(&self) -> &Self::Target {
    self.inner
  }
}

impl<T> DerefMut for BorrowedWithFontSystem<'_, T> {
  fn deref_mut(&mut self) -> &mut Self::Target {
    self.inner
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Buffer, Family, LineHeight, Metrics, Pruning, Shaping};

  struct TestFallback;

  impl Fallback for TestFallback {
    fn common_fallback(&self) -> &[&'static str] {
      &["Noto Sans"]
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
      &[]
    }

    fn script_fallback(
      &self,
      _script: console_core_writing_scripts::Script,
      _locale: &str,
    ) -> &[&'static str] {
      &[]
    }
  }

  #[test]
  fn a_run_with_full_coverage_does_not_load_a_fallback_shaper()
  -> Result<(), console_core_never::Never> {
    let Ok(mut db) = console_core_font_database::Database::new();
    let Ok(()) = db.load_font_data(include_bytes!("../../fonts/Inter-Regular.ttf").to_vec());
    let Ok(()) = db.load_font_data(include_bytes!("../../fonts/NotoSans-Regular.ttf").to_vec());
    let Ok(mut fonts) =
      FontSystem::new_with_locale_and_db_and_fallback(String::from("en-US"), db, TestFallback);
    let Ok(metrics) = Metrics::new(16.0, LineHeight(20.0));
    let Ok(mut text) = Buffer::new_empty(metrics);
    let Ok(default) = Attrs::new();
    let Ok(attrs) = default.family(Family::Name("Inter"));
    let Ok(()) = text.set_text("Hello", &attrs, Shaping::Advanced, None);
    let Ok(()) = text.shape_until_scroll(&mut fonts, Pruning::Preserve);

    assert_eq!(fonts.font_cache.len(), 1);

    Ok(())
  }
}
