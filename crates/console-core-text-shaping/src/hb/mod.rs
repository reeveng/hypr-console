#![allow(
  non_camel_case_types,
  reason = "the internal shaping engine retains HarfBuzz identifiers so the algorithms and Unicode tables can be compared"
)]
#![allow(
  non_upper_case_globals,
  reason = "the internal shaping engine retains HarfBuzz identifiers so the algorithms and Unicode tables can be compared"
)]
#![allow(
  non_snake_case,
  reason = "the internal shaping engine retains HarfBuzz identifiers so the algorithms and Unicode tables can be compared"
)]

mod aat;
mod algs;
pub mod buffer;
mod cache;
mod charmap;
pub mod common;
pub mod face;
mod font_funcs;
mod glyph_metrics;
mod glyph_names;
mod kerning;
mod machine_cursor;
mod ot;
mod ot_layout;
mod ot_layout_common;
mod ot_layout_gpos_table;
mod ot_layout_gsub_table;
mod ot_layout_gsubgpos;
mod ot_map;
mod ot_shape;
mod ot_shape_fallback;
mod ot_shape_normalize;
pub mod ot_shape_plan;
mod ot_shaper;
mod ot_shaper_arabic;
#[path = "../../../../generated/console-core-text-shaping/ot_shaper_arabic_table.rs"]
#[rustfmt::skip]
mod ot_shaper_arabic_table;
mod ot_shaper_hangul;
mod ot_shaper_hebrew;
mod ot_shaper_indic;
mod ot_shaper_indic_machine;
mod syllable_machine;
#[path = "../../../../generated/console-core-text-shaping/ot_shaper_indic_table.rs"]
#[rustfmt::skip]
mod ot_shaper_indic_table;
mod ot_shaper_khmer;
mod ot_shaper_khmer_machine;
mod ot_shaper_myanmar;
mod ot_shaper_myanmar_machine;
mod ot_shaper_syllabic;
mod ot_shaper_thai;
mod ot_shaper_use;
mod ot_shaper_use_machine;
#[path = "../../../../generated/console-core-text-shaping/ot_shaper_use_table.rs"]
#[rustfmt::skip]
mod ot_shaper_use_table;
#[path = "../../../../generated/console-core-text-shaping/ot_shaper_vowel_constraints.rs"]
mod ot_shaper_vowel_constraints;
pub(crate) mod set_digest;
mod tables;
mod tag;
#[path = "../../../../generated/console-core-text-shaping/tag_table.rs"]
mod tag_table;
mod text_parser;
#[path = "../../../../generated/console-core-text-shaping/unicode_emoji_table.rs"]
#[rustfmt::skip]
mod unicode_emoji_table;
#[path = "../../../../generated/console-core-text-shaping/ucd_table.rs"]
#[rustfmt::skip]
mod ucd_table;
mod unicode;
mod unicode_table;

use console_core_font_reading::types::Tag;

use self::buffer::GlyphInfo;
use self::face::Shaper;

type hb_mask_t = u32;

use self::common::{Direction, Feature, Language, Script, script};
