use crate::hb::ot_layout_gsubgpos::Apply;
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use console_core_font_reading::tables::gpos::{SinglePosFormat1, SinglePosFormat2};

impl Apply for SinglePosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(glyph) = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .as_glyph();
    (match (match match self.coverage() {
      ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__),
      ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .get(glyph)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    });
    let Ok(format) = self.value_format();
    let Ok(value_record_byte_range) = self.value_record_byte_range();
    let offset = value_record_byte_range.start;
    let Ok(_adjustment) = super::apply_value(
      ctx,
      ctx.buffer.idx,
      &({
        let Ok(data) = self.offset_data();
        data
      }),
      super::ValueOffset(offset),
      format,
    );
    ctx.buffer.idx = ctx.buffer.idx.wrapping_add(1);

    Ok(Some(()))
  }
}

impl Apply for SinglePosFormat2<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(glyph) = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .as_glyph();
    let Ok(index) = console_core_number_conversion::wrapped::<_, u64>(
      match (match match self.coverage() {
        ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__),
        ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      })
      .get(glyph)
      {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      },
    );
    let Ok(format) = self.value_format();
    let Ok(value_records_byte_range) = self.value_records_byte_range();
    let offset = u64::wrapping_add(
      value_records_byte_range.start,
      u64::wrapping_mul(format.record_byte_len(), index),
    );
    let Ok(_adjustment) = super::apply_value(
      ctx,
      ctx.buffer.idx,
      &({
        let Ok(data) = self.offset_data();
        data
      }),
      super::ValueOffset(offset),
      format,
    );
    ctx.buffer.idx = ctx.buffer.idx.wrapping_add(1);

    Ok(Some(()))
  }
}
