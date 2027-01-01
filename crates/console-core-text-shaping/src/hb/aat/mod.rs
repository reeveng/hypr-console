use crate::explicit_answers::BlockList;
use console_core_never::Never;
pub mod layout;
pub mod layout_common;
pub mod layout_kerx_table;
pub mod layout_morx_table;
pub mod layout_trak_table;
pub mod map;

use crate::hb::aat::layout_kerx_table::KerxSubtableCache;
use crate::hb::aat::layout_morx_table::MorxSubtableCache;
use crate::hb::kerning::KernSubtableCache;
use crate::hb::ot::OtTables;
use crate::hb::tables::TableRanges;
use alloc::vec::Vec;
use console_core_font_reading::{
  FontRef, TableProvider,
  tables::{ankr::Ankr, feat::Feat, kern::Kern, kerx::Kerx, morx::Morx, trak::Trak},
};

#[derive(Default)]
pub struct AatCache {
  pub morx: Vec<MorxSubtableCache>,
  pub kern: Vec<KernSubtableCache>,
  pub kerx: Vec<KerxSubtableCache>,
}

impl AatCache {
  #[must_use]
  pub fn new<'a>(font: &impl TableProvider<'a>) -> Result<Self, Never> {
    let num_glyphs = match font.maxp().map(|maxp| {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
        let Ok(value) = maxp.num_glyphs();
        value
      });
      migrated_value
    }) {
      Ok(value) => value,
      Err(_missing_maxp_table) => Default::default(),
    };

    let morx = match font.morx() {
      Ok(morx) => {
        let mut entries = Vec::new();
        let Ok(chains) = morx.chains();

        let Ok(chains_items) = chains.iter();

        for chain in chains_items {
          let chain_3 = match chain {
            Ok(chain_2) => chain_2,
            Err(_invalid_chain) => continue,
          };

          let Ok(array) = chain_3.subtables();
          let Ok(subtables) = array.iter();

          'over_subtable_2: for subtable in subtables {
            let subtable_3 = match subtable {
              Ok(subtable_2) => subtable_2,
              Err(_invalid_subtable) => continue 'over_subtable_2,
            };
            entries.push({
              let Ok(explicit_value) = MorxSubtableCache::new(&subtable_3, num_glyphs);
              explicit_value
            });
          }
        }

        entries
      }
      Err(_missing_morph_table) => Vec::new(),
    };

    let kern = match font.kern() {
      Ok(kern) => {
        let Ok(entries) = Self::from_kern(num_glyphs, &kern);

        entries
      }
      Err(_missing_kerning_table) => Vec::new(),
    };

    let kerx = match font.kerx() {
      Ok(kerx) => {
        let mut entries = Vec::new();

        let Ok(()) = Self::from_kerx(num_glyphs, &kerx, &mut entries);

        entries
      }
      Err(_missing_kerning_table) => Vec::new(),
    };

    Ok(Self { morx, kern, kerx })
  }

  fn from_kern(num_glyphs: u32, kern: &Kern<'_>) -> Result<Vec<KernSubtableCache>, Never> {
    let mut entries = Vec::new();

    let Ok(parsed_subtables) = kern.subtables();

    for subtable in parsed_subtables {
      let subtable_5 = match subtable {
        Ok(subtable_4) => subtable_4,
        Err(_invalid_subtable) => continue,
      };
      entries.push({
        let Ok(explicit_value) = KernSubtableCache::new(&subtable_5, num_glyphs);
        explicit_value
      });
    }

    Ok(entries)
  }

  fn from_kerx(
    num_glyphs: u32,
    kerx: &Kerx<'_>,
    entries: &mut Vec<KerxSubtableCache>,
  ) -> Result<(), Never> {
    let Ok(array) = kerx.subtables();
    let Ok(subtables) = array.iter();

    for subtable in subtables {
      let subtable_7 = match subtable {
        Ok(subtable_6) => subtable_6,
        Err(_invalid_subtable) => continue,
      };
      entries.push({
        let Ok(explicit_value) = KerxSubtableCache::new(&subtable_7, num_glyphs);
        explicit_value
      });
    }

    Ok(())
  }
}

#[derive(Clone, Default)]
pub struct AatTables<'a> {
  pub morx: Option<(Morx<'a>, &'a [MorxSubtableCache])>,
  pub ankr: Option<Ankr<'a>>,
  pub kern: Option<(Kern<'a>, &'a [KernSubtableCache])>,
  pub kerx: Option<(Kerx<'a>, &'a [KerxSubtableCache])>,
  pub trak: Option<Trak<'a>>,
  pub feat: Option<Feat<'a>>,
}

use crate::hb::algs::HB_CODEPOINT_ENCODE3;

#[doc = " Blocklist specific broken morx tables identified by the combination of"]
#[doc = " morx, GSUB, and GDEF table lengths."]
#[must_use]
fn is_morx_blocklisted(
  crate::arguments::MorphTableSizes {
    morx_len,
    gsub_len,
    gdef_len,
  }: crate::arguments::MorphTableSizes,
) -> Result<BlockList, Never> {
  const BLOCKLIST: &[u64] = &[({
    let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
      high: 19892,
      middle: 2794,
      low: 340,
    });
    explicit_value
  })];
  let Ok(key) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
    high: morx_len,
    middle: gsub_len,
    low: gdef_len,
  });

  Ok(BlockList::from(BLOCKLIST.contains(&key)))
}

impl<'a> AatTables<'a> {
  #[must_use]
  pub fn new(
    font: &FontRef<'a>,
    cache: &'a AatCache,
    table_ranges: &TableRanges,
  ) -> Result<Self, Never> {
    let morx = {
      let Ok(explicit_value) = is_morx_blocklisted(crate::arguments::MorphTableSizes {
        morx_len: {
          let Ok(explicit_value) = table_ranges.morx.len();
          explicit_value
        },
        gsub_len: {
          let Ok(explicit_value) = table_ranges.gsub.len();
          explicit_value
        },
        gdef_len: {
          let Ok(explicit_value) = table_ranges.gdef.len();
          explicit_value
        },
      });

      match explicit_value {
        BlockList::Blocked => None,
        BlockList::Permitted => ({
          let Ok(explicit_value_2) = table_ranges.morx.resolve_table(font);
          explicit_value_2
        })
        .map(|table| (table, cache.morx.as_slice())),
      }
    };
    let Ok(ankr) = table_ranges.ankr.resolve_table(font);
    let kern = ({
      let Ok(explicit_value) = table_ranges.kern.resolve_table(font);
      explicit_value
    })
    .map(|table| (table, cache.kern.as_slice()));
    let kerx = ({
      let Ok(explicit_value) = table_ranges.kerx.resolve_table(font);
      explicit_value
    })
    .map(|table| (table, cache.kerx.as_slice()));
    let Ok(trak) = table_ranges.trak.resolve_table(font);
    let Ok(feat) = table_ranges.feat.resolve_table(font);

    Ok(Self {
      morx,
      ankr,
      kern,
      kerx,
      trak,
      feat,
    })
  }

  #[must_use]
  pub fn from_tables(
    font: &impl TableProvider<'a>,
    ot_tables: &OtTables,
    cache: &'a AatCache,
  ) -> Result<Self, Never> {
    let morx = match font.morx() {
      Ok(morx) => {
        let gsub_len = ot_tables.gsub.as_ref().map_or(0, |table| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(table_offset_data) = table.table.offset_data();
            let Ok(value) = table_offset_data.len();
            value
          });
          migrated_value
        });
        let gdef_len = ot_tables.gdef.table.as_ref().map_or(0, |table| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(table_offset_data_2) = table.offset_data();
            let Ok(value) = table_offset_data_2.len();
            value
          });
          migrated_value
        });

        {
          let Ok(explicit_value) = is_morx_blocklisted(crate::arguments::MorphTableSizes {
            morx_len: {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
                let Ok(morx_offset_data) = morx.offset_data();
                let Ok(value) = morx_offset_data.len();
                value
              });
              migrated_value
            },
            gsub_len,
            gdef_len,
          });

          match explicit_value {
            BlockList::Blocked => None,
            BlockList::Permitted => Some((morx, cache.morx.as_slice())),
          }
        }
      }
      Err(_missing_morph_table) => None,
    };
    let ankr = font.ankr().map_or_else(|_missing_ankr_table| None, Some);
    let kern = font
      .kern()
      .map_or_else(|_missing_kern_table| None, Some)
      .map(|table| (table, cache.kern.as_slice()));
    let kerx = font
      .kerx()
      .map_or_else(|_missing_kerx_table| None, Some)
      .map(|table| (table, cache.kerx.as_slice()));
    let trak = font.trak().map_or_else(|_missing_trak_table| None, Some);
    let feat = font.feat().map_or_else(|_missing_feat_table| None, Some);

    Ok(Self {
      morx,
      ankr,
      kern,
      kerx,
      trak,
      feat,
    })
  }
}
