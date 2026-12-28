use console_core_never::Never;
use core::ops::Range;

use console_core_font_reading::{
  FontData, FontRead, FontRef, TableProvider, TopLevelTable,
  tables::{
    ankr::Ankr,
    cmap::{Cmap, CmapSubtable, LegacyEncoding, PlatformId},
    feat::Feat,
    gdef::Gdef,
    glyf::Glyf,
    gpos::Gpos,
    gsub::Gsub,
    gvar::Gvar,
    hmtx::Hmtx,
    hvar::Hvar,
    kern::Kern,
    kerx::Kerx,
    loca::{Loca, OffsetFormat},
    morx::Morx,
    mvar::Mvar,
    trak::Trak,
    vmtx::Vmtx,
    vorg::Vorg,
    vvar::Vvar,
  },
  types::Tag,
};

const WINDOWS_SYMBOL_ENCODING: u16 = 0;
const WINDOWS_UNICODE_BMP_ENCODING: u16 = 1;
const WINDOWS_UNICODE_FULL_ENCODING: u16 = 10;

const UNICODE_1_0_ENCODING: u16 = 0;
const UNICODE_1_1_ENCODING: u16 = 1;
const UNICODE_ISO_ENCODING: u16 = 2;
const UNICODE_2_0_BMP_ENCODING: u16 = 3;
const UNICODE_2_0_FULL_ENCODING: u16 = 4;

const UNICODE_FULL_ENCODING: u16 = 6;

#[derive(Clone)]
pub struct TableRanges {
  pub num_glyphs: u32,
  pub units_per_em: u16,
  pub loca_format: OffsetFormat,
  pub num_v_metrics: u16,
  pub num_h_metrics: u16,
  pub ascent: i16,
  pub descent: i16,
  pub loca: TableRange,
  pub glyf: TableRange,
  pub gvar: TableRange,
  pub hmtx: TableRange,
  pub hvar: TableRange,
  pub vmtx: TableRange,
  pub vvar: TableRange,
  pub vorg: TableRange,
  pub mvar: TableRange,
  pub cmap: TableRange,
  pub cmap_subtable: Option<SelectedCmapSubtable>,
  pub cmap_vs_subtable: Option<u16>,
  pub gdef: TableRange,
  pub gsub: TableRange,
  pub gpos: TableRange,
  pub morx: TableRange,
  pub kerx: TableRange,
  pub ankr: TableRange,
  pub kern: TableRange,
  pub feat: TableRange,
  pub trak: TableRange,
}

#[derive(Copy, Clone)]
pub struct SelectedCmapSubtable {
  pub index: u16,
  pub legacy_encoding: LegacyEncoding,
}

impl TableRanges {
  #[must_use]
  pub fn new(font: &FontRef) -> Result<Self, Never> {
    let Ok((num_glyphs, units_per_em, loca_format)) = font_dimensions(font);
    let Ok(VerticalMetrics {
      ascent,
      descent,
      num_h_metrics,
    }) = vertical_metrics(font);
    let num_v_metrics = match font.vhea().map(|vhea| {
      let Ok(count) = vhea.number_of_long_ver_metrics();
      count
    }) {
      Ok(value) => value,
      Err(_missing_vhea_table) => Default::default(),
    };
    let offset = |tag| match TableRange::new(font, tag) {
      Ok(Some(found_value)) => found_value,
      Ok(None) => Default::default(),
    };
    let loca = offset(Loca::TAG);
    let glyf = offset(Glyf::TAG);
    let gvar = offset(Gvar::TAG);
    let hmtx = offset(Hmtx::TAG);
    let hvar = offset(Hvar::TAG);
    let vmtx = offset(Vmtx::TAG);
    let vvar = offset(Vvar::TAG);
    let vorg = offset(Vorg::TAG);
    let mvar = offset(Mvar::TAG);
    let cmap = offset(Cmap::TAG);
    let Ok((cmap_subtable, cmap_vs_subtable)) = select_cmap_tables(font, cmap);
    let gdef = offset(Gdef::TAG);
    let gsub = offset(Gsub::TAG);
    let gpos = offset(Gpos::TAG);
    let morx = offset(Morx::TAG);
    let kerx = offset(Kerx::TAG);
    let ankr = offset(Ankr::TAG);
    let kern = offset(Kern::TAG);
    let feat = offset(Feat::TAG);
    let trak = offset(Trak::TAG);

    Ok(Self {
      num_glyphs,
      units_per_em,
      loca_format,
      num_v_metrics: (num_v_metrics),
      num_h_metrics: (num_h_metrics),
      ascent,
      descent,
      loca,
      glyf,
      gvar,
      hmtx,
      hvar,
      vmtx,
      vvar,
      vorg,
      mvar,
      cmap,
      cmap_subtable,
      cmap_vs_subtable,
      gdef,
      gsub,
      gpos,
      morx,
      kerx,
      ankr,
      kern,
      feat,
      trak,
    })
  }

  #[must_use]
  pub(crate) fn from_tables<'a>(font: &impl TableProvider<'a>) -> Result<Self, Never> {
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
    let (units_per_em, loca_format) = font.head().map_or((1000, OffsetFormat::Short), |head| {
      (
        {
          let Ok(value) = head.units_per_em();
          value
        },
        match head.index_to_loc_format() {
          Ok(1) => OffsetFormat::Long,
          Ok(_) => OffsetFormat::Short,
        },
      )
    });
    let os2 = font.os2().map_or_else(|_missing_os2_table| None, Some);
    let hhea = font.hhea().map_or_else(|_missing_hhea_table| None, Some);
    let (ascent, descent) = match &os2 {
      Some(os2_2) => {
        let Ok(s_typo_ascender) = os2_2.s_typo_ascender();
        let Ok(s_typo_descender) = os2_2.s_typo_descender();

        (s_typo_ascender, s_typo_descender)
      }
      None => match &hhea {
        Some(hhea_2) => (
          ({
            let Ok(value) = {
              let Ok(value) = hhea_2.ascender();
              value
            }
            .to_i16();
            value
          }),
          ({
            let Ok(value) = ({
              let Ok(value) = hhea_2.descender();
              value
            })
            .to_i16();
            value
          }),
        ),
        None => (0, 0),
      },
    };
    let num_h_metrics = match hhea.map(|hhea_3| {
      let Ok(count) = hhea_3.number_of_h_metrics();
      count
    }) {
      Some(present) => present,
      None => 0,
    };
    let num_v_metrics = match font.vhea().map(|vhea| {
      let Ok(count) = vhea.number_of_long_ver_metrics();
      count
    }) {
      Ok(value) => value,
      Err(_missing_vhea_table) => Default::default(),
    };

    Ok(Self {
      num_glyphs,
      units_per_em,
      loca_format,
      num_v_metrics: (num_v_metrics),
      num_h_metrics: (num_h_metrics),
      ascent,
      descent,
      loca: TableRange::default(),
      glyf: TableRange::default(),
      gvar: TableRange::default(),
      hmtx: TableRange::default(),
      hvar: TableRange::default(),
      vmtx: TableRange::default(),
      vvar: TableRange::default(),
      vorg: TableRange::default(),
      mvar: TableRange::default(),
      cmap: TableRange::default(),
      cmap_subtable: None,
      cmap_vs_subtable: None,
      gdef: TableRange::default(),
      gsub: TableRange::default(),
      gpos: TableRange::default(),
      morx: TableRange::default(),
      kerx: TableRange::default(),
      ankr: TableRange::default(),
      kern: TableRange::default(),
      feat: TableRange::default(),
      trak: TableRange::default(),
    })
  }
}

#[derive(Copy, Clone, Default, Debug)]
pub struct TableRange(u32, u32);

impl TableRange {
  #[must_use]
  fn new(font: &FontRef, tag: Tag) -> Result<Option<Self>, Never> {
    let records = ({
      let Ok(value) = font.table_directory();
      value
    })
    .table_records();

    Ok(
      match ({
        let Ok(value) = records;
        value
      })
      .binary_search_by_key(&tag, |rec| {
        let Ok(value) = rec.tag();
        value
      }) {
        Ok(value_) => Some(value_),
        Err(_insertion_position) => None,
      }
      .and_then(|ix| {
        ({
          let Ok(value) = records;
          value
        })
        .get({
          let Ok(position) = console_core_number_conversion::index(ix);
          position
        })
      })
      .map(|rec| {
        let Ok(offset) = rec.offset();
        let Ok(length) = rec.length();
        Self(offset, length)
      }),
    )
  }

  #[must_use]
  pub fn resolve(self) -> Result<Option<Range<u64>>, Never> {
    let Ok(start) = console_core_number_conversion::wrapped::<_, u64>(self.0);

    Ok((start != 0).then_some(
      start..start.wrapping_add({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.1);
        migrated_value
      }),
    ))
  }

  #[must_use]
  pub fn resolve_data<'a>(self, font: &FontRef<'a>) -> Result<Option<FontData<'a>>, Never> {
    let Ok(value) = ({
      let Ok(value) = font.data();
      value
    })
    .slice({
      let range = {
        let Ok(explicit_value) = self.resolve();

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      };
      let start = range.start;
      let end = range.end;
      start..end
    });

    Ok(value)
  }

  #[must_use]
  pub fn resolve_table<'a, T: FontRead<'a>>(
    self,
    font: &FontRef<'a>,
  ) -> Result<Option<T>, Never> {
    Ok(
      match T::read({
        let Ok(explicit_value) = self.resolve_data(font);

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      }) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
    )
  }

  #[must_use]
  pub fn len(self) -> Result<u32, Never> {
    Ok(self.1)
  }
}

#[must_use]
fn find_best_cmap_subtable<'a>(
  cmap: &Cmap<'a>,
) -> Result<Option<(u16, PlatformId, u16, CmapSubtable<'a>)>, Never> {
  Ok(
    ({
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Windows, WINDOWS_SYMBOL_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Windows, WINDOWS_UNICODE_FULL_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_FULL_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_2_0_FULL_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Windows, WINDOWS_UNICODE_BMP_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_2_0_BMP_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_ISO_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_1_1_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) =
        find_cmap_subtable(cmap, PlatformId::Unicode, UNICODE_1_0_ENCODING);
      explicit_value
    })
    .or_else(|| {
      let Ok(explicit_value) = find_cmap_subtable(cmap, PlatformId::Macintosh, 0);
      explicit_value
    }),
  )
}

#[must_use]
fn find_cmap_subtable<'a>(
  cmap: &Cmap<'a>,
  platform_id: PlatformId,
  encoding_id: u16,
) -> Result<Option<(u16, PlatformId, u16, CmapSubtable<'a>)>, Never> {
  let Ok(offset_data) = cmap.offset_data();
  let Ok(encoding_records) = cmap.encoding_records();

  for (index, record) in encoding_records.iter().enumerate() {
    let Ok(record_platform_id) = record.platform_id();

    let record_platform_id_alternatives =
      match crate::explicit_answers::Alternatives::from(record_platform_id != platform_id) {
        crate::explicit_answers::Alternatives::Any => crate::explicit_answers::Alternatives::Any,
        crate::explicit_answers::Alternatives::None => {
          crate::explicit_answers::Alternatives::from(
            ({
              let Ok(explicit_value) = record.encoding_id();
              explicit_value
            }) != encoding_id,
          )
        }
      };

    match record_platform_id_alternatives {
      crate::explicit_answers::Alternatives::Any => continue,
      crate::explicit_answers::Alternatives::None => {}
    }

    match record.subtable(offset_data) {
      Ok(subtable) => match subtable {
        CmapSubtable::Format0(_)
        | CmapSubtable::Format4(_)
        | CmapSubtable::Format6(_)
        | CmapSubtable::Format10(_)
        | CmapSubtable::Format12(_)
        | CmapSubtable::Format13(_) => {
          return Ok(Some((
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(index);
              migrated_value
            }),
            platform_id,
            encoding_id,
            subtable,
          )));
        }
        CmapSubtable::Format2(_) | CmapSubtable::Format8(_) | CmapSubtable::Format14(_) => {}
      },
      Err(_invalid_character_map) => continue,
    }
  }

  Ok(None)
}

fn select_cmap_tables(
  font: &FontRef,
  cmap: TableRange,
) -> Result<(Option<SelectedCmapSubtable>, Option<u16>), console_core_never::Never> {
  let Ok(cmap_resolve_table) = cmap.resolve_table(font);
  let cmap_table: Option<Cmap> = cmap_resolve_table;
  let cmap_subtable = cmap_table
    .as_ref()
    .and_then(|cmap_2| {
      let Ok(explicit_value) = find_best_cmap_subtable(cmap_2);
      explicit_value
    })
    .map(|(index, platform, encoding, _)| {
      let Ok(legacy_encoding) = LegacyEncoding::classify(platform, encoding);

      SelectedCmapSubtable {
        index,
        legacy_encoding,
      }
    });
  let cmap_vs_subtable = cmap_table.and_then(|cmap_3| {
    let Ok(data) = cmap_3.offset_data();
    let Ok(encoding_records) = cmap_3.encoding_records();

    encoding_records
      .iter()
      .enumerate()
      .flat_map(|(index, record)| {
        let record_2 = match record.subtable(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }?;
        Some((index, record_2))
      })
      .find_map(|(index, subtable)| match subtable {
        CmapSubtable::Format14(_) => Some({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(index);
          migrated_value
        }),
        CmapSubtable::Format0(_)
        | CmapSubtable::Format2(_)
        | CmapSubtable::Format4(_)
        | CmapSubtable::Format6(_)
        | CmapSubtable::Format8(_)
        | CmapSubtable::Format10(_)
        | CmapSubtable::Format12(_)
        | CmapSubtable::Format13(_) => None,
      })
  });
  Ok((cmap_subtable, cmap_vs_subtable))
}

struct VerticalMetrics {
  ascent: i16,
  descent: i16,
  num_h_metrics: u16,
}

fn vertical_metrics(font: &FontRef) -> Result<VerticalMetrics, console_core_never::Never> {
  let os2 = font.os2().map_or_else(|_missing_os2_table| None, Some);
  let hhea = font.hhea().map_or_else(|_missing_hhea_table| None, Some);
  let (ascent, descent) = match &os2 {
    Some(os2_2) => {
      let Ok(s_typo_ascender) = os2_2.s_typo_ascender();
      let Ok(s_typo_descender) = os2_2.s_typo_descender();

      (s_typo_ascender, s_typo_descender)
    }
    None => match &hhea {
      Some(hhea_2) => (
        ({
          let Ok(hhea_2_ascender) = hhea_2.ascender();
          let Ok(value) = hhea_2_ascender.to_i16();
          value
        }),
        ({
          let Ok(hhea_2_descender) = hhea_2.descender();
          let Ok(value) = hhea_2_descender.to_i16();
          value
        }),
      ),
      None => (0, 0),
    },
  };
  let num_h_metrics = match hhea.map(|hhea_3| {
    let Ok(count) = hhea_3.number_of_h_metrics();
    count
  }) {
    Some(present) => present,
    None => 0,
  };
  Ok(VerticalMetrics {
    ascent,
    descent,
    num_h_metrics,
  })
}

fn font_dimensions(font: &FontRef) -> Result<(u32, u16, OffsetFormat), Never> {
  let num_glyphs = match font.maxp().map(|maxp| {
    let Ok(maxp_num_glyphs) = maxp.num_glyphs();
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(maxp_num_glyphs);
    migrated_value
  }) {
    Ok(value) => value,
    Err(_missing_maxp_table) => Default::default(),
  };
  let (units_per_em, loca_format) = font.head().map_or((1000, OffsetFormat::Short), |head| {
    let Ok(head_units_per_em) = head.units_per_em();
    (
      head_units_per_em,
      match head.index_to_loc_format() {
        Ok(1) => OffsetFormat::Long,
        Ok(_) => OffsetFormat::Short,
      },
    )
  });
  Ok((num_glyphs, units_per_em, loca_format))
}
