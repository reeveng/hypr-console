use super::GlyphInfo;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_shape_plan::ShapePlan;
use crate::BufferFlags;
use crate::explicit_answers::{GlyphChange, Requirements};

pub fn insert_dotted_circles(
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  crate::arguments::DottedCircle {
    broken_syllable_type,
    dottedcircle_category,
  }: crate::arguments::DottedCircle,
  repha_category: Option<u8>,
  dottedcircle_position: Option<u8>,
) -> Result<GlyphChange, console_core_never::Never> {
  match buffer
    .flags
    .includes(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE)
  {
    Ok(crate::explicit_answers::Membership::Included) => {
      return Ok(GlyphChange::from(false));
    }
    Ok(crate::explicit_answers::Membership::Excluded) => {}
  }

  match console_core_computer_concepts::Equality::from(
    (buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE) == 0,
  ) {
    console_core_computer_concepts::Equality::Equal => {
      return Ok(GlyphChange::from(false));
    }
    console_core_computer_concepts::Equality::Unequal => {}
  }

  let dottedcircle_glyph = {
    let Ok(explicit_value) = font_funcs.nominal_glyph(0x25CC);

    match explicit_value {
      Some(g) => {
        let Ok(value) = g.to_u32();
        value
      }
      None => return Ok(GlyphChange::from(false)),
    }
  };

  let mut dottedcircle = GlyphInfo {
    glyph_id: 0x25CC,
    ..GlyphInfo::default()
  };
  dottedcircle.shaper_category = dottedcircle_category;

  match dottedcircle_position {
    Some(dottedcircle_position_2) => {
      dottedcircle.shaper_auxiliary = dottedcircle_position_2;
    }
    None => {}
  }

  dottedcircle.glyph_id = dottedcircle_glyph;

  let Ok(()) = buffer.clear_output();

  buffer.idx = 0;
  let mut last_syllable = 0;

  for _idx_step in buffer.idx..buffer.len {
    match Requirements::from(buffer.idx < buffer.len) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let syllable = (match buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = buffer.record_limit(limit);
        return Ok(GlyphChange::Unchanged);
      }
    })
    .layout
    .syllable;

    let last_syllable_requirements = match Requirements::from(last_syllable != syllable) {
      Requirements::Met => Requirements::from((syllable & 0x0F) == broken_syllable_type),
      Requirements::Unmet => Requirements::Unmet,
    };

    match last_syllable_requirements {
      Requirements::Met => {
        last_syllable = syllable;

        let mut ginfo = dottedcircle;
        ginfo.cluster = (match buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = buffer.record_limit(limit);
            return Ok(GlyphChange::Unchanged);
          }
        })
        .cluster;
        ginfo.mask = (match buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = buffer.record_limit(limit);
            return Ok(GlyphChange::Unchanged);
          }
        })
        .mask;
        ginfo.layout.syllable = (match buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = buffer.record_limit(limit);
            return Ok(GlyphChange::Unchanged);
          }
        })
        .layout
        .syllable;

        match output_repha(buffer, last_syllable, repha_category) {
          Ok(()) => {}
          Err(limit) => {
            let Ok(()) = buffer.record_limit(limit);
            return Ok(GlyphChange::Unchanged);
          }
        }

        let Ok(()) = buffer.output_info(ginfo);
      }
      Requirements::Unmet => {
        let Ok(()) = buffer.next_glyph();
      }
    }
  }

  let Ok(()) = buffer.sync();

  Ok(GlyphChange::from(true))
}

pub(crate) fn syllabic_clear_var(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  for info in &mut buffer.info {
    info.layout.syllable = 0;
  }

  let Ok(()) = buffer.deallocate_var(GlyphInfo::SYLLABLE_VAR);

  Ok(GlyphChange::from(false))
}

fn output_repha(
  buffer: &mut hb_buffer_t,
  syllable: u8,
  category: Option<u8>,
) -> Result<(), crate::BufferLimit> {
  let repha = match category {
    Some(value) => value,
    None => return Ok(()),
  };

  for _step in buffer.idx..buffer.len {
    match Requirements::from(buffer.idx < buffer.len) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let glyph = buffer.cur(0)?;

    match Requirements::from(
      (&glyph.layout.syllable, &glyph.shaper_category) == (&syllable, &repha),
    ) {
      Requirements::Met => {
        let Ok(()) = buffer.next_glyph();
      }
      Requirements::Unmet => break,
    }
  }

  Ok(())
}
