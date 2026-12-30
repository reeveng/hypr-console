use crate::explicit_answers::{Flag, Presence, Requirements};
use alloc::vec::Vec;
use console_core_font_reading::tables::layout::{ScriptSource, SelectedScript};
use console_core_iteration::reject::*;
use console_core_never::Never;
use core::ops::Range;

use super::buffer::{GlyphFlags, hb_buffer_t};
use super::common::TagExt;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::TableIndex;
use super::ot_shape_plan::ShapePlan;
use super::{Language, Script, Shaper, Tag, hb_mask_t, tag};

pub struct hb_ot_map_t {
  found_script: [Presence; 2],
  chosen_script: [Option<Tag>; 2],
  global_mask: hb_mask_t,
  features: Vec<feature_map_t>,
  lookups: [Vec<lookup_map_t>; 2],
  stages: [Vec<StageMap>; 2],
  feature_variations: [Option<u32>; 2],
}

type LookupStages = ([Vec<lookup_map_t>; 2], [Vec<StageMap>; 2]);

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "ZWNJ and ZWJ handling, random alternate selection and syllable boundaries are independent feature flags"
  )
)]
struct LookupOptions {
  mask: hb_mask_t,
  auto_zwnj: bool,
  auto_zwj: bool,
  random: bool,
  per_syllable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Substitution and positioning indices are optional independently of the feature flags for joiners, alternates and syllables"
  )
)]
pub struct feature_map_t {
  tag: Tag,

  index: [Option<u16>; 2],
  stage: [u64; 2],
  shift: u32,
  mask: hb_mask_t,

  one_mask: hb_mask_t,
  auto_zwnj: bool,
  auto_zwj: bool,
  random: bool,
  per_syllable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Each lookup inherits independently configurable joiner handling, random alternates and syllable boundaries"
  )
)]
pub struct lookup_map_t {
  pub index: u16,

  pub auto_zwnj: bool,
  pub auto_zwj: bool,
  pub random: bool,
  pub mask: hb_mask_t,
  pub per_syllable: bool,
}

#[derive(Clone, Copy)]
pub struct StageMap {
  pub last_lookup: u64,
  pub pause_func: Option<pause_func_t>,
}

pub type pause_func_t = fn(
  &ShapePlan,
  &mut FontFuncsDispatch,
  &mut hb_buffer_t,
) -> Result<crate::explicit_answers::GlyphChange, Never>;

impl hb_ot_map_t {
  pub const MAX_BITS: u32 = 8;
  pub const MAX_VALUE: u32 = (1 << Self::MAX_BITS) - 1;

  #[inline]
  #[must_use]
  pub fn found_script(&self, table_index: TableIndex) -> Result<Presence, Never> {
    table_index.select(self.found_script)
  }

  #[inline]
  #[must_use]
  pub fn chosen_script(&self, table_index: TableIndex) -> Result<Option<Tag>, Never> {
    table_index.select(self.chosen_script)
  }

  #[inline]
  #[must_use]
  pub fn get_global_mask(&self) -> Result<hb_mask_t, Never> {
    Ok(self.global_mask)
  }

  fn feature(&self, tag: Tag) -> Result<Option<&feature_map_t>, Never> {
    Ok(
      match self
        .features
        .binary_search_by_key(&tag, |feature| feature.tag)
      {
        Ok(index) => self.features.get(index),
        Err(_insertion_point) => None,
      },
    )
  }

  pub fn get_mask(&self, tag: Tag) -> Result<(hb_mask_t, u32), Never> {
    let Ok(feature) = self.feature(tag);
    Ok(feature.map_or((0, 0), |entry| (entry.mask, entry.shift)))
  }

  pub fn get_1_mask(&self, tag: Tag) -> Result<hb_mask_t, Never> {
    let Ok(feature) = self.feature(tag);
    Ok(feature.map_or(0, |entry| entry.one_mask))
  }

  pub fn get_feature_index(&self, table: TableIndex, tag: Tag) -> Result<Option<u16>, Never> {
    match self.feature(tag) {
      Ok(Some(feature)) => table.select(feature.index),
      Ok(None) => Ok(None),
    }
  }

  pub fn get_feature_stage(&self, table: TableIndex, tag: Tag) -> Result<Option<u64>, Never> {
    match self.feature(tag) {
      Ok(Some(feature)) => table.select(feature.stage).map(Some),
      Ok(None) => Ok(None),
    }
  }

  pub fn stages(&self, table: TableIndex) -> Result<&[StageMap], Never> {
    let Ok(stages) = table.select(self.stages.each_ref());
    Ok(stages)
  }

  pub fn lookup(&self, table: TableIndex, index: u64) -> Result<Option<&lookup_map_t>, Never> {
    let Ok(lookups) = table.select(self.lookups.each_ref());
    let Ok(position) = console_core_number_conversion::index(index);
    Ok(lookups.get(position))
  }

  pub fn stage_lookups(&self, table: TableIndex, stage: u64) -> Result<&[lookup_map_t], Never> {
    let Ok(lookups) = table.select(self.lookups.each_ref());
    let Ok(range) = self.stage_lookup_range(table, stage);
    let Ok(positions) = console_core_number_conversion::indices(range);
    Ok(match lookups.get(positions) {
      Some(present) => present,
      None => &[],
    })
  }

  pub fn stage_lookup_range(&self, table: TableIndex, stage: u64) -> Result<Range<u64>, Never> {
    let Ok(stages) = self.stages(table);
    let Ok(lookups) = table.select(self.lookups.each_ref());
    let Ok(count) = console_core_number_conversion::fixed_index(lookups.len());
    let Ok(position) = console_core_number_conversion::index(stage);
    let start = position
      .checked_sub(1)
      .and_then(|previous| stages.get(previous))
      .map_or(0, |entry| entry.last_lookup);
    let end = stages
      .get(position)
      .map_or(count, |entry| entry.last_lookup);
    Ok(start..end)
  }

  #[must_use]
  pub fn feature_variations(&self) -> Result<&[Option<u32>; 2], Never> {
    Ok(&self.feature_variations)
  }
}

pub type hb_ot_map_feature_flags_t = u32;
pub const F_NONE: u32 = 0x0000;
pub const F_GLOBAL: u32 = 0x0001;
pub const F_HAS_FALLBACK: u32 = 0x0002;
pub const F_MANUAL_ZWNJ: u32 = 0x0004;
pub const F_MANUAL_ZWJ: u32 = 0x0008;
pub const F_MANUAL_JOINERS: u32 = F_MANUAL_ZWNJ | F_MANUAL_ZWJ;
pub const F_GLOBAL_MANUAL_JOINERS: u32 = F_GLOBAL | F_MANUAL_JOINERS;
pub const F_GLOBAL_HAS_FALLBACK: u32 = F_GLOBAL | F_HAS_FALLBACK;
pub const F_GLOBAL_SEARCH: u32 = 0x0010;
pub const F_RANDOM: u32 = 0x0020;
pub const F_PER_SYLLABLE: u32 = 0x0040;

pub struct hb_ot_map_builder_t<'a> {
  face: &'a Shaper<'a>,
  found_script: [Presence; 2],
  script_index: [Option<u16>; 2],
  chosen_script: [Option<Tag>; 2],
  lang_index: [Option<u16>; 2],
  current_stage: [u64; 2],
  feature_infos: Vec<feature_info_t>,
  stages: [Vec<stage_info_t>; 2],
  pub(crate) is_simple: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct feature_info_t {
  tag: Tag,

  seq: u64,
  max_value: u32,
  flags: hb_ot_map_feature_flags_t,

  default_value: u32,

  stage: [u64; 2],
}

#[derive(Clone, Copy)]
struct stage_info_t {
  index: u64,
  pause_func: Option<pause_func_t>,
}

const GLOBAL_BIT_SHIFT: u32 = u32::BITS.wrapping_sub(1);
const GLOBAL_BIT_MASK: hb_mask_t = 1 << GLOBAL_BIT_SHIFT;

impl<'a> hb_ot_map_builder_t<'a> {
  #[must_use]
  pub fn new(
    face: &'a Shaper<'a>,
    script: Option<Script>,
    language: Option<&Language>,
  ) -> Result<Self, Never> {
    let (script_tags, lang_tags) = {
      let Ok(explicit_value) = tag::tags_from_script_and_language(script, language);
      explicit_value
    };

    let mut found_script = [Presence::Absent; 2];
    let mut script_index = [None; 2];
    let mut chosen_script = [None; 2];
    let mut lang_index = [None; 2];

    for (table_index, table) in {
      let Ok(explicit_value) = face.layout_tables();
      explicit_value
    } {
      let Ok(explicit_value) = table.select_script(&script_tags);

      match explicit_value {
        Some(SelectedScript {
          source,
          index: idx,
          tag,
        }) => {
          {
            let Ok(slot) = table_index.select(chosen_script.each_mut());
            *slot = Some(tag);
          }

          {
            let Ok(slot) = table_index.select(found_script.each_mut());
            *slot = match source {
              ScriptSource::Requested => Presence::Present,
              ScriptSource::Fallback => Presence::Absent,
            };
          }

          {
            let Ok(slot) = table_index.select(script_index.each_mut());
            *slot = Some(idx);
          }

          let Ok(explicit_value_2) = table.select_script_language(idx, &lang_tags);

          match explicit_value_2 {
            Some(idx_2) => {
              let Ok(slot) = table_index.select(lang_index.each_mut());
              *slot = Some(idx_2);
            }
            None => {}
          }
        }
        None => {}
      }
    }

    Ok(Self {
      face,
      found_script,
      script_index,
      chosen_script,
      lang_index,
      current_stage: [0, 0],
      feature_infos: Vec::new(),
      stages: [Vec::new(), Vec::new()],
      is_simple: false,
    })
  }

  #[inline]
  #[must_use]
  pub fn chosen_script(&self, table_index: TableIndex) -> Result<Option<Tag>, Never> {
    table_index.select(self.chosen_script)
  }

  #[inline]
  #[must_use]
  pub fn has_feature(&self, tag: Tag) -> Result<Presence, Never> {
    for (table_index, table) in {
      let Ok(explicit_value) = self.face.layout_tables();
      explicit_value
    } {
      let Ok(selected_script) = table_index.select(self.script_index);
      let Ok(language) = table_index.select(self.lang_index);

      match selected_script {
        Some(script_index) => {
          match Presence::from(
            ({
              let Ok(explicit_value) = table.find_language_feature(script_index, language, tag);
              explicit_value
            })
            .is_some(),
          ) {
            Presence::Present => {
              return Ok(Presence::from(true));
            }
            Presence::Absent => {}
          }
        }
        None => {}
      }
    }

    Ok(Presence::from(false))
  }

  pub(crate) fn add_tag(
    &mut self,
    bytes: &[u8; 4],
    flags: hb_ot_map_feature_flags_t,
  ) -> Result<(), Never> {
    let Ok(tag) = Tag::new(bytes);
    self.add_feature(tag, crate::arguments::FeatureOptions { flags, value: 1 })
  }

  pub(crate) fn enable_tag(
    &mut self,
    bytes: &[u8; 4],
    flags: hb_ot_map_feature_flags_t,
  ) -> Result<(), Never> {
    let Ok(tag) = Tag::new(bytes);
    self.enable_feature(tag, crate::arguments::FeatureOptions { flags, value: 1 })
  }

  #[inline]
  pub fn add_feature(
    &mut self,
    tag: Tag,
    crate::arguments::FeatureOptions { flags, value }: crate::arguments::FeatureOptions,
  ) -> Result<(), Never> {
    match Flag::from(tag.is_null() == crate::explicit_answers::NullTag::Null) {
      Flag::Clear => {
        let Ok(seq) = console_core_number_conversion::fixed_index(self.feature_infos.len());
        self.feature_infos.push(feature_info_t {
          tag,
          seq,
          max_value: value,
          flags,
          default_value: match console_core_computer_concepts::Equality::from(
            flags & F_GLOBAL == 0,
          ) {
            console_core_computer_concepts::Equality::Unequal => value,
            console_core_computer_concepts::Equality::Equal => 0,
          },
          stage: self.current_stage,
        });
      }
      Flag::Set => {}
    };

    Ok(())
  }

  #[inline]
  pub fn enable_feature(
    &mut self,
    tag: Tag,
    crate::arguments::FeatureOptions { flags, value }: crate::arguments::FeatureOptions,
  ) -> Result<(), Never> {
    let Ok(()) = self.add_feature(
      tag,
      crate::arguments::FeatureOptions {
        flags: flags | F_GLOBAL,
        value,
      },
    );

    Ok(())
  }

  #[inline]
  pub fn disable_feature(&mut self, tag: Tag) -> Result<(), Never> {
    let Ok(()) = self.add_feature(
      tag,
      crate::arguments::FeatureOptions {
        flags: F_GLOBAL,
        value: 0,
      },
    );

    Ok(())
  }

  #[inline]
  pub fn add_gsub_pause(&mut self, pause: Option<pause_func_t>) -> Result<(), Never> {
    let Ok(()) = self.add_pause(TableIndex::Substitution, pause);

    Ok(())
  }

  #[inline]
  pub fn add_gpos_pause(&mut self, pause: Option<pause_func_t>) -> Result<(), Never> {
    let Ok(()) = self.add_pause(TableIndex::Positioning, pause);

    Ok(())
  }

  fn add_pause(
    &mut self,
    table_index: TableIndex,
    pause: Option<pause_func_t>,
  ) -> Result<(), Never> {
    let Ok(stages) = table_index.select(self.stages.each_mut());
    let Ok(current) = table_index.select(self.current_stage.each_mut());
    stages.push(stage_info_t {
      index: *current,
      pause_func: pause,
    });
    *current = current.wrapping_add(1);
    Ok(())
  }

  pub fn compile(&mut self) -> Result<hb_ot_map_t, Never> {
    let mut required_index = [None; 2];
    let mut required_tag = [None; 2];

    for (table_index, table) in {
      let Ok(explicit_value) = self.face.layout_tables();
      explicit_value
    } {
      let Ok(selected_script) = table_index.select(self.script_index);
      let Ok(language) = table_index.select(self.lang_index);

      let required = match selected_script {
        Some(script) => {
          let Ok(value) = table.get_required_language_feature(script, language);
          value
        }
        None => None,
      };

      match required {
        Some((idx, tag)) => {
          let Ok(index_slot) = table_index.select(required_index.each_mut());
          *index_slot = Some(idx);
          let Ok(tag_slot) = table_index.select(required_tag.each_mut());
          *tag_slot = Some(tag);
        }
        None => {}
      }
    }

    let (features, required_stage, global_mask) = {
      let Ok(explicit_value) = self.collect_feature_maps(required_tag);
      explicit_value
    };

    let Ok(()) = self.add_gsub_pause(None);
    let Ok(()) = self.add_gpos_pause(None);

    let (lookups, stages) = {
      let Ok(explicit_value) =
        self.collect_lookup_stages(&features, required_index, required_stage);
      explicit_value
    };

    Ok(hb_ot_map_t {
      found_script: self.found_script,
      chosen_script: self.chosen_script,
      global_mask,
      features,
      lookups,
      stages,
      feature_variations: self.face.ot_tables.feature_variations,
    })
  }

  fn collect_feature_maps(
    &mut self,
    required_tag: [Option<Tag>; 2],
  ) -> Result<(Vec<feature_map_t>, [u64; 2], hb_mask_t), Never> {
    let mut map_features = Vec::new();
    let mut required_stage = [0; 2];
    let mut global_mask = GLOBAL_BIT_MASK;
    let mut next_bit = u32::wrapping_add(GlyphFlags::DEFINED_BITS.count_ones(), 1);

    let Ok(()) = self.dedup_feature_infos();

    for info in &self.feature_infos {
      let Ok(bits_needed) = Self::collect_feature_maps_for_info(info);

      let max_value_alternatives =
        match crate::explicit_answers::Alternatives::from(info.max_value == 0) {
          crate::explicit_answers::Alternatives::Any => {
            crate::explicit_answers::Alternatives::Any
          }
          crate::explicit_answers::Alternatives::None => {
            crate::explicit_answers::Alternatives::from(
              u32::wrapping_add(next_bit, bits_needed) >= GLOBAL_BIT_SHIFT,
            )
          }
        };

      match max_value_alternatives {
        crate::explicit_answers::Alternatives::Any => continue,
        crate::explicit_answers::Alternatives::None => {}
      }

      let mut found = false;
      let mut feature_index = [None; 2];

      let Ok(face_layout_tables) = self.face.layout_tables();

      for (table_index, table) in face_layout_tables {
        let Ok(required) = table_index.select(required_tag);

        match console_core_computer_concepts::Equality::from(required == Some(info.tag)) {
          console_core_computer_concepts::Equality::Equal => {
            let Ok(slot) = table_index.select(required_stage.each_mut());
            let Ok(feature_stage) = table_index.select(info.stage);
            *slot = feature_stage;
          }
          console_core_computer_concepts::Equality::Unequal => {}
        }

        let Ok(selected_script) = table_index.select(self.script_index);
        let Ok(language) = table_index.select(self.lang_index);

        let selected = match selected_script {
          Some(script) => {
            let Ok(value) = table.find_language_feature(script, language, info.tag);
            value
          }
          None => None,
        };

        match selected {
          Some(idx) => {
            let Ok(slot) = table_index.select(feature_index.each_mut());
            *slot = Some(idx);

            found = true;
          }
          None => {}
        }
      }

      let collect_feature_maps_requirements = match Requirements::from(!found) {
        Requirements::Met => Requirements::from(info.flags & F_GLOBAL_SEARCH != 0),
        Requirements::Unmet => Requirements::Unmet,
      };

      match collect_feature_maps_requirements {
        Requirements::Met => {
          let Ok(face_layout_tables_2) = self.face.layout_tables();

          'inner_for_2: for (table_index, table) in face_layout_tables_2 {
            let Ok(explicit_value) = table.feature_index(info.tag);

            let idx = match explicit_value {
              Some(value) => value,
              None => continue 'inner_for_2,
            };
            let Ok(slot) = table_index.select(feature_index.each_mut());
            *slot = Some(idx);
            found = true;
          }
        }
        Requirements::Unmet => {}
      }

      let combined_requirements = match Requirements::from(!found) {
        Requirements::Met => Requirements::from(!info.flags & F_HAS_FALLBACK != 0),
        Requirements::Unmet => Requirements::Unmet,
      };

      match combined_requirements {
        Requirements::Met => continue,
        Requirements::Unmet => {}
      }

      let (shift, mask) = match (info.flags & F_GLOBAL, info.max_value) {
        (1.., 1) => (GLOBAL_BIT_SHIFT, GLOBAL_BIT_MASK),
        _ => {
          let shift = next_bit;
          let mask = u32::wrapping_sub(
            u32::wrapping_shl(1, u32::wrapping_add(next_bit, bits_needed)),
            u32::wrapping_shl(1, next_bit),
          );
          next_bit = u32::wrapping_add(next_bit, bits_needed);
          global_mask |= u32::wrapping_shl(info.default_value, shift) & mask;
          (shift, mask)
        }
      };

      map_features.push(feature_map_t {
        tag: info.tag,
        index: feature_index,
        stage: info.stage,
        shift,
        mask,
        one_mask: u32::wrapping_shl(1, shift) & mask,
        auto_zwnj: info.flags & F_MANUAL_ZWNJ == 0,
        auto_zwj: info.flags & F_MANUAL_ZWJ == 0,
        random: info.flags & F_RANDOM != 0,
        per_syllable: info.flags & F_PER_SYLLABLE != 0,
      });
    }

    let Ok(()) = self.collect_feature_maps_is_simple(&mut map_features);

    Ok((map_features, required_stage, global_mask))
  }

  fn collect_feature_maps_for_info(info: &feature_info_t) -> Result<u32, Never> {
    let requirements = match Requirements::from(info.flags & F_GLOBAL != 0) {
      Requirements::Met => Requirements::from(info.max_value == 1),
      Requirements::Unmet => Requirements::Unmet,
    };

    Ok(match requirements {
      Requirements::Met => 0,
      Requirements::Unmet => {
        let num_bits = u32::BITS.wrapping_sub(info.max_value.leading_zeros());
        hb_ot_map_t::MAX_BITS.min(num_bits)
      }
    })
  }

  fn collect_feature_maps_is_simple(
    &mut self,
    map_features: &mut Vec<feature_map_t>,
  ) -> Result<(), Never> {
    match Flag::from(self.is_simple) {
      Flag::Set => {
        map_features.sort_by_key(|feature| feature.tag);
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  fn dedup_feature_infos(&mut self) -> Result<(), Never> {
    let feature_infos = &mut self.feature_infos;

    match crate::explicit_answers::Emptiness::from(feature_infos.is_empty()) {
      crate::explicit_answers::Emptiness::Empty => return Ok(()),
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    match Flag::from(self.is_simple) {
      Flag::Clear => {
        feature_infos.sort();
      }
      Flag::Set => {}
    }

    feature_infos.dedup_by(|incoming, retained| {
      use console_core_computer_concepts::Equality;

      match Equality::from(incoming.tag == retained.tag) {
        Equality::Unequal => return false,
        Equality::Equal => {}
      }

      match incoming.flags & F_GLOBAL {
        0 => {
          retained.flags &= !F_GLOBAL;
          retained.max_value = retained.max_value.max(incoming.max_value);
        }
        _ => {
          retained.flags |= F_GLOBAL;
          retained.max_value = incoming.max_value;
          retained.default_value = incoming.default_value;
        }
      }

      retained.flags |= incoming.flags & F_HAS_FALLBACK;

      for (stage, other) in retained.stage.iter_mut().zip(incoming.stage) {
        *stage = (*stage).min(other);
      }

      true
    });

    Ok(())
  }

  #[must_use]
  fn collect_lookup_stages(
    &self,
    map_features: &[feature_map_t],
    required_feature_index: [Option<u16>; 2],
    required_feature_stage: [u64; 2],
  ) -> Result<LookupStages, Never> {
    let mut map_lookups = [Vec::new(), Vec::new()];
    let mut map_stages = [Vec::new(), Vec::new()];

    let mut additions: Vec<lookup_map_t> = Vec::new();
    let Ok(tables) = TableIndex::iter();

    for table_index in tables {
      let Ok(stages) = table_index.select(self.stages.each_ref());
      let Ok(lookups) = table_index.select(map_lookups.each_mut());
      let Ok(output_stages) = table_index.select(map_stages.each_mut());
      let Ok(variation_index) = table_index.select(self.face.ot_tables.feature_variations);
      let Ok(stage_count) = table_index.select(self.current_stage);
      let Ok(required) = table_index.select(required_feature_index);
      let Ok(required_stage) = table_index.select(required_feature_stage);
      let mut pauses = stages.iter().peekable();

      for stage in 0..stage_count {
        match required.reject(|_| required_stage != stage) {
          Some(feature_index) => {
            let Ok(_lookups) = self.add_lookups(
              &mut additions,
              table_index,
              feature_index,
              variation_index,
              LookupOptions {
                mask: GLOBAL_BIT_MASK,
                auto_zwnj: true,
                auto_zwj: true,
                random: false,
                per_syllable: false,
              },
            );
          }
          None => {}
        }

        'over_feature_3: for feature in map_features {
          let Ok(index) = table_index.select(feature.index);
          let Ok(feature_stage) = table_index.select(feature.stage);

          let feature_index = match index {
            Some(value) => value,
            None => continue 'over_feature_3,
          };

          match console_core_computer_concepts::Equality::from(feature_stage == stage) {
            console_core_computer_concepts::Equality::Unequal => continue 'over_feature_3,
            console_core_computer_concepts::Equality::Equal => {}
          }

          let Ok(_lookups) = self.add_lookups(
            &mut additions,
            table_index,
            feature_index,
            variation_index,
            LookupOptions {
              mask: feature.mask,
              auto_zwnj: feature.auto_zwnj,
              auto_zwj: feature.auto_zwj,
              random: feature.random,
              per_syllable: feature.per_syllable,
            },
          );
        }

        additions.sort();
        let Ok(()) = Self::collect_lookup_stage(&mut additions);
        lookups.append(&mut additions);

        let Ok(()) =
          Self::collect_lookup_stages_for_stage(lookups, output_stages, &mut pauses, stage);
      }
    }

    Ok((map_lookups, map_stages))
  }

  fn collect_lookup_stage(additions: &mut Vec<lookup_map_t>) -> Result<(), Never> {
    additions.dedup_by(
      |incoming, retained| match console_core_computer_concepts::Equality::from(
        incoming.index == retained.index,
      ) {
        console_core_computer_concepts::Equality::Unequal => false,
        console_core_computer_concepts::Equality::Equal => {
          retained.mask |= incoming.mask;
          retained.auto_zwnj &= incoming.auto_zwnj;
          retained.auto_zwj &= incoming.auto_zwj;
          true
        }
      },
    );
    Ok(())
  }

  fn collect_lookup_stages_for_stage(
    lookups: &mut Vec<lookup_map_t>,
    output_stages: &mut Vec<StageMap>,
    pauses: &mut std::iter::Peekable<std::slice::Iter<'_, stage_info_t>>,
    stage: u64,
  ) -> Result<(), Never> {
    match pauses.next_if(|pause| pause.index == stage) {
      Some(info) => {
        let Ok(last_lookup) = console_core_number_conversion::fixed_index(lookups.len());
        output_stages.push(StageMap {
          last_lookup,
          pause_func: info.pause_func,
        });
      }
      None => {}
    }

    Ok(())
  }

  fn add_lookups(
    &self,
    lookups: &mut Vec<lookup_map_t>,
    table_index: TableIndex,
    feature_index: u16,
    variation_index: Option<u32>,
    LookupOptions {
      mask,
      auto_zwnj,
      auto_zwj,
      random,
      per_syllable,
    }: LookupOptions,
  ) -> Result<Option<()>, Never> {
    let table = {
      let Ok(explicit_value) = self.face.layout_table(table_index);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    let Ok(lookup_count) = table.lookup_count();
    let feature = match variation_index {
      Some(idx) => match ({
        let Ok(explicit_value) = table.feature_substitution(idx, feature_index);
        explicit_value
      })
      .or_else(|| {
        let Ok(explicit_value) = table.feature(feature_index);
        explicit_value
      }) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      },
      None => {
        let Ok(explicit_value) = table.feature(feature_index);

        match explicit_value {
          Some(explicit_value_3) => explicit_value_3,
          None => return Ok(None),
        }
      }
    };

    let Ok(lookup_list_indices) = feature.lookup_list_indices();

    for index in lookup_list_indices {
      let index_2 = { index.get() };

      match crate::explicit_answers::LowerBound::from(
        ({
          let Ok(explicit_value) = index_2;
          explicit_value
        }) < lookup_count,
      ) {
        crate::explicit_answers::LowerBound::Below => {
          lookups.push(lookup_map_t {
            index: ({
              let Ok(explicit_value) = index_2;
              explicit_value
            }),
            auto_zwnj,
            auto_zwj,
            random,
            mask,
            per_syllable,
          });
        }
        crate::explicit_answers::LowerBound::NotBelow => {}
      }
    }

    Ok(Some(()))
  }
}
