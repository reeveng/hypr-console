use crate::explicit_answers::{
  Alternatives, BlockList, LowerBound, MarkClass, Presence, Requirements, UpperBound,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::buffer::GlyphPropsFlags;
use super::ot_layout::TableIndex;
use super::{common::TagExt, set_digest::hb_set_digest_t};
use crate::hb::Tag;
use crate::hb::ot_layout_gsubgpos::{BinaryCache, MappingCache};
use crate::hb::tables::TableRanges;
use alloc::vec::Vec;
use console_core_font_reading::tables::layout::{ClassRangeRecord, RangeRecord};
use console_core_font_reading::types::GlyphId16;
use console_core_font_reading::{
  FontData, FontRef, ReadError, ResolveOffset, TableProvider,
  tables::{
    gdef::Gdef,
    gpos::{AnchorTable, DeviceOrVariationIndex, Gpos},
    gsub::{ClassDef, FeatureList, FeatureVariations, Gsub, ScriptList},
    layout::{Feature, LangSys, Script},
    varc::{Condition, CoverageTable},
    variations::{DeltaSetIndex, ItemVariationStore},
  },
  types::{BigEndian, F2Dot14, GlyphId, Offset32},
};
use lookup::{LookupCache, LookupInfo};

pub mod contextual;
pub mod gpos;
pub mod gsub;
pub mod lookup;

pub struct OtCache {
  pub gsub: LookupCache,
  pub gpos: LookupCache,
  pub gdef_glyph_props_cache: MappingCache,
  pub gdef_mark_set_digests: Vec<hb_set_digest_t>,
}

impl OtCache {
  #[must_use]
  pub fn new<'a>(font: &impl TableProvider<'a>) -> Result<Self, Never> {
    let gsub = match font.gsub().map(|t| {
      let Ok(explicit_value) = LookupCache::new(&t);
      explicit_value
    }) {
      Ok(value) => value,
      Err(_missing_gsub_table) => Default::default(),
    };
    let gpos = match font.gpos().map(|t| {
      let Ok(explicit_value) = LookupCache::new(&t);
      explicit_value
    }) {
      Ok(value) => value,
      Err(_missing_gpos_table) => Default::default(),
    };
    let gdef_mark_set_digests = match font.gdef() {
      Ok(gdef) => match gdef.mark_glyph_sets_def() {
        Ok(Some(mark_sets)) => {
          let mut digests = Vec::new();
          digests.extend(
            ({
              let items = {
                let Ok(array) = mark_sets.coverages();
                let Ok(items) = array.iter();
                items
              };
              items
            })
            .map(|set| {
              match match set {
                Ok(value) => Some(value),
                Err(_invalid_coverage) => None,
              }
              .map(|coverage| {
                let Ok(explicit_value) = hb_set_digest_t::from_coverage(&coverage);
                explicit_value
              }) {
                Some(found_value) => found_value,
                None => Default::default(),
              }
            }),
          );
          digests
        }
        Ok(None) => Vec::new(),
        Err(_missing_mark_sets) => Vec::new(),
      },
      Err(_missing_glyph_definition) => Vec::new(),
    };

    Ok(Self {
      gsub,
      gpos,
      gdef_glyph_props_cache: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
      gdef_mark_set_digests,
    })
  }
}

#[derive(Clone)]
pub struct GsubTable<'a> {
  pub table: Gsub<'a>,
  pub lookups: &'a LookupCache,
}

impl crate::hb::ot_layout::LayoutTable for GsubTable<'_> {
  const INDEX: TableIndex = TableIndex::Substitution;
  const IN_PLACE: bool = false;

  fn get_lookup(&self, index: u16) -> Option<&LookupInfo> {
    let Ok(explicit_value) = self.lookups.get(&self.table, index);
    explicit_value
  }
}

#[derive(Clone)]
pub struct GposTable<'a> {
  pub table: Gpos<'a>,
  pub lookups: &'a LookupCache,
}

impl crate::hb::ot_layout::LayoutTable for GposTable<'_> {
  const INDEX: TableIndex = TableIndex::Positioning;
  const IN_PLACE: bool = true;

  fn get_lookup(&self, index: u16) -> Option<&LookupInfo> {
    let Ok(explicit_value) = self.lookups.get(&self.table, index);
    explicit_value
  }
}

#[derive(Clone, Default)]
pub struct GdefTable<'a> {
  pub(crate) table: Option<Gdef<'a>>,
  classes: Option<ClassDef<'a>>,
  mark_classes: Option<ClassDef<'a>>,
  mark_sets: Option<(FontData<'a>, &'a [BigEndian<Offset32>])>,
}

impl<'a> GdefTable<'a> {
  #[must_use]
  fn new(gdef: Gdef<'a>) -> Result<Self, Never> {
    let classes = match gdef.glyph_class_def() {
      Ok(value) => Some(value),
      Err(_invalid_class_definition) => None,
    }
    .flatten();
    let mark_classes = match gdef.mark_attach_class_def() {
      Ok(value) => Some(value),
      Err(_invalid_class_definition) => None,
    }
    .flatten();
    let mark_sets = match gdef.mark_glyph_sets_def() {
      Ok(value) => Some(value),
      Err(_missing_mark_sets) => None,
    }
    .flatten()
    .map(|sets| {
      (
        ({
          let Ok(data) = sets.offset_data();
          data
        }),
        ({
          let Ok(value) = sets.coverage_offsets();
          value
        }),
      )
    });

    Ok(Self {
      table: Some(gdef),
      classes,
      mark_classes,
      mark_sets,
    })
  }
}

#[derive(Clone)]
pub struct OtTables<'a> {
  pub gsub: Option<GsubTable<'a>>,
  pub gpos: Option<GposTable<'a>>,
  pub gdef: GdefTable<'a>,
  pub gdef_glyph_props_cache: &'a MappingCache,
  pub gdef_mark_set_digests: &'a [hb_set_digest_t],
  pub coords: &'a [F2Dot14],
  pub var_store: Option<ItemVariationStore<'a>>,
  pub feature_variations: [Option<u32>; 2],
}

impl<'a> OtTables<'a> {
  #[must_use]
  pub fn new(
    font: &FontRef<'a>,
    cache: &'a OtCache,
    table_offsets: &TableRanges,
    coords: &'a [F2Dot14],
    feature_variations: [Option<u32>; 2],
  ) -> Result<Self, Never> {
    let gsub = ({
      let Ok(explicit_value) = table_offsets.gsub.resolve_table(font);
      explicit_value
    })
    .map(|table| GsubTable {
      table,
      lookups: &cache.gsub,
    });
    let gpos = ({
      let Ok(explicit_value) = table_offsets.gpos.resolve_table(font);
      explicit_value
    })
    .map(|table| GposTable {
      table,
      lookups: &cache.gpos,
    });
    let coords_2 = match Alternatives::from(coords.iter().any(|coord| *coord != F2Dot14::ZERO)) {
      Alternatives::Any => coords,
      Alternatives::None => &[],
    };
    let gdef = {
      let Ok(explicit_value) = is_gdef_blocklisted(crate::arguments::LayoutTableSizes {
        gdef_len: {
          let Ok(explicit_value) = table_offsets.gdef.len();
          explicit_value
        },
        gsub_len: {
          let Ok(explicit_value) = table_offsets.gsub.len();
          explicit_value
        },
        gpos_len: {
          let Ok(explicit_value) = table_offsets.gpos.len();
          explicit_value
        },
      });

      match explicit_value {
        BlockList::Blocked => GdefTable::default(),
        BlockList::Permitted => match ({
          let Ok(explicit_value_2) = table_offsets.gdef.resolve_table(font);
          explicit_value_2
        })
        .map(|explicit_argument_0| {
          let Ok(explicit_value_3) = GdefTable::new(explicit_argument_0);
          explicit_value_3
        }) {
          Some(found_value) => found_value,
          None => Default::default(),
        },
      }
    };
    let var_store = match coords_2 {
      [_, ..] => gdef.table.as_ref().and_then(|gdef_2| {
        match gdef_2.item_var_store() {
          Ok(value__) => Some(value__),
          Err(_unreadable_font_data_) => None,
        }
        .flatten()
      }),
      [] => None,
    };

    Ok(Self {
      gsub,
      gpos,
      gdef,
      gdef_glyph_props_cache: &cache.gdef_glyph_props_cache,
      gdef_mark_set_digests: &cache.gdef_mark_set_digests,
      var_store,
      coords: coords_2,
      feature_variations,
    })
  }

  #[must_use]
  pub fn from_tables(
    font: &impl TableProvider<'a>,
    cache: &'a OtCache,
    coords: &'a [F2Dot14],
    feature_variations: [Option<u32>; 2],
  ) -> Result<Self, Never> {
    let gsub = match font.gsub() {
      Ok(value) => Some(value),
      Err(_missing_gsub_table) => None,
    }
    .map(|table| GsubTable {
      table,
      lookups: &cache.gsub,
    });
    let gpos = match font.gpos() {
      Ok(value) => Some(value),
      Err(_missing_gpos_table) => None,
    }
    .map(|table| GposTable {
      table,
      lookups: &cache.gpos,
    });
    let coords_2 = match Alternatives::from(coords.iter().any(|coord| *coord != F2Dot14::ZERO)) {
      Alternatives::Any => coords,
      Alternatives::None => &[],
    };
    let gdef = match font.gdef() {
      Ok(gdef) => {
        let gsub_len = match gsub.as_ref().map(|t| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(table_offset_data) = t.table.offset_data();
            let Ok(value) = table_offset_data.len();
            value
          });
          migrated_value
        }) {
          Some(present) => present,
          None => 0,
        };
        let gpos_len = match gpos.as_ref().map(|t| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(table_offset_data_2) = t.table.offset_data();
            let Ok(value) = table_offset_data_2.len();
            value
          });
          migrated_value
        }) {
          Some(present) => present,
          None => 0,
        };

        {
          let Ok(explicit_value) = is_gdef_blocklisted(crate::arguments::LayoutTableSizes {
            gdef_len: {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
                let Ok(gdef_offset_data) = gdef.offset_data();
                let Ok(value) = gdef_offset_data.len();
                value
              });
              migrated_value
            },
            gsub_len,
            gpos_len,
          });

          match explicit_value {
            BlockList::Blocked => GdefTable::default(),
            BlockList::Permitted => {
              let Ok(explicit_value_2) = GdefTable::new(gdef);
              explicit_value_2
            }
          }
        }
      }
      Err(_missing_gdef_table) => GdefTable::default(),
    };
    let var_store = match coords_2 {
      [_, ..] => gdef.table.as_ref().and_then(|gdef_2| {
        match gdef_2.item_var_store() {
          Ok(value__) => Some(value__),
          Err(_unreadable_font_data_) => None,
        }
        .flatten()
      }),
      [] => None,
    };

    Ok(Self {
      gsub,
      gpos,
      gdef,
      gdef_glyph_props_cache: &cache.gdef_glyph_props_cache,
      gdef_mark_set_digests: &cache.gdef_mark_set_digests,
      var_store,
      coords: coords_2,
      feature_variations,
    })
  }

  #[must_use]
  pub fn has_glyph_classes(&self) -> Result<Presence, Never> {
    Ok(Presence::from(self.gdef.classes.is_some()))
  }

  #[must_use]
  pub fn glyph_class(&self, glyph_id: u32) -> Result<u16, Never> {
    Ok(
      self
        .gdef
        .classes
        .as_ref()
        .map_or(0, |class_def| class_def.get(glyph_id)),
    )
  }

  #[must_use]
  pub fn glyph_mark_attachment_class(&self, glyph_id: u32) -> Result<u16, Never> {
    Ok(
      self
        .gdef
        .mark_classes
        .as_ref()
        .map_or(0, |class_def| class_def.get(glyph_id)),
    )
  }

  #[must_use]
  pub(crate) fn glyph_props(&self, glyph: GlyphId) -> Result<u16, Never> {
    let Ok(glyph_2) = glyph.to_u32();

    {
      let Ok(explicit_value) = self.gdef_glyph_props_cache.get(glyph_2);

      match explicit_value {
        Some(props) => {
          return console_core_number_conversion::wrapped::<_, u16>(props);
        }
        None => {}
      }
    }

    let props = {
      let Ok(explicit_value) = self.glyph_class(glyph_2);

      match explicit_value {
        1 => GlyphPropsFlags::BASE_GLYPH.bits(),
        2 => GlyphPropsFlags::LIGATURE.bits(),
        3 => {
          let Ok(class) = self.glyph_mark_attachment_class(glyph_2);
          u16::wrapping_shl(class, 8_u32) | GlyphPropsFlags::MARK.bits()
        }
        _ => 0,
      }
    };

    let Ok(()) = self
      .gdef_glyph_props_cache
      .set(crate::arguments::CacheMapping {
        key: glyph_2,
        value: {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(props);
          migrated_value
        },
      });

    Ok(props)
  }

  #[inline(never)]
  #[must_use]
  pub fn is_mark_glyph_gdef(&self, glyph_id: u32, set_index: u16) -> Result<MarkClass, Never> {
    Ok(MarkClass::from(
      self
        .gdef
        .mark_sets
        .as_ref()
        .and_then(|(data, offsets)| {
          Some((
            data,
            ({
              let checked_value = offsets.get({
                let Ok(position) = console_core_number_conversion::index({
                  let Ok(migrated_value) =
                    console_core_number_conversion::wrapped::<_, u64>(set_index);
                  migrated_value
                });
                position
              })?;
              let Ok(value) = checked_value.get();
              value
            }),
          ))
        })
        .and_then(
          |(data, offset)| match (offset).resolve::<CoverageTable>(*data) {
            Ok(value_) => Some(value_),
            Err(_unreadable_font_data) => None,
          },
        )
        .is_some_and(|coverage| coverage.get(glyph_id).is_some()),
    ))
  }

  #[inline(always)]
  #[must_use]
  pub fn is_mark_glyph(&self, glyph_id: u32, set_index: u16) -> Result<MarkClass, Never> {
    Ok(MarkClass::from(
      match crate::explicit_answers::PatternMatch::from(
        self
          .gdef_mark_set_digests
          .get({
            let Ok(position) = console_core_number_conversion::index({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u64>(set_index);
              migrated_value
            });
            position
          })
          .is_some_and(|digest| {
            let Ok(may_have) = digest.may_have(glyph_id);

            matches!(may_have, crate::explicit_answers::PossibleMember::Possible)
          }),
      ) {
        crate::explicit_answers::PatternMatch::Matched => {
          let Ok(is_mark_glyph_gdef) = self.is_mark_glyph_gdef(glyph_id, set_index);

          matches!(is_mark_glyph_gdef, MarkClass::Mark)
        }
        crate::explicit_answers::PatternMatch::Mismatched => false,
      },
    ))
  }

  #[must_use]
  pub fn table_data(&self, table_index: TableIndex) -> Result<Option<&'a [u8]>, Never> {
    Ok(
      match Equality::from(table_index == TableIndex::Substitution) {
        Equality::Equal => self.gsub.as_ref().map(|t| {
          let Ok(data) = t.table.offset_data();
          let Ok(bytes) = data.as_bytes();
          bytes
        }),
        Equality::Unequal => self.gpos.as_ref().map(|t| {
          let Ok(data) = t.table.offset_data();
          let Ok(bytes) = data.as_bytes();
          bytes
        }),
      },
    )
  }

  #[must_use]
  pub fn table_data_and_lookup(
    &self,
    table_index: TableIndex,
    lookup_index: u16,
  ) -> Result<Option<(&'a [u8], &'a LookupInfo)>, Never> {
    Ok(
      match Equality::from(table_index == TableIndex::Substitution) {
        Equality::Equal => {
          let table = match self.gsub.as_ref() {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          Some((
            {
              let Ok(value) = ({
                let Ok(value) = table.table.offset_data();
                value
              })
              .as_bytes();
              value
            },
            (match table.lookups.get(&table.table, lookup_index) {
              Ok(Some(explicit_value)) => explicit_value,
              Ok(None) => return Ok(None),
            }),
          ))
        }
        Equality::Unequal => {
          let table = match self.gpos.as_ref() {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          Some((
            {
              let Ok(value) = ({
                let Ok(value) = table.table.offset_data();
                value
              })
              .as_bytes();
              value
            },
            (match table.lookups.get(&table.table, lookup_index) {
              Ok(Some(explicit_value)) => explicit_value,
              Ok(None) => return Ok(None),
            }),
          ))
        }
      },
    )
  }

  #[must_use]
  pub(super) fn resolve_anchor(&self, anchor: &AnchorTable) -> Result<(f32, f32), Never> {
    let Ok(x_coordinate) = anchor.x_coordinate();
    let mut x = f32::from(x_coordinate);
    let Ok(y_coordinate) = anchor.y_coordinate();
    let mut y = f32::from(y_coordinate);

    match self.var_store.as_ref() {
      Some(vs) => {
        let delta = |val: Result<Option<DeviceOrVariationIndex<'_>>, ReadError>| match val {
          Ok(Some(DeviceOrVariationIndex::VariationIndex(varix))) => {
            let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_f64({
              let Ok(outer) = varix.delta_set_outer_index();
              let Ok(inner) = varix.delta_set_inner_index();

              match vs.compute_float_delta(DeltaSetIndex { outer, inner }, self.coords) {
                Ok(value) => value,
                Err(_unavailable_delta) => Default::default(),
              }
              .to_f64()
            });
            _converted_number
          }
          Ok(Some(DeviceOrVariationIndex::Device(_))) | Ok(None) => 0.0,
          Err(_unreadable_device) => 0.0,
        };
        x += delta(anchor.x_device());
        y += delta(anchor.y_device());
      }
      None => {}
    }

    Ok((x, y))
  }
}

pub enum LayoutTable<'a> {
  Gsub(Gsub<'a>),
  Gpos(Gpos<'a>),
}

impl<'a> LayoutTable<'a> {
  #[must_use]
  fn script_list(&self) -> Result<Option<ScriptList<'a>>, Never> {
    Ok(match self {
      Self::Gsub(gsub) => match gsub.script_list() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
      Self::Gpos(gpos) => match gpos.script_list() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
    })
  }

  #[must_use]
  fn feature_list(&self) -> Result<Option<FeatureList<'a>>, Never> {
    Ok(match self {
      Self::Gsub(gsub) => match gsub.feature_list() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
      Self::Gpos(gpos) => match gpos.feature_list() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
    })
  }

  #[must_use]
  fn feature_variations(&self) -> Result<Option<FeatureVariations<'a>>, Never> {
    Ok(
      match match self {
        Self::Gsub(gsub) => gsub.feature_variations(),
        Self::Gpos(gpos) => gpos.feature_variations(),
      } {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .flatten(),
    )
  }

  #[must_use]
  fn script(&self, index: u16) -> Result<Option<Script<'a>>, Never> {
    Ok(
      match (match self.script_list() {
        Ok(Some(explicit_value)) => explicit_value,
        Ok(None) => return Ok(None),
      })
      .get(index)
      {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .map(|script| script.element),
    )
  }

  #[must_use]
  fn langsys_index(&self, script_index: u16, tag: Tag) -> Result<Option<u16>, Never> {
    let script = {
      let Ok(explicit_value) = self.script(script_index);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    Ok(script.lang_sys_index_for_tag(tag))
  }

  #[must_use]
  fn langsys(
    &self,
    script_index: u16,
    langsys_index: Option<u16>,
  ) -> Result<Option<LangSys<'a>>, Never> {
    let script = {
      let Ok(explicit_value) = self.script(script_index);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    Ok(match langsys_index {
      Some(index) => {
        let Ok(lang_sys_records) = script.lang_sys_records();
        let record = match lang_sys_records.font_record(u64::from(index)) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        };

        match record.lang_sys({
          let Ok(value) = script.offset_data();
          value
        }) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
      }
      None => match script.default_lang_sys() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .flatten(),
    })
  }

  #[must_use]
  pub(crate) fn feature(&self, index: u16) -> Result<Option<Feature<'a>>, Never> {
    Ok(
      match (match self.feature_list() {
        Ok(Some(explicit_value)) => explicit_value,
        Ok(None) => return Ok(None),
      })
      .get(index)
      {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .map(|feature| feature.element),
    )
  }

  #[must_use]
  fn feature_tag(&self, index: u16) -> Result<Option<Tag>, Never> {
    Ok(
      match (match self.feature_list() {
        Ok(Some(explicit_value)) => explicit_value,
        Ok(None) => return Ok(None),
      })
      .get(index)
      {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .map(|feature| feature.tag),
    )
  }

  #[must_use]
  pub(crate) fn feature_variation_index(&self, coords: &[F2Dot14]) -> Result<Option<u32>, Never> {
    let feature_variations = {
      let Ok(explicit_value) = self.feature_variations();

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let Ok(feature_variation_records) = feature_variations.feature_variation_records();

    for (index, rec) in feature_variation_records.iter().enumerate() {
      let Ok(condition_set_offset) = rec.condition_set_offset();

      match Equality::from(
        condition_set_offset.nullness() == Ok(console_core_font_reading::types::Nullness::Null),
      ) {
        Equality::Equal => {
          return Ok(Some({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(index);
            migrated_value
          }));
        }
        Equality::Unequal => {}
      }

      let Ok(data) = feature_variations.offset_data();
      let condition_set = match rec.condition_set(data) {
        Ok(Some(conditions)) => conditions,
        Ok(None) => continue,
        Err(_invalid_conditions) => continue,
      };

      match Requirements::from(
        ({
          let Ok(conditions) = condition_set.conditions();
          let Ok(value) = conditions.iter();
          value
        })
        .filter_map(Result::ok)
        .all(|cond| match cond {
          Condition::Format1AxisRange(format1) => {
            let coord = match coords
              .get({
                let Ok(position) = console_core_number_conversion::index({
                  let Ok(axis_index) = format1.axis_index();
                  let Ok(migrated_value) =
                    console_core_number_conversion::wrapped::<_, u64>(axis_index);
                  migrated_value
                });
                position
              })
              .copied()
            {
              Some(found_value) => found_value,
              None => Default::default(),
            };
            let Ok(filter_range_min_value) = format1.filter_range_min_value();

            coord >= filter_range_min_value
              && coord
                <= ({
                  let Ok(explicit_value) = format1.filter_range_max_value();
                  explicit_value
                })
          }
          Condition::Format2VariableValue(_)
          | Condition::Format3And(_)
          | Condition::Format4Or(_)
          | Condition::Format5Negate(_) => false,
        }),
      ) {
        Requirements::Met => {
          return Ok(Some({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(index);
            migrated_value
          }));
        }
        Requirements::Unmet => {}
      }
    }

    Ok(None)
  }

  #[must_use]
  pub(crate) fn feature_substitution(
    &self,
    variation_index: u32,
    feature_index: u16,
  ) -> Result<Option<Feature<'a>>, Never> {
    let feature_variations = {
      let Ok(explicit_value) = self.feature_variations();

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let Ok(feature_variation_records) = feature_variations.feature_variation_records();
    let record = match feature_variation_records.font_record(u64::from(variation_index)) {
      Ok(explicit_value) => explicit_value,
      Err(_out_of_bounds) => return Ok(None),
    };
    let subst_table = match match match record.feature_table_substitution({
      let Ok(value) = feature_variations.offset_data();
      value
    }) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(subst_records) = subst_table.substitutions();

    Ok(
      match subst_records.binary_search_by_key(&feature_index, |subst| {
        let Ok(subst_feature_index) = subst.feature_index();

        subst_feature_index
      }) {
        Ok(ix) => match {
          let checked_value = match subst_records.font_record(ix) {
            Ok(explicit_value) => explicit_value,
            Err(_out_of_bounds) => return Ok(None),
          };
          checked_value
        }
        .alternate_feature({
          let Ok(value) = subst_table.offset_data();
          value
        }) {
          Ok(value) => Some(value),
          Err(_invalid_record) => None,
        },
        Err(_insertion_point) => None,
      },
    )
  }

  #[must_use]
  pub(crate) fn feature_index(&self, tag: Tag) -> Result<Option<u16>, Never> {
    let list = {
      let Ok(explicit_value) = self.feature_list();

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let Ok(feature_records) = list.feature_records();

    for (index, feature) in feature_records.iter().enumerate() {
      let Ok(feature_tag) = feature.feature_tag();

      match Equality::from(feature_tag == tag) {
        Equality::Equal => {
          return Ok(Some({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(index);
            migrated_value
          }));
        }
        Equality::Unequal => {}
      }
    }

    Ok(None)
  }

  #[must_use]
  pub(crate) fn lookup_count(&self) -> Result<u16, Never> {
    Ok(match self {
      Self::Gsub(gsub) => {
        let explicit_value = match gsub.lookup_list().map(|list| {
          let Ok(lookup_count) = list.lookup_count();

          lookup_count
        }) {
          Ok(value) => value,
          Err(_invalid_lookup) => Default::default(),
        };
        explicit_value
      }
      Self::Gpos(gpos) => {
        let explicit_value = match gpos.lookup_list().map(|list| {
          let Ok(lookup_count) = list.lookup_count();

          lookup_count
        }) {
          Ok(value) => value,
          Err(_invalid_lookup) => Default::default(),
        };
        explicit_value
      }
    })
  }

  #[doc = " Returns true + index and tag of the first found script tag in the given GSUB or GPOS table"]
  #[doc = " or false + index and tag if falling back to a default script."]
  #[must_use]
  pub(crate) fn select_script(
    &self,
    script_tags: &[Tag],
  ) -> Result<Option<(bool, u16, Tag)>, Never> {
    let selected = match (match self.script_list() {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    })
    .select(script_tags)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some((!selected.is_fallback, selected.index, selected.tag)))
  }

  #[doc = " Returns the index of the first found language tag in the given GSUB or GPOS table,"]
  #[doc = " underneath the specified script index."]
  #[must_use]
  pub(crate) fn select_script_language(
    &self,
    script_index: u16,
    lang_tags: &[Tag],
  ) -> Result<Option<u16>, Never> {
    for &tag in lang_tags {
      {
        let Ok(explicit_value) = self.langsys_index(script_index, tag);

        match explicit_value {
          Some(index) => {
            return Ok(Some(index));
          }
          None => {}
        }
      }
    }

    {
      let Ok(explicit_value) = self.langsys_index(script_index, Tag::default_language());

      match explicit_value {
        Some(index) => {
          return Ok(Some(index));
        }
        None => {}
      }
    }

    Ok(None)
  }

  #[doc = " Returns the index and tag of a required feature in the given GSUB or GPOS table,"]
  #[doc = " underneath the specified script and language."]
  #[must_use]
  pub(crate) fn get_required_language_feature(
    &self,
    script_index: u16,
    lang_index: Option<u16>,
  ) -> Result<Option<(u16, Tag)>, Never> {
    let sys = {
      let Ok(explicit_value) = self.langsys(script_index, lang_index);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let Ok(idx) = sys.required_feature_index();

    match idx {
      0xFFFF => return Ok(None),
      _ => {}
    }

    let tag = {
      let Ok(explicit_value) = self.feature_tag(idx);

      match explicit_value {
        Some(explicit_value_3) => explicit_value_3,
        None => return Ok(None),
      }
    };

    Ok(Some((idx, tag)))
  }

  #[doc = " Returns the index of a given feature tag in the given GSUB or GPOS table,"]
  #[doc = " underneath the specified script and language."]
  #[must_use]
  pub(crate) fn find_language_feature(
    &self,
    script_index: u16,
    lang_index: Option<u16>,
    feature_tag: Tag,
  ) -> Result<Option<u16>, Never> {
    Ok(
      (match self.langsys(script_index, lang_index) {
        Ok(Some(explicit_value)) => explicit_value,
        Ok(None) => return Ok(None),
      })
      .feature_index_for_tag(
        &(match self.feature_list() {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        }),
        feature_tag,
      ),
    )
  }
}

#[must_use]
fn coverage_index(
  coverage: Result<CoverageTable, ReadError>,
  gid: GlyphId,
) -> Result<Option<u16>, Never> {
  Ok(
    match coverage {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    }
    .and_then(|coverage_2| coverage_2.get(gid)),
  )
}

#[must_use]
fn coverage_index_cached(
  coverage: impl Fn(GlyphId) -> Option<u16>,
  gid: GlyphId,
  cache: &MappingCache,
) -> Result<Option<u16>, Never> {
  let key = u32::from(gid);
  let Ok(cached) = cache.get(key);

  match cached {
    Some(MappingCache::MAX_VALUE) => return Ok(None),
    Some(value) => {
      let Ok(index) = console_core_number_conversion::wrapped::<_, u16>(value);
      return Ok(Some(index));
    }
    None => {}
  }

  let index = coverage(gid);
  let value = match index {
    None => MappingCache::MAX_VALUE,
    Some(position) => {
      let value = u32::from(position);

      match LowerBound::from(value < MappingCache::MAX_VALUE) {
        LowerBound::Below => value,
        LowerBound::NotBelow => return Ok(index),
      }
    }
  };
  let Ok(()) = cache.set(crate::arguments::CacheMapping { key, value });
  Ok(index)
}

#[must_use]
fn coverage_binary_cached(
  coverage: impl Fn(GlyphId) -> Option<u16>,
  gid: GlyphId,
  cache: &BinaryCache,
) -> Result<Option<()>, Never> {
  let Ok(explicit_value) = cache.get(<u32 as ::core::convert::From<
    ::console_core_font_reading::types::GlyphId,
  >>::from(gid));

  Ok(match explicit_value {
    Some(index) => match Equality::from(index == BinaryCache::MAX_VALUE) {
      Equality::Equal => None,
      Equality::Unequal => Some(()),
    },
    None => {
      let index = coverage(gid);

      match Presence::from(index.is_some()) {
        Presence::Present => {
          let Ok(()) = cache.set(crate::arguments::CacheMapping {
            key:
              <u32 as ::core::convert::From<::console_core_font_reading::types::GlyphId>>::from(
                gid,
              ),
            value: 0,
          });
          Some(())
        }
        Presence::Absent => {
          let Ok(()) = cache.set(crate::arguments::CacheMapping {
            key:
              <u32 as ::core::convert::From<::console_core_font_reading::types::GlyphId>>::from(
                gid,
              ),
            value: BinaryCache::MAX_VALUE,
          });
          None
        }
      }
    }
  })
}

#[must_use]
fn covered(
  coverage: Result<CoverageTable, ReadError>,
  gid: GlyphId,
) -> Result<crate::explicit_answers::Coverage, Never> {
  Ok(crate::explicit_answers::Coverage::from(
    ({
      let Ok(explicit_value) = coverage_index(coverage, gid);
      explicit_value
    })
    .is_some(),
  ))
}

#[must_use]
fn glyph_class(class_def: Result<ClassDef, ReadError>, gid: GlyphId) -> Result<u16, Never> {
  Ok(match class_def.map(|class_def_2| class_def_2.get(gid)) {
    Ok(value) => value,
    Err(_invalid_class_definition) => Default::default(),
  })
}

#[must_use]
fn glyph_class_cached(
  class_def: impl Fn(GlyphId) -> u16,
  gid: GlyphId,
  cache: &MappingCache,
) -> Result<u16, Never> {
  let Ok(explicit_value) = cache.get(<u32 as ::core::convert::From<
    ::console_core_font_reading::types::GlyphId,
  >>::from(gid));

  Ok(match explicit_value {
    Some(index) => {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(index);
      migrated_value
    }
    None => {
      let index = class_def(gid);
      let Ok(()) = cache.set(crate::arguments::CacheMapping {
        key: <u32 as ::core::convert::From<::console_core_font_reading::types::GlyphId>>::from(
          gid,
        ),
        value: {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(index);
          migrated_value
        },
      });
      index
    }
  })
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct CoverageInfo {
  pub offset: u16,
  pub format: u16,
  pub count: u16,
}

impl CoverageInfo {
  #[must_use]
  pub fn new(parent_data: &FontData, offset: u16) -> Result<Option<Self>, Never> {
    match offset {
      0 => return Ok(None),
      _ => {}
    }

    let format = match match parent_data.read_at::<u16>({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(offset);
      migrated_value
    }) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    match Requirements::from(format != 1 && format != 2) {
      Requirements::Met => return Ok(None),
      Requirements::Unmet => {}
    }

    let count = match match parent_data.read_at::<u16>(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(offset);
        migrated_value
      })
      .wrapping_add(2),
    ) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(Self {
      offset,
      format,
      count,
    }))
  }

  #[must_use]
  pub fn index(&self, parent_data: &FontData, gid: GlyphId) -> Result<Option<u16>, Never> {
    match self.offset {
      0 => return Ok(None),
      _ => {}
    }

    let Ok(gid_2) = gid.to_u32();
    let data_offset = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.offset);
      migrated_value
    })
    .wrapping_add(4);
    let len = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.count);
      migrated_value
    };

    Ok(match self.format {
      1 => {
        let glyphs = match match parent_data.read_array::<BigEndian<GlyphId16>>(
          (data_offset)
            ..((::core::num::Wrapping(data_offset)
              + ::core::num::Wrapping(u64::wrapping_mul(len, 2)))
            .0),
        ) {
          Ok(value) => Some(value),
          Err(_invalid_record) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        match glyphs.binary_search_by_key(&gid_2, |g| {
          let Ok(value) = ({
            let Ok(value) = g.get();
            value
          })
          .to_u32();
          value
        }) {
          Ok(value__) => Some(value__),
          Err(_insertion_position) => None,
        }
        .map(|idx| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(idx);
          migrated_value
        })
      }
      _ => {
        use core::cmp::Ordering;
        let records = match match parent_data.read_array::<RangeRecord>(
          (data_offset)
            ..((::core::num::Wrapping(data_offset)
              + ::core::num::Wrapping(
                (::core::num::Wrapping(len)
                  * ::core::num::Wrapping({
                    let Ok(width) =
                      console_core_number_conversion::fixed_index(size_of::<RangeRecord>());
                    width
                  }))
                .0,
              ))
            .0),
        ) {
          Ok(value) => Some(value),
          Err(_invalid_record) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        match records.binary_search_by(|rec| {
          match LowerBound::from(
            ({
              let Ok(end_glyph_id) = rec.end_glyph_id();
              let Ok(value) = end_glyph_id.to_u32();
              value
            }) < (gid_2),
          ) {
            LowerBound::Below => Ordering::Less,
            LowerBound::NotBelow => {
              match UpperBound::from(
                ({
                  let Ok(value) = ({
                    let Ok(explicit_value) = rec.start_glyph_id();
                    explicit_value
                  })
                  .to_u32();
                  value
                }) > (gid_2),
              ) {
                UpperBound::Above => Ordering::Greater,
                UpperBound::NotAbove => Ordering::Equal,
              }
            }
          }
        }) {
          Ok(value__) => Some(value__),
          Err(_insertion_position) => None,
        }
        .and_then(|idx| {
          let Ok(position) = console_core_number_conversion::index(idx);
          records.get(position)
        })
        .map(|rec| {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u16>(u32::wrapping_sub(
              u32::wrapping_add(
                {
                  let Ok(start_coverage_index) = rec.start_coverage_index();
                  let Ok(migrated_value) =
                    console_core_number_conversion::wrapped::<_, u32>(start_coverage_index);
                  migrated_value
                },
                gid_2,
              ),
              {
                let Ok(start_glyph_id) = rec.start_glyph_id();
                let Ok(value) = start_glyph_id.to_u32();
                value
              },
            ));
          migrated_value
        })
      }
    })
  }
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ClassDefInfo {
  pub offset: u16,
  pub format: u16,

  pub start_glyph_id: u16,
  pub count: u16,
}

impl ClassDefInfo {
  #[must_use]
  pub fn new(parent_data: &FontData, offset: u16) -> Result<Option<Self>, Never> {
    match offset {
      0 => return Ok(None),
      _ => {}
    }

    let format = match match parent_data.read_at::<u16>({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(offset);
      migrated_value
    }) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    match Requirements::from(format != 1 && format != 2) {
      Requirements::Met => return Ok(None),
      Requirements::Unmet => {}
    }

    let (start_glyph_id, count) = match format {
      1 => {
        let Ok(offset_u64) = console_core_number_conversion::wrapped::<_, u64>(offset);
        let start_glyph_id = match match parent_data.read_at::<u16>(offset_u64.wrapping_add(2)) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let Ok(offset_u64_2) = console_core_number_conversion::wrapped::<_, u64>(offset);
        let count = match match parent_data.read_at::<u16>(offset_u64_2.wrapping_add(4)) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        (start_glyph_id, count)
      }
      _ => match format {
        2 => {
          let Ok(offset_u64_3) = console_core_number_conversion::wrapped::<_, u64>(offset);
          let count = match match parent_data.read_at::<u16>(offset_u64_3.wrapping_add(2)) {
            Ok(value_) => Some(value_),
            Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          (0, count)
        }
        _ => return Ok(None),
      },
    };

    Ok(Some(Self {
      offset,
      format,
      start_glyph_id,
      count,
    }))
  }

  #[must_use]
  pub fn class(&self, parent_data: &FontData, gid: GlyphId) -> Result<u16, Never> {
    let offset = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.offset);
      migrated_value
    };

    match Equality::from((offset) == 0) {
      Equality::Equal => return Ok(0),
      Equality::Unequal => {}
    }

    let Ok(gid_2) = gid.to_u32();

    Ok(match self.format {
      1 => {
        let idx = match (gid_2).checked_sub({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u32>(self.start_glyph_id);
          migrated_value
        }) {
          Some(idx) => idx,
          None => return Ok(0),
        };

        match crate::explicit_answers::Minimum::from(
          idx
            >= ({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u32>(self.count);
              migrated_value
            }),
        ) {
          crate::explicit_answers::Minimum::Reached => return Ok(0),
          crate::explicit_answers::Minimum::NotReached => {}
        }

        match parent_data.read_at::<u16>(
          u64::wrapping_add(offset, 6).wrapping_add(
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(idx);
              migrated_value
            })
            .wrapping_mul(2),
          ),
        ) {
          Ok(value) => value,
          Err(_invalid_record) => 0,
        }
      }
      _ => {
        use core::cmp::Ordering;
        let start = u64::wrapping_add(offset, 4);
        let end = (::core::num::Wrapping(start)
          + ::core::num::Wrapping(
            ({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u64>(self.count);
              migrated_value
            })
            .wrapping_mul({
              let Ok(converted) =
                console_core_number_conversion::fixed_index(size_of::<ClassRangeRecord>());
              converted
            }),
          ))
        .0;
        let records = match parent_data.read_array::<ClassRangeRecord>((start)..(end)) {
          Ok(records) => records,
          Err(_invalid_record) => return Ok(0),
        };
        match records.binary_search_by(|rec| {
          match LowerBound::from(
            ({
              let Ok(end_glyph_id) = rec.end_glyph_id();
              let Ok(value) = end_glyph_id.to_u32();
              value
            }) < (gid_2),
          ) {
            LowerBound::Below => Ordering::Less,
            LowerBound::NotBelow => {
              match UpperBound::from(
                ({
                  let Ok(value) = ({
                    let Ok(explicit_value) = rec.start_glyph_id();
                    explicit_value
                  })
                  .to_u32();
                  value
                }) > (gid_2),
              ) {
                UpperBound::Above => Ordering::Greater,
                UpperBound::NotAbove => Ordering::Equal,
              }
            }
          }
        }) {
          Ok(value__) => Some(value__),
          Err(_insertion_position) => None,
        }
        .and_then(|idx| {
          let Ok(position) = console_core_number_conversion::index(idx);
          records.get(position)
        })
        .map_or(0, |record| {
          let Ok(class) = record.class();

          class
        })
      }
    })
  }
}

use super::algs::HB_CODEPOINT_ENCODE3;

#[doc = " Blocklist specific broken GDEF tables identified by the combination of"]
#[doc = " GDEF, GSUB, and GPOS table lengths. Nuke the GDEF tables to avoid"]
#[doc = " unwanted width-zeroing."]
#[doc = ""]
#[doc = " In certain versions of Times New Roman Italic and Bold Italic,"]
#[doc = " ASCII double quotation mark U+0022 has wrong glyph class 3 (mark)"]
#[doc = " in GDEF. Many versions of Tahoma have bad GDEF tables that"]
#[doc = " incorrectly classify some spacing marks such as certain IPA"]
#[doc = " symbols as glyph class 3. So do older versions of Microsoft"]
#[doc = " Himalaya, and the version of Cantarell shipped by Ubuntu 16.04."]
#[doc = ""]
#[doc = " See https://lists.freedesktop.org/archives/harfbuzz/2016-February/005489.html"]
#[doc = "     https://bugzilla.mozilla.org/show_bug.cgi?id=1279925"]
#[doc = "     https://bugzilla.mozilla.org/show_bug.cgi?id=1279693"]
#[doc = "     https://bugzilla.mozilla.org/show_bug.cgi?id=1279875"]
#[doc = ""]
#[doc = " Upstream: hb-ot-layout.cc OT::GDEF::is_blocklisted"]
#[must_use]
fn is_gdef_blocklisted(
  crate::arguments::LayoutTableSizes {
    gdef_len,
    gsub_len,
    gpos_len,
  }: crate::arguments::LayoutTableSizes,
) -> Result<BlockList, Never> {
  let Ok(key) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
    high: gdef_len,
    middle: gsub_len,
    low: gpos_len,
  });

  Ok(BlockList::from(GDEF_BLOCKLIST.contains(&key)))
}

const GDEF_BLOCKLIST: &[u64] = &[
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 442,
      middle: 2874,
      low: 42038,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 430,
      middle: 2874,
      low: 40662,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 442,
      middle: 2874,
      low: 39116,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 430,
      middle: 2874,
      low: 39374,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 490,
      middle: 3046,
      low: 41638,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 478,
      middle: 3046,
      low: 41902,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 898,
      middle: 12554,
      low: 46470,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 910,
      middle: 12566,
      low: 47732,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 928,
      middle: 23298,
      low: 59332,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 940,
      middle: 23310,
      low: 60732,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 964,
      middle: 23836,
      low: 60072,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 976,
      middle: 23832,
      low: 61456,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 994,
      middle: 24474,
      low: 60336,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1006,
      middle: 24470,
      low: 61740,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1006,
      middle: 24576,
      low: 61346,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1018,
      middle: 24572,
      low: 62828,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1006,
      middle: 24576,
      low: 61352,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1018,
      middle: 24572,
      low: 62834,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 832,
      middle: 7324,
      low: 47162,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 844,
      middle: 7302,
      low: 45474,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 180,
      middle: 13054,
      low: 7254,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 192,
      middle: 12638,
      low: 7254,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 192,
      middle: 12690,
      low: 7254,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 188,
      middle: 248,
      low: 3852,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 188,
      middle: 264,
      low: 3426,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1058,
      middle: 47032,
      low: 11818,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1046,
      middle: 47030,
      low: 12600,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1058,
      middle: 71796,
      low: 16770,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1046,
      middle: 71790,
      low: 17862,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1046,
      middle: 71788,
      low: 17112,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1058,
      middle: 71794,
      low: 17514,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1330,
      middle: 109_904,
      low: 57938,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1330,
      middle: 109_904,
      low: 58972,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 1004,
      middle: 59092,
      low: 14836,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 588,
      middle: 5078,
      low: 14418,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 588,
      middle: 5078,
      low: 14238,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 894,
      middle: 17162,
      low: 33960,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 894,
      middle: 17154,
      low: 34472,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 816,
      middle: 7868,
      low: 17052,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 816,
      middle: 7868,
      low: 17138,
    });
    explicit_value
  }),
];
