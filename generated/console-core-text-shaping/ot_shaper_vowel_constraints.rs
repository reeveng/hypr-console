use super::buffer::hb_buffer_t;
use super::{GlyphInfo, Script, script};
use crate::BufferFlags;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_never::Never;

enum VowelConstraint {
  Pair,
  Triple,
  Unrestricted,
}

fn constraint(script: Script, glyphs: &[GlyphInfo]) -> Result<VowelConstraint, Never> {
  let (a, b, suffix) = match glyphs {
    [first, second, rest @ ..] => (first.glyph_id, second.glyph_id, rest),
    [] | [_] => return Ok(VowelConstraint::Unrestricted),
  };

  Ok(match (script, a, b) {
    (script::DEVANAGARI, 0x0930, 0x094D) => match suffix {
      [
        GlyphInfo {
          glyph_id: 0x0907, ..
        },
        ..,
      ] => VowelConstraint::Triple,
      _ => VowelConstraint::Unrestricted,
    },
    (
      script::DEVANAGARI,
      0x0905,
      0x093A | 0x093B | 0x093E | 0x0945 | 0x0946 | 0x0949 | 0x094A | 0x094B | 0x094C | 0x094F
      | 0x0956 | 0x0957,
    ) => VowelConstraint::Pair,
    (script::DEVANAGARI, 0x0906, 0x093A | 0x0945..=0x0947 | 0x0948) => VowelConstraint::Pair,
    (script::DEVANAGARI, 0x0909, 0x0941) => VowelConstraint::Pair,
    (script::DEVANAGARI, 0x090F, 0x0945..=0x0947) => VowelConstraint::Pair,
    (script::BENGALI, 0x0985, 0x09BE) => VowelConstraint::Pair,
    (script::BENGALI, 0x098B, 0x09C3) => VowelConstraint::Pair,
    (script::BENGALI, 0x098C, 0x09E2) => VowelConstraint::Pair,
    (script::GURMUKHI, 0x0A05, 0x0A3E | 0x0A48 | 0x0A4C) => VowelConstraint::Pair,
    (script::GURMUKHI, 0x0A72, 0x0A3F | 0x0A40 | 0x0A47) => VowelConstraint::Pair,
    (script::GURMUKHI, 0x0A73, 0x0A41 | 0x0A42 | 0x0A4B) => VowelConstraint::Pair,
    (script::GUJARATI, 0x0A85, 0x0ABE | 0x0AC5 | 0x0AC7 | 0x0AC8 | 0x0AC9 | 0x0ACB | 0x0ACC) => {
      VowelConstraint::Pair
    }
    (script::GUJARATI, 0x0AC5, 0x0ABE) => VowelConstraint::Pair,
    (script::ORIYA, 0x0B05, 0x0B3E) => VowelConstraint::Pair,
    (script::ORIYA, 0x0B0F | 0x0B13, 0x0B57) => VowelConstraint::Pair,
    (script::TAMIL, 0x0B85, 0x0BC2) => VowelConstraint::Pair,
    (script::TELUGU, 0x0C12, 0x0C4C | 0x0C55) => VowelConstraint::Pair,
    (script::TELUGU, 0x0C3F | 0x0C46 | 0x0C4A, 0x0C55) => VowelConstraint::Pair,
    (script::KANNADA, 0x0C89 | 0x0C8B, 0x0CBE) => VowelConstraint::Pair,
    (script::KANNADA, 0x0C92, 0x0CCC) => VowelConstraint::Pair,
    (script::MALAYALAM, 0x0D07 | 0x0D09, 0x0D57) => VowelConstraint::Pair,
    (script::MALAYALAM, 0x0D0E, 0x0D46) => VowelConstraint::Pair,
    (script::MALAYALAM, 0x0D12, 0x0D3E | 0x0D57) => VowelConstraint::Pair,
    (script::SINHALA, 0x0D85, 0x0DCF..=0x0DD1) => VowelConstraint::Pair,
    (script::SINHALA, 0x0D8B | 0x0D8F | 0x0D94, 0x0DDF) => VowelConstraint::Pair,
    (script::SINHALA, 0x0D8D, 0x0DD8) => VowelConstraint::Pair,
    (script::SINHALA, 0x0D91, 0x0DCA | 0x0DD9 | 0x0DDA | 0x0DDC | 0x0DDD | 0x0DDE) => {
      VowelConstraint::Pair
    }
    (script::BRAHMI, 0x11005, 0x11038) => VowelConstraint::Pair,
    (script::BRAHMI, 0x1100B, 0x1103E) => VowelConstraint::Pair,
    (script::BRAHMI, 0x1100F, 0x11042) => VowelConstraint::Pair,
    (script::KHOJKI, 0x11200, 0x1122C | 0x11231 | 0x11233) => VowelConstraint::Pair,
    (script::KHOJKI, 0x11206, 0x1122C) => VowelConstraint::Pair,
    (script::KHOJKI, 0x1122C, 0x11230 | 0x11231) => VowelConstraint::Pair,
    (script::KHOJKI, 0x11240, 0x1122E) => VowelConstraint::Pair,
    (script::KHUDAWADI, 0x112B0, 0x112E0 | 0x112E5 | 0x112E6 | 0x112E7 | 0x112E8) => {
      VowelConstraint::Pair
    }
    (script::TIRHUTA, 0x11481, 0x114B0) => VowelConstraint::Pair,
    (script::TIRHUTA, 0x1148B | 0x1148D, 0x114BA) => VowelConstraint::Pair,
    (script::TIRHUTA, 0x114AA, 0x114B5 | 0x114B6) => VowelConstraint::Pair,
    (script::MODI, 0x11600 | 0x11601, 0x11639 | 0x1163A) => VowelConstraint::Pair,
    (script::TAKRI, 0x11680, 0x116AD | 0x116B4 | 0x116B5) => VowelConstraint::Pair,
    (script::TAKRI, 0x11686, 0x116B2) => VowelConstraint::Pair,
    _ => VowelConstraint::Unrestricted,
  })
}

fn insert_circle(buffer: &mut hb_buffer_t) -> Result<(), Never> {
  let start = buffer.out_len;
  let Ok(()) = buffer.output_glyph(0x25CC);
  let Ok(range) = console_core_number_conversion::indices(start..buffer.out_len);
  let Ok(output) = buffer.out_info_mut();

  match output.get_mut(range) {
    Some([inserted]) => inserted.clear_continuation(),
    Some([]) => Ok(()),
    Some(_) | None => buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
}

pub fn preprocess_text_vowel_constraints(buffer: &mut hb_buffer_t) -> Result<(), Never> {
  use crate::explicit_answers::Membership;

  match Membership::from(
    buffer
      .flags
      .contains(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE),
  ) {
    Membership::Included => return Ok(()),
    Membership::Excluded => {}
  }

  let Ok(()) = buffer.clear_output();
  let script = match buffer.script {
    Some(script) => script,
    None => return buffer.sync(),
  };
  buffer.idx = 0;

  for _step in 0..buffer.len.within_limits_subtract(1) {
    let Ok(range) = console_core_number_conversion::indices(buffer.idx..buffer.len);
    let pending = match buffer.info.get(range) {
      Some([] | [_]) => break,
      Some(glyphs) => glyphs,
      None => {
        let Ok(()) = buffer.record_limit(crate::BufferLimit::GlyphIndex);
        break;
      }
    };
    let Ok(rule) = constraint(script, pending);
    let Ok(()) = buffer.next_glyph();

    match rule {
      VowelConstraint::Unrestricted => continue,
      VowelConstraint::Triple => {
        let Ok(()) = buffer.next_glyph();
      }
      VowelConstraint::Pair => {}
    }

    let Ok(()) = insert_circle(buffer);
    let Ok(()) = buffer.next_glyph();
  }

  buffer.sync()
}
