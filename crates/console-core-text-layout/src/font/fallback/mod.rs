use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_font_database::Family;
use console_core_iteration::reject::*;
use console_core_writing_scripts::Script;
use core::{mem, ops::Range};

use crate::{BuildHasher, Font, FontMatchKey, FontSystem, HashMap, ShapeBuffer};

pub trait Fallback: Send + Sync {
  fn common_fallback(&self) -> &[&'static str];

  fn forbidden_fallback(&self) -> &[&'static str];

  fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str];
}

#[derive(Debug, Default)]
pub struct Fallbacks {
  lists: Vec<&'static str>,
  common_fallback_range: Range<u32>,
  forbidden_fallback_range: Range<u32>,

  script_fallback_ranges: HashMap<Script, Range<u32>>,
  locale: String,
}

impl Fallbacks {
  fn appended(
    lists: &mut Vec<&'static str>,
    names: &[&'static str],
  ) -> Result<Range<u32>, console_core_never::Never> {
    let Ok(start) = console_core_number_conversion::fitted::<_, u32>(lists.len());

    lists.extend_from_slice(names);

    let Ok(end) = console_core_number_conversion::fitted::<_, u32>(lists.len());

    Ok(start..end)
  }

  pub(crate) fn new(
    fallbacks: &dyn Fallback,
    scripts: &[Script],
    locale: &str,
  ) -> Result<Self, console_core_never::Never> {
    let common = fallbacks.common_fallback();
    let forbidden = fallbacks.forbidden_fallback();
    let mut lists = Vec::with_capacity(
      common
        .len()
        .within_limits_add(forbidden.len())
        .within_limits_add(scripts.len()),
    );
    let Ok(common_fallback_range) = Self::appended(&mut lists, common);
    let Ok(forbidden_fallback_range) = Self::appended(&mut lists, forbidden);
    let mut script_fallback_ranges =
      HashMap::with_capacity_and_hasher(scripts.len(), BuildHasher::default());

    for &script in scripts {
      let Ok(range) = Self::appended(&mut lists, fallbacks.script_fallback(script, locale));

      script_fallback_ranges.insert(script, range);
    }

    Ok(Self {
      lists,
      common_fallback_range,
      forbidden_fallback_range,
      script_fallback_ranges,
      locale: locale.to_owned(),
    })
  }

  pub(crate) fn extend(
    &mut self,
    fallbacks: &dyn Fallback,
    scripts: &[Script],
  ) -> Result<(), console_core_never::Never> {
    self.lists.reserve(scripts.len());

    for &script in scripts {
      match self.script_fallback_ranges.entry(script) {
        std::collections::hash_map::Entry::Occupied(_) => {}
        std::collections::hash_map::Entry::Vacant(slot) => {
          let names = fallbacks.script_fallback(script, &self.locale);
          let Ok(range) = Self::appended(&mut self.lists, names);
          slot.insert(range);
        }
      }
    }

    Ok(())
  }

  pub(crate) fn common_fallback(&self) -> Result<&[&'static str], console_core_never::Never> {
    {
      Ok(
        match (self.lists).get({
          let core::ops::Range { start, end } = self.common_fallback_range.clone();
          (match console_core_number_conversion::index(start) {
            Ok(position) => position,
          })..(match console_core_number_conversion::index(end) {
            Ok(position) => position,
          })
        }) {
          Some(value) => value,
          None => return Ok(&[]),
        },
      )
    }
  }

  pub(crate) fn forbidden_fallback(&self) -> Result<&[&'static str], console_core_never::Never> {
    {
      Ok(
        match (self.lists).get({
          let core::ops::Range { start, end } = self.forbidden_fallback_range.clone();
          (match console_core_number_conversion::index(start) {
            Ok(position) => position,
          })..(match console_core_number_conversion::index(end) {
            Ok(position) => position,
          })
        }) {
          Some(value) => value,
          None => return Ok(&[]),
        },
      )
    }
  }

  pub(crate) fn script_fallback(
    &self,
    script: Script,
  ) -> Result<&[&'static str], console_core_never::Never> {
    {
      Ok(
        self
          .script_fallback_ranges
          .get(&script)
          .map_or(&[], |range| {
            match (self.lists).get({
              let core::ops::Range { start, end } = range.clone();
              (match console_core_number_conversion::index(start) {
                Ok(position) => position,
              })..(match console_core_number_conversion::index(end) {
                Ok(position) => position,
              })
            }) {
              Some(value) => value,
              None => &[],
            }
          }),
      )
    }
  }
}

#[derive(Debug)]
pub struct PlatformFallback;

impl Fallback for PlatformFallback {
  fn common_fallback(&self) -> &'static [&'static str] {
    let Ok(families) = console_operating_system_fonts::common();
    families
  }

  fn forbidden_fallback(&self) -> &'static [&'static str] {
    let Ok(families) = console_operating_system_fonts::forbidden();
    families
  }

  fn script_fallback(&self, script: Script, locale: &str) -> &'static [&'static str] {
    let Ok(families) = console_operating_system_fonts::for_script(script, locale);
    families
  }
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "missing glyph diagnostics preserve lazy formatting and choose severity at compile time"
  )
)]
macro_rules! missing_warn {
  ($($arguments:tt)*) => {{
    #[cfg(not(feature = "warn_on_missing_glyphs"))]
    console_core_logging::debug!($($arguments)*);
    #[cfg(feature = "warn_on_missing_glyphs")]
    console_core_logging::warn!($($arguments)*);
  }};
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MonospaceFallbackInfo {
  font_weight_diff: Option<u16>,
  codepoint_non_matches: Option<u32>,
  font_weight: u16,
  id: console_core_font_database::ID,
}

#[derive(Debug)]
enum Search {
  Active,
  Exhausted,
}

#[derive(Debug)]
pub struct FontFallbackIter<'a> {
  font_system: &'a mut FontSystem,
  font_match_keys: &'a [FontMatchKey],
  default_families: &'a [&'a Family<'a>],
  default_i: u32,
  scripts: &'a [Script],
  word: &'a str,
  script_i: (u32, u32),
  common_i: u32,
  other_i: u32,
  search: Search,
  ideal_weight: console_core_font_database::Weight,
}

#[derive(Debug)]
pub struct FontFallbackRequest<'a> {
  pub font_system: &'a mut FontSystem,
  pub font_match_keys: &'a [FontMatchKey],
  pub default_families: &'a [&'a Family<'a>],
  pub scripts: &'a [Script],
  pub word: &'a str,
  pub ideal_weight: console_core_font_database::Weight,
}

impl<'a> FontFallbackIter<'a> {
  pub fn new(request: FontFallbackRequest<'a>) -> Result<Self, console_core_never::Never> {
    let FontFallbackRequest {
      font_system,
      font_match_keys,
      default_families,
      scripts,
      word,
      ideal_weight,
    } = request;

    {
      let Ok(()) = font_system
        .fallbacks
        .extend(font_system.dyn_fallback.as_ref(), scripts);

      font_system.monospace_fallbacks_buffer.clear();
      Ok(Self {
        font_system,
        font_match_keys,
        default_families,
        default_i: 0,
        scripts,
        word,
        script_i: (0, 0),
        common_i: 0,
        other_i: 0,
        search: Search::Active,
        ideal_weight,
      })
    }
  }

  pub fn check_missing(&self, word: &str) -> Result<(), console_core_never::Never> {
    match self.search {
      Search::Exhausted => {
        let Ok(locale) = self.font_system.locale();
        missing_warn!(
          "Failed to find any fallback for {:?} locale '{}': '{}'",
          self.scripts,
          locale,
          word
        );

        Ok(())
      }
      Search::Active => self.check_missing_progress(word),
    }
  }

  fn check_missing_progress(&self, word: &str) -> Result<(), console_core_never::Never> {
    match (self.other_i, self.scripts.is_empty(), self.common_i) {
      (1.., _, _) => self.warn_preset_fallback(word),
      (0, false, 1..) => self.warn_script_fallback(word),
      (0, true, _) | (0, false, 0) => Ok(()),
    }
  }

  fn warn_preset_fallback(&self, word: &str) -> Result<(), console_core_never::Never> {
    let Ok(previous) =
      console_core_number_conversion::index(self.other_i.within_limits_subtract(1));
    let key = match self.font_match_keys.get(previous) {
      Some(key) => key,
      None => return Ok(()),
    };
    let Ok(face) = self.face_name(key.id);
    let Ok(locale) = self.font_system.locale();
    missing_warn!(
      "Failed to find preset fallback for {:?} locale '{}', used '{}': '{}'",
      self.scripts,
      locale,
      face,
      word
    );

    Ok(())
  }

  fn warn_script_fallback(&self, word: &str) -> Result<(), console_core_never::Never> {
    let Ok(families) = self.font_system.fallbacks.common_fallback();
    let Ok(previous) =
      console_core_number_conversion::index(self.common_i.within_limits_subtract(1));
    let family = match families.get(previous) {
      Some(family) => family,
      None => return Ok(()),
    };
    let Ok(locale) = self.font_system.locale();
    missing_warn!(
      "Failed to find script fallback for {:?} locale '{}', used '{}': '{}'",
      self.scripts,
      locale,
      family,
      word
    );

    Ok(())
  }

  pub fn face_name(
    &self,
    id: console_core_font_database::ID,
  ) -> Result<&str, console_core_never::Never> {
    {
      let Ok(db) = self.font_system.db();
      let Ok(db_face) = db.face(id);

      Ok(
        db_face.map_or("invalid font id", |face| match face.families.first() {
          Some((name, _)) => name,
          None => &face.post_script_name,
        }),
      )
    }
  }

  pub fn shape_caches(&mut self) -> Result<&mut ShapeBuffer, console_core_never::Never> {
    Ok(&mut self.font_system.shape_buffer)
  }

  fn face_contains_family(
    &self,
    id: console_core_font_database::ID,
    family_name: &str,
  ) -> Result<crate::Presence, console_core_never::Never> {
    {
      let Ok(db) = self.font_system.db();
      let Ok(db_face) = db.face(id);

      Ok(crate::Presence::from(db_face.is_some_and(|face| {
        face.families.iter().any(|(name, _)| name == family_name)
      })))
    }
  }

  fn default_font_match_key(&self) -> Result<Option<&FontMatchKey>, console_core_never::Never> {
    {
      let default_family = *(match (self.default_families).get(
        match console_core_number_conversion::index(u32::within_limits_subtract(
          self.default_i,
          1,
        )) {
          Ok(position) => position,
        },
      ) {
        Some(value) => value,
        None => return Ok(None),
      });
      let Ok(db) = self.font_system.db();
      let Ok(default_family_name) = db.family_name(default_family);

      Ok(
        self
          .font_match_keys
          .iter()
          .reject(|key| {
            matches!(
              (key.font_weight_diff, key.variable_weight_match),
              (1.., false)
            )
          })
          .find(|m_key| {
            let Ok(face_contains_family) =
              self.face_contains_family(m_key.id, default_family_name);

            face_contains_family == crate::Presence::Present
          }),
      )
    }
  }

  fn next_item(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(queued) = self.pop_monospace();

    match queued {
      Some(font) => Ok(Some(font)),
      None => self.next_after_monospace(fallbacks),
    }
  }

  fn next_after_monospace(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(preferred) = self.next_default();

    match preferred {
      Some(font) => Ok(Some(font)),
      None => self.next_after_default(fallbacks),
    }
  }

  fn next_after_default(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(script) = self.next_script(fallbacks);

    match script {
      Some(font) => Ok(Some(font)),
      None => self.next_after_script(fallbacks),
    }
  }

  fn next_after_script(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(common) = self.next_common(fallbacks);

    match common {
      Some(font) => Ok(Some(font)),
      None => self.next_other(fallbacks),
    }
  }

  fn pop_monospace(
    &mut self,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    match self.font_system.monospace_fallbacks_buffer.pop_first() {
      Some(fallback) => self.font_system.get_font(fallback.id, self.ideal_weight),
      None => Ok(None),
    }
  }

  fn next_default(
    &mut self,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(length) =
      console_core_number_conversion::fitted::<_, u32>(self.default_families.len());

    for _ in self.default_i..length {
      let Ok(found) = self.next_default_family();

      match found {
        NextDefault::Font(font) => return Ok(Some(font)),
        NextDefault::Missing => return Ok(None),
        NextDefault::Continue => {}
      }
    }

    Ok(None)
  }

  fn next_default_family(
    &mut self,
  ) -> Result<NextDefault<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(index) = console_core_number_conversion::index(self.default_i);
    let family = match self.default_families.get(index) {
      Some(family) => family,
      None => return Ok(NextDefault::Missing),
    };
    self.default_i = self.default_i.within_limits_add(1);
    let Ok(candidate) = self.default_font_match_key();
    let preferred = candidate.copied();

    match **family {
      Family::Monospace => self.next_default_monospace(preferred),
      Family::Name(_) | Family::Serif | Family::SansSerif | Family::Cursive | Family::Fantasy => {
        self.next_default_proportional(family, preferred)
      }
    }
  }

  fn next_default_proportional(
    &mut self,
    family: &Family<'_>,
    preferred: Option<FontMatchKey>,
  ) -> Result<NextDefault<<Self as Iterator>::Item>, console_core_never::Never> {
    match preferred {
      None => {
        missing_warn!(
          "No default font match for {family:?} at weight {}",
          self.ideal_weight.0
        );
        Ok(NextDefault::Missing)
      }
      Some(key) => {
        let Ok(font) = self.font_system.get_font(key.id, self.ideal_weight);

        Ok(match font {
          Some(font_2) => NextDefault::Font(font_2),
          None => NextDefault::Missing,
        })
      }
    }
  }

  fn next_default_monospace(
    &mut self,
    preferred: Option<FontMatchKey>,
  ) -> Result<NextDefault<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(monospace) = self.next_monospace(preferred);

    Ok(match monospace {
      Some(font) => NextDefault::Font(font),
      None => NextDefault::Continue,
    })
  }

  fn preferred_monospace(
    &mut self,
    preferred: Option<FontMatchKey>,
    word_size: u32,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let key = match preferred {
      Some(selected) => selected,
      None => return Ok(None),
    };
    let Ok(candidate) = monospace_info(
      self.font_system,
      key,
      self.word,
      self.ideal_weight,
      word_size,
    );

    match candidate {
      Some(info) => self.covering_default(info),
      None => Ok(None),
    }
  }

  fn next_monospace(
    &mut self,
    preferred: Option<FontMatchKey>,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(word_size) =
      console_core_number_conversion::fitted::<_, u32>(self.word.chars().count());

    let Ok(preferred_font) = self.preferred_monospace(preferred, word_size);

    match preferred_font {
      Some(font) => return Ok(Some(font)),
      None => {}
    }

    let Ok(scripts) = self.script_monospace_ids();
    let default_id = preferred.map(|key| key.id);

    for &key in self.font_match_keys.iter() {
      let Ok(()) = self.consider_monospace_key(key, default_id, &scripts, word_size);
    }

    self.pop_monospace()
  }

  fn consider_monospace_key(
    &mut self,
    key: FontMatchKey,
    default_id: Option<console_core_font_database::ID>,
    scripts: &[console_core_font_database::ID],
    word_size: u32,
  ) -> Result<(), console_core_never::Never> {
    match Equality::from(Some(key.id) == default_id) {
      Equality::Equal => Ok(()),
      Equality::Unequal => self.consider_monospaced_key(key, scripts, word_size),
    }
  }

  fn consider_monospaced_key(
    &mut self,
    key: FontMatchKey,
    scripts: &[console_core_font_database::ID],
    word_size: u32,
  ) -> Result<(), console_core_never::Never> {
    let Ok(spacing) = monospace_spacing(self.font_system, scripts, key.id);

    match spacing {
      crate::Spacing::Proportional => Ok(()),
      crate::Spacing::Monospaced => self.queue_monospaced_candidate(key, word_size),
    }
  }

  fn queue_monospaced_candidate(
    &mut self,
    key: FontMatchKey,
    word_size: u32,
  ) -> Result<(), console_core_never::Never> {
    let Ok(candidate) = monospace_info(
      self.font_system,
      key,
      self.word,
      self.ideal_weight,
      word_size,
    );

    match candidate {
      Some(info) => queue_monospace(self.font_system, info),
      None => Ok(()),
    }
  }

  fn covering_default(
    &mut self,
    mut info: MonospaceFallbackInfo,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    info.font_weight_diff = None;

    match info.codepoint_non_matches {
      Some(0) => self.font_system.get_font(info.id, self.ideal_weight),
      Some(_) | None => {
        let Ok(()) = queue_monospace(self.font_system, info);
        Ok(None)
      }
    }
  }

  fn script_monospace_ids(
    &self,
  ) -> Result<Vec<console_core_font_database::ID>, console_core_never::Never> {
    let scripts = self.scripts.iter().flat_map(|script| {
      let Ok(short_name) = script.short_name();
      let lower = short_name.to_lowercase();

      match <[u8; 4]>::try_from(lower.as_bytes()) {
        Ok(parsed) => Some(parsed),
        Err(fault) => {
          console_core_logging::debug!("Font metadata unavailable: {fault:?}");
          None
        }
      }
    });

    self.font_system.get_monospace_ids_for_scripts(scripts)
  }

  fn next_script(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(self.scripts.len());

    for _ in self.script_i.0..count {
      let Ok(found) = self.next_script_families(fallbacks);

      match found {
        Some(font) => return Ok(Some(font)),
        None => {}
      }
    }

    Ok(None)
  }

  fn next_script_families(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(index) = console_core_number_conversion::index(self.script_i.0);
    let script = match self.scripts.get(index) {
      Some(&script) => script,
      None => return Ok(None),
    };
    let Ok(families) = fallbacks.script_fallback(script);
    let Ok(start) = console_core_number_conversion::index(self.script_i.1);

    for &family in families.iter().skip(start) {
      let Ok(candidate) = self.next_script_family(family, script);

      match candidate {
        Some(font) => return Ok(Some(font)),
        None => {}
      }
    }

    self.script_i.0 = self.script_i.0.within_limits_add(1);
    self.script_i.1 = 0;

    Ok(None)
  }

  fn next_script_family(
    &mut self,
    family: &str,
    script: Script,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    self.script_i.1 = self.script_i.1.within_limits_add(1);
    let Ok(candidate) = self.first_in_family(family);

    match candidate {
      Some(font) => Ok(Some(font)),
      None => {
        let Ok(locale) = self.font_system.locale();
        console_core_logging::debug!(
          "failed to find family '{family}' for script {script:?} and locale '{locale}'"
        );

        Ok(None)
      }
    }
  }

  fn next_common(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(families) = fallbacks.common_fallback();
    let Ok(start) = console_core_number_conversion::index(self.common_i);

    for &family in families.iter().skip(start) {
      self.common_i = self.common_i.within_limits_add(1);
      let Ok(candidate) = self.first_in_family(family);

      match candidate {
        Some(font) => return Ok(Some(font)),
        None => console_core_logging::debug!("failed to find family '{family}'"),
      }
    }

    Ok(None)
  }

  fn first_in_family(
    &mut self,
    family: &str,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let candidates = self.font_match_keys.iter().reject(|key| {
      matches!(
        (key.font_weight_diff, key.variable_weight_match),
        (1.., false)
      )
    });

    for key in candidates {
      let Ok(candidate) = self.family_candidate(key, family);

      match candidate {
        Some(font) => return Ok(Some(font)),
        None => {}
      }
    }

    Ok(None)
  }

  fn family_candidate(
    &mut self,
    key: &FontMatchKey,
    family: &str,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(contains) = self.face_contains_family(key.id, family);

    match contains {
      crate::Presence::Present => self.font_system.get_font(key.id, self.ideal_weight),
      crate::Presence::Absent => Ok(None),
    }
  }

  fn next_other(
    &mut self,
    fallbacks: &Fallbacks,
  ) -> Result<Option<<Self as Iterator>::Item>, console_core_never::Never> {
    let Ok(forbidden) = fallbacks.forbidden_fallback();
    let Ok(start) = console_core_number_conversion::index(self.other_i);

    for key in self.font_match_keys.iter().skip(start) {
      let id = key.id;
      self.other_i = self.other_i.within_limits_add(1);
      let eligible = forbidden
        .iter()
        .all(|family| self.face_contains_family(id, family) == Ok(crate::Presence::Absent));

      match crate::Compatibility::from(eligible) {
        crate::Compatibility::Compatible => {}
        crate::Compatibility::Incompatible => continue,
      }

      let Ok(candidate) = self.font_system.get_font(id, self.ideal_weight);

      match candidate {
        Some(font) => return Ok(Some(font)),
        None => {}
      }
    }

    self.search = Search::Exhausted;

    Ok(None)
  }
}

fn monospace_info(
  system: &mut FontSystem,
  key: FontMatchKey,
  word: &str,
  weight: console_core_font_database::Weight,
  word_size: u32,
) -> Result<Option<MonospaceFallbackInfo>, console_core_never::Never> {
  let Ok(supported) = system.get_font_supported_codepoints_in_word(key.id, weight, word);

  Ok(supported.map(|known| MonospaceFallbackInfo {
    font_weight_diff: Some(key.font_weight_diff),
    codepoint_non_matches: Some(word_size.within_limits_subtract(known)),
    font_weight: key.font_weight,
    id: key.id,
  }))
}

enum CandidateInsertion {
  Inserted,
  Duplicate,
}

impl From<bool> for CandidateInsertion {
  fn from(inserted: bool) -> Self {
    match inserted {
      true => Self::Inserted,
      false => Self::Duplicate,
    }
  }
}

fn queue_monospace(
  system: &mut FontSystem,
  info: MonospaceFallbackInfo,
) -> Result<(), console_core_never::Never> {
  match CandidateInsertion::from(system.monospace_fallbacks_buffer.insert(info)) {
    CandidateInsertion::Inserted => {}
    CandidateInsertion::Duplicate => {
      console_core_logging::trace!("Monospace fallback candidate was already present");
    }
  }

  Ok(())
}

fn monospace_spacing(
  system: &FontSystem,
  scripts: &[console_core_font_database::ID],
  id: console_core_font_database::ID,
) -> Result<crate::Spacing, console_core_never::Never> {
  match scripts {
    [] => system.is_monospace(id),
    [_, ..] => Ok(match scripts.binary_search(&id) {
      Ok(_) => crate::Spacing::Monospaced,
      Err(_not_listed) => crate::Spacing::Proportional,
    }),
  }
}

impl Iterator for FontFallbackIter<'_> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "each fallback result borrows the immutable cached shaper while the iterator continues mutating the font system"
    )
  )]
  type Item = Arc<Font>;

  fn next(&mut self) -> Option<Self::Item> {
    let mut fallbacks = mem::take(&mut self.font_system.fallbacks);
    let Ok(item) = self.next_item(&fallbacks);
    mem::swap(&mut fallbacks, &mut self.font_system.fallbacks);
    item
  }
}

enum NextDefault<T> {
  Font(T),
  Missing,
  Continue,
}
