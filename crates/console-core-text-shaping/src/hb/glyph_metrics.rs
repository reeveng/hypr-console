use crate::{
  GlyphExtents, GlyphInfo, GlyphPosition, Tag,
  hb::{
    face::{BasicFontMetrics, Scale},
    tables::TableRanges,
  },
};
use console_core_font_reading::{
  FontRef, TableProvider,
  tables::{
    glyf::Glyf,
    gvar::Gvar,
    hmtx::{Hmtx, LongMetric},
    hvar::Hvar,
    loca::Loca,
    mvar::Mvar,
    vmtx::Vmtx,
    vorg::Vorg,
    vvar::Vvar,
  },
  types::{BoundingBox, F2Dot14, Fixed, GlyphId, Point},
};
use console_core_never::Never;

#[derive(Clone)]
pub struct GlyphMetrics<'a> {
  h_metrics: &'a [LongMetric],
  hvar: Option<Hvar<'a>>,
  vmtx: Option<Vmtx<'a>>,
  vvar: Option<Vvar<'a>>,
  vorg: Option<Vorg<'a>>,
  glyf: Option<GlyfTables<'a>>,
  mvar: Option<Mvar<'a>>,
  num_glyphs: u32,
  upem: u16,
  ascent: i16,
  descent: i16,
}

#[derive(Clone)]
struct GlyfTables<'a> {
  loca: Loca<'a>,
  glyf: Glyf<'a>,
  gvar: Option<Gvar<'a>>,
}

impl<'a> GlyphMetrics<'a> {
  #[must_use]
  pub(crate) fn new(font: &FontRef<'a>, table_ranges: &TableRanges) -> Result<Self, Never> {
    let num_glyphs = table_ranges.num_glyphs;
    let upem = table_ranges.units_per_em;
    let hmtx = ({
      let Ok(explicit_value) = table_ranges.hmtx.resolve_data(font);
      explicit_value
    })
    .and_then(|data| {
      Hmtx::read(data, table_ranges.num_h_metrics).map_or_else(|_unreadable_font_data| None, Some)
    });
    let h_metrics = match hmtx.as_ref().map(|hmtx_2| {
      let Ok(value) = hmtx_2.h_metrics();
      value
    }) {
      Some(present) => present,
      None => &[],
    };
    let Ok(hvar) = table_ranges.hvar.resolve_table(font);
    let vmtx = ({
      let Ok(explicit_value) = table_ranges.vmtx.resolve_data(font);
      explicit_value
    })
    .and_then(|data| {
      Vmtx::read(data, table_ranges.num_v_metrics).map_or_else(|_unreadable_font_data| None, Some)
    });
    let Ok(vvar) = table_ranges.vvar.resolve_table(font);
    let Ok(vorg) = table_ranges.vorg.resolve_table(font);
    let loca = ({
      let Ok(explicit_value) = table_ranges.loca.resolve_data(font);
      explicit_value
    })
    .and_then(|data| {
      Loca::read(data, table_ranges.loca_format).map_or_else(|_unreadable_font_data| None, Some)
    });
    let Ok(glyf) = table_ranges.glyf.resolve_table(font);
    let glyf_3 = match loca.zip(glyf) {
      Some((loca_2, glyf_2)) => {
        let Ok(gvar) = table_ranges.gvar.resolve_table(font);
        Some(GlyfTables {
          loca: loca_2,
          glyf: glyf_2,
          gvar,
        })
      }
      None => None,
    };
    let Ok(mvar) = table_ranges.mvar.resolve_table(font);
    let ascent = table_ranges.ascent;
    let descent = table_ranges.descent;

    Ok(Self {
      h_metrics: (h_metrics),
      hvar,
      vmtx,
      vvar,
      vorg,
      glyf: glyf_3,
      mvar,
      num_glyphs,
      upem,
      ascent,
      descent,
    })
  }

  #[must_use]
  pub(crate) fn from_tables(
    font: &impl TableProvider<'a>,
    metrics: &BasicFontMetrics,
  ) -> Result<Self, Never> {
    let hmtx = font.hmtx().map_or_else(|_missing_hmtx_table| None, Some);
    let h_metrics = match hmtx.as_ref().map(|hmtx_2| {
      let Ok(value) = hmtx_2.h_metrics();
      value
    }) {
      Some(present) => present,
      None => &[],
    };
    let hvar = font.hvar().map_or_else(|_missing_hvar_table| None, Some);
    let vmtx = font.vmtx().map_or_else(|_missing_vmtx_table| None, Some);
    let vvar = font.vvar().map_or_else(|_missing_vvar_table| None, Some);
    let vorg = font.vorg().map_or_else(|_missing_vorg_table| None, Some);
    let loca = font
      .loca(None)
      .map_or_else(|_missing_loca_table| None, Some);
    let glyf = font.glyf().map_or_else(|_missing_glyf_table| None, Some);
    let glyf_3 = match loca.zip(glyf) {
      Some((loca_2, glyf_2)) => {
        let gvar = font.gvar().map_or_else(|_missing_gvar_table| None, Some);
        Some(GlyfTables {
          loca: loca_2,
          glyf: glyf_2,
          gvar,
        })
      }
      None => None,
    };
    let mvar = font.mvar().map_or_else(|_missing_mvar_table| None, Some);

    Ok(Self {
      h_metrics: (h_metrics),
      hvar,
      vmtx,
      vvar,
      vorg,
      glyf: glyf_3,
      mvar,
      num_glyphs: metrics.num_glyphs,
      upem: metrics.units_per_em,
      ascent: metrics.ascent,
      descent: metrics.descent,
    })
  }

  #[must_use]
  pub(crate) fn advance_width(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<i32>, Never> {
    let gid_2 =
      <_ as ::core::convert::Into<::console_core_font_reading::types::GlyphId>>::into(gid);
    let advance = match self
      .h_metrics
      .get({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(gid_2_u32) = gid_2.to_u32();
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(gid_2_u32);
          migrated_value
        });
        position
      })
      .or_else(|| self.h_metrics.last())
      .map(|metric| {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(value) = metric.advance();
          value
        });
        migrated_value
      }) {
      Some(advance) => advance,
      None => {
        return Ok(
          ({
            let Ok(value) = gid_2.to_u32();
            value
          } < self.num_glyphs)
            .then_some(i32::wrapping_div(
              {
                let Ok(migrated_value) =
                  console_core_number_conversion::wrapped::<_, i32>(self.upem);
                migrated_value
              },
              2,
            )),
        );
      }
    };

    self.varied_metric(gid_2, coords, advance, PhantomMetric::AdvanceWidth)
  }

  fn varied_metric(
    &self,
    gid: GlyphId,
    coords: &[F2Dot14],
    base: i32,
    metric: PhantomMetric,
  ) -> Result<Option<i32>, Never> {
    match coords {
      [] => Ok(Some(base)),
      [_, ..] => {
        let Ok(delta) = self.metric_delta(gid, coords, metric);
        Ok(Some(base.wrapping_add(delta)))
      }
    }
  }

  fn metric_delta(
    &self,
    gid: GlyphId,
    coords: &[F2Dot14],
    metric: PhantomMetric,
  ) -> Result<i32, Never> {
    match metric {
      PhantomMetric::AdvanceWidth => match &self.hvar {
        Some(table) => Self::advance_width_for_hvar(coords, gid, table),
        None => self.phantom_metric(gid, coords, metric),
      },
      PhantomMetric::AdvanceHeight => match &self.vvar {
        Some(table) => Self::advance_height_for_vvar(coords, gid, table),
        None => self.phantom_metric(gid, coords, metric),
      },
      PhantomMetric::TopBearing => match &self.vvar {
        Some(table) => Self::top_side_bearing_for_vvar(coords, gid, table),
        None => self.phantom_metric(gid, coords, metric),
      },
    }
  }

  fn advance_width_for_hvar(
    coords: &[F2Dot14],
    gid_2: GlyphId,
    hvar: &Hvar<'_>,
  ) -> Result<i32, Never> {
    match hvar.advance_width_delta(gid_2, coords) {
      Ok(value) => value,
      Err(_missing_variation_delta) => Default::default(),
    }
    .to_i32()
  }

  pub(crate) fn populate_advance_widths(
    &self,
    infos: &[GlyphInfo],
    pos: &mut [GlyphPosition],
    coords: &[F2Dot14],
    scale: Scale,
  ) -> Result<(), Never> {
    let Ok(()) = self.prepare_pos(infos, pos);

    match coords {
      [_, ..] => match self.hvar.as_ref() {
        Some(hvar) => {
          let Ok(()) = Self::prepare_hvar(infos, pos, coords, hvar);
        }
        None => {
          for (info, pos_4) in infos.iter().zip(pos.iter_mut()) {
            let Ok(info_as_glyph_2) = info.as_glyph();
            let Ok(amount) =
              self.phantom_metric(info_as_glyph_2, coords, PhantomMetric::AdvanceWidth);
            pos_4.x_advance = pos_4.x_advance.wrapping_add(amount);
          }
        }
      },
      [] => {}
    }

    Self::finish_pos(pos, scale)
  }

  fn finish_pos(pos: &mut [GlyphPosition], scale: Scale) -> Result<(), Never> {
    for pos_5 in pos.iter_mut() {
      pos_5.x_advance = {
        let Ok(explicit_value) = scale.scale_x(pos_5.x_advance);
        explicit_value
      };
    }

    Ok(())
  }

  fn prepare_pos(&self, infos: &[GlyphInfo], pos: &mut [GlyphPosition]) -> Result<(), Never> {
    for (info, pos_2) in infos.iter().zip(pos.iter_mut()) {
      let Ok(glyph_id) = console_core_number_conversion::index({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(info.glyph_id);
        migrated_value
      });
      pos_2.x_advance = match self
        .h_metrics
        .get(glyph_id)
        .or_else(|| self.h_metrics.last())
        .map(|metric| {
          let Ok(metric_advance) = metric.advance();
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(metric_advance);
          migrated_value
        })
        .or_else(|| {
          let Ok(upem_i32) = console_core_number_conversion::wrapped::<_, i32>(self.upem);
          (info.glyph_id < self.num_glyphs).then_some(i32::wrapping_div(upem_i32, 2))
        }) {
        Some(present) => present,
        None => 0,
      };
    }

    Ok(())
  }

  fn prepare_hvar(
    infos: &[GlyphInfo],
    pos: &mut [GlyphPosition],
    coords: &[F2Dot14],
    hvar: &Hvar<'_>,
  ) -> Result<(), Never> {
    for (info, pos_3) in infos.iter().zip(pos.iter_mut()) {
      let Ok(info_as_glyph) = info.as_glyph();
      let Ok(amount) = match hvar.advance_width_delta(info_as_glyph, coords) {
        Ok(value) => value,
        Err(_missing_variation_delta) => Default::default(),
      }
      .to_i32();
      pos_3.x_advance = i32::wrapping_add(pos_3.x_advance, amount);
    }

    Ok(())
  }

  #[must_use]
  pub(crate) fn advance_height(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<i32>, Never> {
    let gid_2 =
      <_ as ::core::convert::Into<::console_core_font_reading::types::GlyphId>>::into(gid);
    let advance = match self
      .vmtx
      .as_ref()
      .and_then(|vmtx| {
        let Ok(value) = vmtx.advance(gid_2);
        value
      })
      .map(|advance| {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(advance);
        migrated_value
      }) {
      Some(advance) => advance,
      None => {
        return Ok(Some(i32::wrapping_sub(
          {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i32>(self.ascent);
            migrated_value
          },
          {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i32>(self.descent);
            migrated_value
          },
        )));
      }
    };

    self.varied_metric(gid_2, coords, advance, PhantomMetric::AdvanceHeight)
  }

  fn advance_height_for_vvar(
    coords: &[F2Dot14],
    gid_2: GlyphId,
    vvar: &Vvar<'_>,
  ) -> Result<i32, Never> {
    match vvar.advance_height_delta(gid_2, coords) {
      Ok(value) => value,
      Err(_missing_variation_delta) => Default::default(),
    }
    .to_i32()
  }

  #[must_use]
  pub(crate) fn top_side_bearing(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<i32>, Never> {
    let gid_2 =
      <_ as ::core::convert::Into<::console_core_font_reading::types::GlyphId>>::into(gid);
    let bearing = match self.vmtx.as_ref() {
      Some(vmtx) => {
        let Ok(migrated_value) = Self::top_side_bearing_for_vmtx(gid_2, vmtx);
        migrated_value
      }
      None => return Ok(None),
    };

    self.varied_metric(gid_2, coords, bearing, PhantomMetric::TopBearing)
  }

  fn top_side_bearing_for_vmtx(gid_2: GlyphId, vmtx: &Vmtx<'_>) -> Result<i32, Never> {
    console_core_number_conversion::wrapped::<_, i32>(
      match match vmtx.side_bearing(gid_2) {
        Ok(value) => value,
        Err(_missing_glyph_metric) => Default::default(),
      } {
        Some(option_value) => option_value,
        None => 0,
      },
    )
  }

  fn top_side_bearing_for_vvar(
    coords: &[F2Dot14],
    gid_2: GlyphId,
    vvar: &Vvar<'_>,
  ) -> Result<i32, Never> {
    match vvar.tsb_delta(gid_2, coords) {
      Ok(value) => value,
      Err(_missing_variation_delta) => Default::default(),
    }
    .to_i32()
  }

  #[must_use]
  pub(crate) fn v_origin(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<i32>, Never> {
    let gid_2 =
      <_ as ::core::convert::Into<::console_core_font_reading::types::GlyphId>>::into(gid);
    let Ok(delta) = self.vertical_origin_delta(gid_2, coords);

    match self.vorg.as_ref() {
      Some(vorg) => {
        let Ok(origin) = vorg.vertical_origin_y(gid_2);
        return Ok(Some(i32::from(origin).wrapping_add(delta)));
      }
      None => {}
    }

    let Ok(bounds) = self.bounds(gid_2, coords);

    match bounds {
      None => {
        let Ok(ascent) = self.vertical_metric(i32::from(self.ascent), b"hasc", coords);
        Ok(Some(ascent))
      }
      Some(extents) => {
        let Ok(origin) = self.origin_from_bounds(gid_2, coords, extents, delta);
        Ok(Some(origin))
      }
    }
  }

  fn origin_from_bounds(
    &self,
    gid: GlyphId,
    coords: &[F2Dot14],
    extents: BoundingBox<i32>,
    delta: i32,
  ) -> Result<i32, Never> {
    match crate::explicit_answers::Presence::from(self.vmtx.is_some()) {
      crate::explicit_answers::Presence::Present => {
        let Ok(bearing) = self.top_side_bearing(gid, coords);

        match bearing {
          Some(top) => return Ok(extents.y_max.wrapping_add(top).wrapping_add(delta)),
          None => {}
        }
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    let Ok(ascent) = self.vertical_metric(i32::from(self.ascent), b"hasc", coords);
    let Ok(descent) = self.vertical_metric(i32::from(self.descent), b"hdsc", coords);
    let advance = ascent.wrapping_sub(descent);
    let diff = advance.wrapping_sub(extents.y_max.wrapping_sub(extents.y_min));
    Ok(extents.y_max.wrapping_add(diff.wrapping_shr(1)))
  }

  fn vertical_origin_delta(&self, gid: GlyphId, coords: &[F2Dot14]) -> Result<i32, Never> {
    match (coords, self.vvar.as_ref()) {
      ([], _) | (_, None) => Ok(0),
      (_, Some(variation)) => match variation.v_org_delta(gid, coords) {
        Ok(value) => value.to_i32(),
        Err(_missing_variation_delta) => Ok(0),
      },
    }
  }

  fn vertical_metric(&self, base: i32, name: &[u8; 4], coords: &[F2Dot14]) -> Result<i32, Never> {
    let mvar = match self.mvar.as_ref() {
      Some(table) => table,
      None => return Ok(base),
    };
    let Ok(tag) = Tag::new(name);

    match mvar.metric_delta(tag, coords) {
      Ok(value) => {
        let Ok(amount) = value.to_i32();
        Ok(base.wrapping_add(amount))
      }
      Err(_unavailable_delta) => Ok(base),
    }
  }

  fn phantom_metric(
    &self,
    gid: GlyphId,
    coords: &[F2Dot14],
    metric: PhantomMetric,
  ) -> Result<i32, Never> {
    let Ok(deltas) = self.phantom_deltas(gid, coords);
    let [left, right, top, bottom] = match deltas {
      Some(points) => points,
      None => return Ok(0),
    };

    match metric {
      PhantomMetric::AdvanceWidth => {
        let Ok(end) = right.x.to_i32();
        let Ok(start) = left.x.to_i32();
        Ok(end.wrapping_sub(start))
      }
      PhantomMetric::AdvanceHeight => {
        let Ok(end) = bottom.y.to_i32();
        let Ok(start) = top.y.to_i32();
        Ok(end.wrapping_sub(start))
      }
      PhantomMetric::TopBearing => bottom.y.to_i32(),
    }
  }

  #[must_use]
  fn bounds(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<BoundingBox<i32>>, Never> {
    let gid_2 =
      <_ as ::core::convert::Into<::console_core_font_reading::types::GlyphId>>::into(gid);
    let glyf = match self.glyf.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let glyph = match glyf.loca.get_glyf(gid_2, &glyf.glyf) {
      Ok(value) => value,
      Err(_missing_glyph_outline) => return Ok(None),
    };
    let glyph_3 = match glyph {
      Some(glyph_2) => glyph_2,
      None => {
        return Ok(Some(BoundingBox::default()));
      }
    };

    match coords {
      [_, ..] => return Ok(None),
      [] => {}
    }

    Ok(Some(BoundingBox {
      x_min: ({
        let Ok(x_min) = glyph_3.x_min();
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x_min);
        migrated_value
      }),
      y_min: ({
        let Ok(y_min) = glyph_3.y_min();
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(y_min);
        migrated_value
      }),
      x_max: ({
        let Ok(x_max) = glyph_3.x_max();
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x_max);
        migrated_value
      }),
      y_max: ({
        let Ok(y_max) = glyph_3.y_max();
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(y_max);
        migrated_value
      }),
    }))
  }

  #[must_use]
  pub(crate) fn extents(
    &self,
    gid: impl Into<GlyphId>,
    coords: &[F2Dot14],
  ) -> Result<Option<GlyphExtents>, Never> {
    let Ok(bounds) = self.bounds(gid, coords);
    Ok(bounds.map(|bbox| GlyphExtents {
      x_bearing: bbox.x_min,
      y_bearing: bbox.y_max,
      width: bbox.x_max.wrapping_sub(bbox.x_min),
      height: bbox.y_min.wrapping_sub(bbox.y_max),
    }))
  }

  #[must_use]
  fn phantom_deltas(
    &self,
    gid: GlyphId,
    coords: &[F2Dot14],
  ) -> Result<Option<[Point<Fixed>; 4]>, Never> {
    Ok(self.glyf.as_ref().and_then(|glyf| {
      let gvar = glyf.gvar.as_ref()?;

      match gvar.phantom_point_deltas(&glyf.glyf, &glyf.loca, coords, gid) {
        Ok(value_) => value_,
        Err(_unreadable_font_data) => return None,
      }
    }))
  }
}

enum PhantomMetric {
  AdvanceWidth,
  AdvanceHeight,
  TopBearing,
}
