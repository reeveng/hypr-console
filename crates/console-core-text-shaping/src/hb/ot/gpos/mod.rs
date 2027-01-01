//! OpenType GPOS lookups.

use console_core_font_reading::array::FontSlice;

use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use console_core_font_reading::{
  FontData, Overlap, Presence,
  tables::{
    gpos::ValueFormat,
    variations::{DeltaSetIndex, ItemVariationStore},
  },
  types::F2Dot14,
};
use console_core_number_conversion::fitted;

mod cursive;
mod mark;
mod pair;
mod single;

fn read_value(
  data: &FontData<'_>,
  offset: &mut u64,
) -> core::result::Result<Option<i32>, console_core_never::Never> {
  let Ok(position) = fitted::<_, u64>(*offset);
  let value = match match data.read_at::<i16>(position) {
    ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
    ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  *offset = (*offset).wrapping_add(2);

  Ok(Some(i32::from(value)))
}

fn read_delta(
  data: &FontData<'_>,
  offset: &mut u64,
  variation_store: &ItemVariationStore<'_>,
  coords: &[F2Dot14],
) -> core::result::Result<Option<f32>, console_core_never::Never> {
  let Ok(position) = fitted::<_, u64>(*offset);
  let relative_offset = match data.read_at::<u16>(position) {
    ::core::result::Result::Ok(value_) => value_,
    ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
  };
  *offset = (*offset).wrapping_add(2);
  let record_offset = match relative_offset {
    0 => return Ok(Some(0.0)),
    offset_2 => u64::from(offset_2),
  };

  let format = match data.read_at::<u16>(u64::wrapping_add(record_offset, 4)) {
    ::core::result::Result::Ok(value_) => value_,
    ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
  };

  read_variation_delta(data, variation_store, coords, record_offset, format)
}

fn read_variation_delta(
  data: &FontData<'_>,
  variation_store: &ItemVariationStore<'_>,
  coords: &[F2Dot14],
  record_offset: u64,
  format: u16,
) -> core::result::Result<Option<f32>, console_core_never::Never> {
  const VARIATION_INDEX_FORMAT: u16 = 0x8000;

  match format {
    VARIATION_INDEX_FORMAT => {}
    _ => return Ok(Some(0.0)),
  }

  let outer = match data.read_at::<u16>(record_offset) {
    ::core::result::Result::Ok(value_) => value_,
    ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
  };
  read_outer(data, variation_store, coords, record_offset, outer)
}

fn read_outer(
  data: &FontData<'_>,
  variation_store: &ItemVariationStore<'_>,
  coords: &[F2Dot14],
  record_offset: u64,
  outer: u16,
) -> core::result::Result<Option<f32>, console_core_never::Never> {
  let inner = match data.read_at::<u16>(u64::wrapping_add(record_offset, 2)) {
    ::core::result::Result::Ok(value_) => value_,
    ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
  };
  let ::core::result::Result::Ok(value) =
    ::console_core_number_conversion::nearest_f32_from_f64({
      let Ok(parsed) =
        match variation_store.compute_float_delta(DeltaSetIndex { outer, inner }, coords) {
          Ok(value) => value,
          Err(_unavailable_delta) => Default::default(),
        }
        .to_f64();
      parsed
    });

  Ok(Some(value))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Adjustment {
  Unchanged,
  Modified,
}

struct ValueOffset(u64);

fn apply_value(
  ctx: &mut hb_ot_apply_context_t,
  idx: u64,
  data: &FontData,
  ValueOffset(mut offset): ValueOffset,
  format: ValueFormat,
) -> core::result::Result<Option<Adjustment>, console_core_never::Never> {
  let scale = ctx.scale;
  let pos = match ctx.buffer.pos.font_record_mut(idx) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  };
  let Ok(ctx_is_horizontal) = ctx.buffer.direction.is_horizontal();
  let is_horizontal = matches!(
    ctx_is_horizontal,
    crate::explicit_answers::Orientation::Horizontal
  );
  let mut has_nonzero_value = false;

  let Ok(x_placement) = format.contains(ValueFormat::X_PLACEMENT);

  match x_placement {
    Presence::Present => {
      let value = {
        let Ok(explicit_value) = read_value(data, &mut offset);

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= value != 0;

      {
        let Ok(amount) = scale.scale_x(value);
        pos.x_offset = i32::wrapping_add(pos.x_offset, amount);
      };
    }
    Presence::Absent => {}
  }

  let Ok(y_placement) = format.contains(ValueFormat::Y_PLACEMENT);

  match y_placement {
    Presence::Present => {
      let value = {
        let Ok(explicit_value) = read_value(data, &mut offset);

        match explicit_value {
          Some(explicit_value_3) => explicit_value_3,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= value != 0;

      {
        let Ok(amount) = scale.scale_y(value);
        pos.y_offset = i32::wrapping_add(pos.y_offset, amount);
      };
    }
    Presence::Absent => {}
  }

  let Ok(x_advance) = format.contains(ValueFormat::X_ADVANCE);

  match (x_advance, is_horizontal) {
    (Presence::Present, true) => {
      let value = {
        let Ok(explicit_value) = read_value(data, &mut offset);

        match explicit_value {
          Some(explicit_value_4) => explicit_value_4,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= value != 0;

      {
        let Ok(amount) = scale.scale_x(value);
        pos.x_advance = i32::wrapping_add(pos.x_advance, amount);
      };
    }
    (Presence::Present, false) => offset = offset.wrapping_add(2),
    (Presence::Absent, _) => {}
  }

  let Ok(y_advance) = format.contains(ValueFormat::Y_ADVANCE);

  match (y_advance, is_horizontal) {
    (Presence::Present, false) => {
      let value = {
        let Ok(explicit_value) = read_value(data, &mut offset);

        match explicit_value {
          Some(explicit_value_5) => explicit_value_5,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= value != 0;

      {
        let Ok(amount) = scale.scale_y(value);
        pos.y_advance = i32::wrapping_sub(pos.y_advance, amount);
      };
    }
    (Presence::Present, true) => offset = offset.wrapping_add(2),
    (Presence::Absent, _) => {}
  }

  let Ok(device_fields) = format.intersects(ValueFormat::ANY_DEVICE_OR_VARIDX);
  let variation_store = match (device_fields, &ctx.face.ot_tables.var_store) {
    (Overlap::Intersecting, Some(variation_store)) => variation_store,
    _ => {
      return Ok(Some(
        match crate::explicit_answers::Presence::from(has_nonzero_value) {
          crate::explicit_answers::Presence::Present => Adjustment::Modified,
          crate::explicit_answers::Presence::Absent => Adjustment::Unchanged,
        },
      ));
    }
  };
  let coords = ctx.face.ot_tables.coords;

  let Ok(x_placement_device) = format.contains(ValueFormat::X_PLACEMENT_DEVICE);

  match x_placement_device {
    Presence::Present => {
      let delta = {
        let Ok(explicit_value) = read_delta(data, &mut offset, variation_store, coords);

        match explicit_value {
          Some(explicit_value_6) => explicit_value_6,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= !::core::matches!(
        ::core::primitive::f32::classify(delta),
        ::core::num::FpCategory::Zero
      );

      {
        let Ok(amount) = scale.scale_x_f(crate::hb::face::FontUnits(delta));
        pos.x_offset = i32::wrapping_add(pos.x_offset, amount);
      };
    }
    Presence::Absent => {}
  }

  let Ok(y_placement_device) = format.contains(ValueFormat::Y_PLACEMENT_DEVICE);

  match y_placement_device {
    Presence::Present => {
      let delta = {
        let Ok(explicit_value) = read_delta(data, &mut offset, variation_store, coords);

        match explicit_value {
          Some(explicit_value_7) => explicit_value_7,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= !::core::matches!(
        ::core::primitive::f32::classify(delta),
        ::core::num::FpCategory::Zero
      );

      {
        let Ok(amount) = scale.scale_y_f(crate::hb::face::FontUnits(delta));
        pos.y_offset = i32::wrapping_add(pos.y_offset, amount);
      };
    }
    Presence::Absent => {}
  }

  let Ok(x_advance_device) = format.contains(ValueFormat::X_ADVANCE_DEVICE);

  match (x_advance_device, is_horizontal) {
    (Presence::Present, true) => {
      let delta = {
        let Ok(explicit_value) = read_delta(data, &mut offset, variation_store, coords);

        match explicit_value {
          Some(explicit_value_8) => explicit_value_8,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= !::core::matches!(
        ::core::primitive::f32::classify(delta),
        ::core::num::FpCategory::Zero
      );

      {
        let Ok(amount) = scale.scale_x_f(crate::hb::face::FontUnits(delta));
        pos.x_advance = i32::wrapping_add(pos.x_advance, amount);
      };
    }
    (Presence::Present, false) => offset = offset.wrapping_add(2),
    (Presence::Absent, _) => {}
  }

  let Ok(y_advance_device) = format.contains(ValueFormat::Y_ADVANCE_DEVICE);

  match (y_advance_device, is_horizontal) {
    (Presence::Present, false) => {
      let delta = {
        let Ok(explicit_value) = read_delta(data, &mut offset, variation_store, coords);

        match explicit_value {
          Some(explicit_value_9) => explicit_value_9,
          None => return Ok(None),
        }
      };
      has_nonzero_value |= !::core::matches!(
        ::core::primitive::f32::classify(delta),
        ::core::num::FpCategory::Zero
      );

      {
        let Ok(amount) = scale.scale_y_f(crate::hb::face::FontUnits(delta));
        pos.y_advance = i32::wrapping_sub(pos.y_advance, amount);
      };
    }
    (Presence::Present, true) | (Presence::Absent, _) => {}
  }

  Ok(Some(
    match crate::explicit_answers::Presence::from(has_nonzero_value) {
      crate::explicit_answers::Presence::Present => Adjustment::Modified,
      crate::explicit_answers::Presence::Absent => Adjustment::Unchanged,
    },
  ))
}
