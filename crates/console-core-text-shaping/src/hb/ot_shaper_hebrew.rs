use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_font_reading::array::FontSlice;

use super::ot_shape_normalize::*;
use super::ot_shaper::*;
use super::{Tag, unicode};
use crate::hb::buffer::hb_buffer_t;
use crate::hb::ot_shape_plan::ShapePlan;
use crate::hb::unicode::Codepoint;
use crate::hb::unicode::{combining_class, modified_combining_class};

pub const HEBREW_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: None,
  override_features: None,
  create_data: None,
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_AUTO,
  decompose: None,
  compose: Some(|context, pair| {
    let Ok(composed) = compose(context, pair);
    composed
  }),
  setup_masks: None,
  gpos_tag: Some({
    let Ok(value) = Tag::new(b"hebr");
    value
  }),
  reorder_marks: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2, explicit_argument_3| {
      let Ok(explicit_value) = reorder_marks_hebrew(
        explicit_argument_0,
        explicit_argument_1,
        self::ReorderMarksHebrewArguments {
          start: explicit_argument_2,
          end: explicit_argument_3,
        },
      );
      explicit_value
    },
  ),
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE,
  fallback_position: true,
};

fn reorder_marks_hebrew(
  _: &ShapePlan,
  buffer: &mut hb_buffer_t,
  ReorderMarksHebrewArguments { start, end }: ReorderMarksHebrewArguments,
) -> core::result::Result<(), console_core_never::Never> {
  for i in start.wrapping_add(2)..end {
    let c0 = *match buffer.info.font_record(i.wrapping_sub(2)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    let c1 = *match buffer.info.font_record(i.wrapping_sub(1)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    let c2 = *match buffer.info.font_record(i.wrapping_sub(0)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };

    match crate::explicit_answers::Requirements::from(
      (({
        let Ok(explicit_value) = c0.modified_combining_class();
        explicit_value
      }) == modified_combining_class::CCC17
        || ({
          let Ok(explicit_value) = c0.modified_combining_class();
          explicit_value
        }) == modified_combining_class::CCC18)
        && (({
          let Ok(explicit_value) = c1.modified_combining_class();
          explicit_value
        }) == modified_combining_class::CCC10
          || ({
            let Ok(explicit_value) = c1.modified_combining_class();
            explicit_value
          }) == modified_combining_class::CCC14)
        && (({
          let Ok(explicit_value) = c2.modified_combining_class();
          explicit_value
        }) == modified_combining_class::CCC22
          || ({
            let Ok(explicit_value) = c2.modified_combining_class();
            explicit_value
          }) == combining_class::Below),
    ) {
      crate::explicit_answers::Requirements::Met => {
        let Ok(()) = buffer.merge_clusters(i.wrapping_sub(1)..i.wrapping_add(1));
        let Ok(pair) =
          console_core_number_conversion::indices(i.within_limits_subtract(1)..i.within_limits_add(1));

        match buffer.info.get_mut(pair) {
          Some(neighbors) => neighbors.reverse(),
          None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }

        break;
      }
      crate::explicit_answers::Requirements::Unmet => {}
    }
  }

  Ok(())
}

struct ReorderMarksHebrewArguments {
  start: u64,
  end: u64,
}

static S_DAGESH_FORMS: &[Codepoint] = &[
  0xFB30, 0xFB31, 0xFB32, 0xFB33, 0xFB34, 0xFB35, 0xFB36, 0x0000, 0xFB38, 0xFB39, 0xFB3A, 0xFB3B,
  0xFB3C, 0x0000, 0xFB3E, 0x0000, 0xFB40, 0xFB41, 0x0000, 0xFB43, 0xFB44, 0x0000, 0xFB46, 0xFB47,
  0xFB48, 0xFB49, 0xFB4A,
];

#[must_use]
fn compose(
  ctx: &hb_ot_shape_normalize_context_t,
  crate::arguments::Composition { base: a, next: b }: crate::arguments::Composition,
) -> core::result::Result<Option<Codepoint>, console_core_never::Never> {
  let Ok(explicit_value) = unicode::compose(crate::arguments::Composition { base: a, next: b });

  Ok(match explicit_value {
    Some(c) => Some(c),
    None => match crate::explicit_answers::Flag::from(ctx.plan.has_gpos_mark) {
      crate::explicit_answers::Flag::Clear => match b {
        0x05B4 => match a {
          0x05D9 => Some(0xFB1D),
          _ => None,
        },
        0x05B7 => match a {
          0x05D9 => Some(0xFB1F),
          0x05D0 => Some(0xFB2E),
          _ => None,
        },
        0x05B8 => match a {
          0x05D0 => Some(0xFB2F),
          _ => None,
        },
        0x05B9 => match a {
          0x05D5 => Some(0xFB4B),
          _ => None,
        },
        0x05BC => {
          let Ok(form) = compose_dagesh(a);
          form
        }
        0x05BF => match a {
          0x05D1 => Some(0xFB4C),
          0x05DB => Some(0xFB4D),
          0x05E4 => Some(0xFB4E),
          _ => None,
        },
        0x05C1 => match a {
          0x05E9 => Some(0xFB2A),
          0xFB49 => Some(0xFB2C),
          _ => None,
        },
        0x05C2 => match a {
          0x05E9 => Some(0xFB2B),
          0xFB49 => Some(0xFB2D),
          _ => None,
        },
        _ => None,
      },
      crate::explicit_answers::Flag::Set => None,
    },
  })
}

fn compose_dagesh(a: Codepoint) -> Result<Option<Codepoint>, console_core_never::Never> {
  Ok(match a {
    0x05D0..=0x05EA => {
      let Ok(a_u64) = console_core_number_conversion::wrapped::<_, u64>(a);
      let c = *match S_DAGESH_FORMS.font_record(a_u64.wrapping_sub(0x05D0)) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      };

      match c {
        0 => None,
        _ => Some(c),
      }
    }
    0xFB2A => Some(0xFB2C),
    0xFB2B => Some(0xFB2D),
    _ => None,
  })
}
