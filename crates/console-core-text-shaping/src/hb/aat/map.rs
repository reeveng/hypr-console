use console_core_iteration::reject::*;
use crate::Feature;
use crate::explicit_answers::Flag;
use crate::hb::common::{HB_FEATURE_GLOBAL_END, HB_FEATURE_GLOBAL_START};
use alloc::vec;
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;
use console_core_never::Never;

use super::layout::*;
use crate::hb::{Shaper, Tag, hb_mask_t};

#[doc = " HB: hb_aat_map_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L33>"]
#[doc(alias = "hb_aat_map_t")]
#[derive(Default)]
pub struct AatMap {
  pub chain_flags: Vec<Vec<RangeFlags>>,
}

#[doc = " HB: hb_aat_map_t::range_flags_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L38>"]
#[derive(Copy, Clone)]
pub struct RangeFlags {
  pub flags: hb_mask_t,
  pub cluster_first: u32,
  pub cluster_last: u32,
}

#[doc = " HB: hb_aat_map_builder_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L49>"]
#[doc(alias = "hb_aat_map_builder_t")]
pub struct AatMapBuilder {
  pub current_features: Vec<FeatureInfo>,
  pub features: Vec<FeatureRange>,
  pub range_first: u64,
  pub range_last: u64,
}

impl Default for AatMapBuilder {
  fn default() -> Self {
    Self {
      range_first: ({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(HB_FEATURE_GLOBAL_START);
        migrated_value
      }),
      range_last: ({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(HB_FEATURE_GLOBAL_END);
        migrated_value
      }),
      current_features: Vec::default(),
      features: Vec::default(),
    }
  }
}

impl AatMapBuilder {
  pub fn add_feature(&mut self, face: &Shaper, feature: &Feature) -> Result<Option<()>, Never> {
    let feat = match face.aat_tables.feat.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    match Equality::from(
      feature.tag
        == ({
          let Ok(value) = Tag::new(b"aalt");
          value
        }),
    ) {
      Equality::Equal => {
        let exposes_feature = feat
          .find({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(
              FEATURE_TYPE_CHARACTER_ALTERNATIVES,
            );
            migrated_value
          })
          .is_some_and(|f| {
            let Ok(n_settings) = f.n_settings();

            n_settings != 0
          });

        match Flag::from(exposes_feature) {
          Flag::Clear => {
            return Ok(Some(()));
          }
          Flag::Set => {}
        }

        self.features.push(FeatureRange {
          start: feature.start,
          end: feature.end,
          info: FeatureInfo {
            kind: ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(
                FEATURE_TYPE_CHARACTER_ALTERNATIVES,
              );
              migrated_value
            }),
            setting: match u16::try_from(feature.value) {
              Ok(setting) => setting,
              Err(_unsupported_feature_value) => return Ok(None),
            },
            is_exclusive: true,
          },
        });
      }
      Equality::Unequal => {}
    }

    let Ok(idx) = ::console_core_number_conversion::fixed_index(
      match Ok::<_, Never>(
        match match feature_mappings.binary_search_by(|map| map.ot_feature_tag.cmp(&feature.tag))
        {
          Ok(value_) => Some(value_),
          Err(_insertion_position) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
      ) {
        Ok(idx) => idx,
      },
    );
    let mapping = match feature_mappings.get({
      let Ok(position) = console_core_number_conversion::index({
        let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>(
          match ::console_core_number_conversion::index(idx) {
            Ok(native_position_) => native_position_,
          },
        );
        native_position
      });
      position
    }) {
      Some(element) => element,
      None => return Ok(None),
    };

    let mut feature_name = feat.find({
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u16>(mapping.aat_feature_type);
      migrated_value
    });

    feature_name = feature_name.reject(|feature_record| {
      let Ok(count) = feature_record.n_settings();
      count == 0
    });

    match feature_name {
      Some(_available) => {}
      None => {
        match crate::explicit_answers::Requirements::from(
          mapping.aat_feature_type == FEATURE_TYPE_LOWER_CASE
            && mapping.selector_to_enable == FEATURE_SELECTOR_LOWER_CASE_SMALL_CAPS,
        ) {
          crate::explicit_answers::Requirements::Met => {
            feature_name = feat.find({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(FEATURE_TYPE_LETTER_CASE);
              migrated_value
            });
          }
          crate::explicit_answers::Requirements::Unmet => {}
        }
      }
    }

    match feature_name.reject(|record| {
      let Ok(count) = record.n_settings();
      count == 0
    }) {
      Some(feature_name_2) => {
        let Ok(setting) = console_core_number_conversion::wrapped::<_, u16>(
          match Equality::from(feature.value == 0) {
            Equality::Unequal => mapping.selector_to_enable,
            Equality::Equal => mapping.selector_to_disable,
          },
        );

        self.features.push(FeatureRange {
          start: feature.start,
          end: feature.end,
          info: FeatureInfo {
            kind: ({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(mapping.aat_feature_type);
              migrated_value
            }),
            setting,
            is_exclusive: feature_name_2.is_exclusive(),
          },
        });
      }
      None => {}
    }

    Ok(Some(()))
  }

  pub fn compile(&mut self, face: &Shaper, m: &mut AatMap) -> Result<(), Never> {
    let mut feature_events = vec![];

    for feature in &self.features {
      match Equality::from(feature.start == feature.end) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      feature_events.push(FeatureEvent {
        index: ({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(feature.start);
          migrated_value
        }),
        start: true,
        feature: feature.info,
      });

      feature_events.push(FeatureEvent {
        index: ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(feature.end);
          migrated_value
        }),
        start: false,
        feature: feature.info,
      });
    }

    feature_events.sort_by_key(|event| (event.index, event.start));

    feature_events.push(FeatureEvent {
      index: ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(u32::MAX);
        migrated_value
      }),
      start: false,
      feature: FeatureInfo::default(),
    });

    let mut active_features = vec![];
    let mut last_index = 0;

    for event in &feature_events {
      match Equality::from(event.index == last_index) {
        Equality::Unequal => {
          self.current_features.clone_from(&active_features);
          self.range_first = last_index;
          self.range_last = event.index.wrapping_sub(1);

          match crate::explicit_answers::Emptiness::from(self.current_features.is_empty()) {
            crate::explicit_answers::Emptiness::NonEmpty => {
              let feature_key = |feature: &FeatureInfo| {
                let selector = match Flag::from(feature.is_exclusive) {
                  Flag::Set => 0,
                  Flag::Clear => feature.setting & !1,
                };

                (feature.kind, selector)
              };
              self.current_features.sort_by_key(feature_key);
              self
                .current_features
                .dedup_by_key(|feature| feature_key(feature));
            }
            crate::explicit_answers::Emptiness::Empty => {}
          }

          let Ok(_flags) = super::layout_morx_table::compile_flags(face, self, m);
          last_index = event.index;
        }
        Equality::Equal => {}
      }

      match Flag::from(event.start) {
        Flag::Set => {
          active_features.push(event.feature);
        }
        Flag::Clear => {
          let Ok(()) = expire_feature(&mut active_features, event.feature);
        }
      }
    }

    for chain_flags in &mut m.chain_flags {
      match chain_flags.last_mut() {
        Some(last) => {
          last.cluster_last = HB_FEATURE_GLOBAL_END;
        }
        None => {}
      }
    }

    Ok(())
  }
}

#[doc = " HB: hb_aat_map_builder_t::feature_info_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L63>"]
#[derive(Copy, Clone, PartialEq, Eq, Default)]
pub struct FeatureInfo {
  pub kind: u16,
  pub setting: u16,
  pub is_exclusive: bool,
}

#[doc = " HB: hb_aat_map_builder_t::feature_range_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L88>"]
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct FeatureRange {
  pub info: FeatureInfo,
  pub start: u32,
  pub end: u32,
}

#[doc = " HB: hb_aat_map_builder_t::feature_event_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-map.hh#L96>"]
#[derive(Copy, Clone, Eq, PartialEq)]
struct FeatureEvent {
  pub index: u64,
  pub start: bool,
  pub feature: FeatureInfo,
}

fn expire_feature(active: &mut Vec<FeatureInfo>, expired: FeatureInfo) -> Result<(), Never> {
  let mut tail = active.iter_mut().skip_while(|current| **current != expired);
  let mut previous = match tail.next() {
    Some(first) => first,
    None => return Ok(()),
  };

  for next in tail {
    core::mem::swap(previous, next);
    previous = next;
  }

  let _expired_feature = active.pop();
  Ok(())
}
