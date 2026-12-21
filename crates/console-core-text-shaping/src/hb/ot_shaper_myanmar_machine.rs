#![allow(
  non_upper_case_globals,
  reason = "generated state tables keep their original symbol names and transition structure"
)]
use console_core_font_reading::array::FontSlice;

use super::buffer::{HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE, hb_buffer_t};

static _myanmar_syllable_machine_trans_keys: [u8; 108] = [
  0, 22, 1, 22, 3, 22, 3, 22, 1, 22, 3, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 3, 22, 0, 8, 1,
  22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 3, 22, 3, 22,
  1, 22, 3, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 3, 22, 0, 8, 1, 22, 1, 22, 1, 22, 1, 22, 1,
  22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 1, 22, 0, 22, 0, 8, 0, 0,
];
static _myanmar_syllable_machine_char_class: [u8; 57] = [
  0, 0, 1, 2, 3, 3, 4, 5, 6, 7, 7, 4, 4, 4, 8, 4, 4, 9, 4, 10, 11, 12, 13, 4, 4, 4, 4, 4, 4, 4,
  4, 14, 4, 4, 15, 16, 17, 18, 19, 20, 21, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 22,
];
static _myanmar_syllable_machine_index_offsets: [u16; 55] = [
  0, 23, 45, 65, 85, 107, 127, 149, 171, 193, 215, 237, 257, 266, 288, 310, 332, 354, 376, 398,
  420, 442, 464, 486, 508, 530, 550, 570, 592, 612, 634, 656, 678, 700, 722, 742, 751, 773, 795,
  817, 839, 861, 883, 905, 927, 949, 971, 993, 1015, 1037, 1059, 1081, 1104, 0, 0,
];
static _myanmar_syllable_machine_indices: [u8; 1115] = [
  2, 3, 4, 5, 1, 6, 7, 2, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 24, 25, 26,
  23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 27, 26, 23, 27, 23, 23,
  23, 23, 23, 23, 23, 32, 41, 23, 23, 23, 23, 38, 23, 23, 27, 26, 23, 27, 23, 23, 23, 23, 23, 23,
  23, 23, 23, 23, 23, 23, 23, 38, 23, 23, 27, 42, 23, 26, 23, 27, 38, 23, 23, 23, 23, 23, 23, 23,
  27, 23, 23, 23, 23, 38, 23, 23, 27, 26, 23, 27, 23, 23, 23, 23, 23, 23, 23, 23, 27, 23, 23, 23,
  23, 38, 23, 23, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 43, 23, 23, 32, 44, 45, 23, 23, 23, 38,
  23, 44, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 23, 23, 23, 32, 23, 23, 23, 23, 23, 38, 23, 23,
  27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 43, 23, 23, 32, 23, 23, 23, 23, 23, 38, 23, 23, 27, 24,
  23, 26, 23, 27, 28, 23, 23, 23, 43, 23, 23, 32, 44, 23, 23, 23, 23, 38, 23, 23, 27, 24, 23, 26,
  23, 27, 28, 23, 23, 23, 43, 23, 23, 32, 44, 23, 23, 23, 23, 38, 23, 44, 27, 26, 23, 27, 23, 23,
  23, 23, 23, 23, 23, 32, 23, 23, 23, 23, 23, 38, 23, 23, 27, 2, 23, 23, 23, 23, 23, 23, 23, 2,
  24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 23, 32, 23, 23, 23, 23, 23, 38, 23, 23, 27, 24, 23,
  26, 23, 27, 28, 23, 23, 23, 23, 30, 23, 32, 23, 23, 23, 23, 23, 38, 23, 23, 27, 24, 23, 26, 23,
  27, 28, 23, 23, 23, 29, 30, 31, 32, 23, 23, 23, 23, 23, 38, 46, 23, 27, 24, 23, 26, 23, 27, 28,
  23, 23, 23, 29, 30, 31, 32, 23, 23, 23, 23, 23, 38, 23, 23, 27, 24, 23, 26, 23, 27, 28, 23, 23,
  23, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 23, 40, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29,
  30, 31, 32, 46, 23, 23, 23, 23, 38, 23, 40, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31,
  32, 46, 23, 23, 23, 23, 38, 23, 23, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 23,
  34, 23, 36, 23, 38, 23, 40, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 46, 34, 23,
  23, 23, 38, 23, 40, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 47, 34, 35, 36, 23,
  38, 23, 40, 27, 24, 23, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 23, 34, 35, 36, 23, 38, 23,
  40, 27, 24, 25, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 23, 40, 27,
  49, 48, 6, 48, 48, 48, 48, 48, 48, 48, 13, 50, 48, 48, 48, 48, 19, 48, 48, 6, 49, 51, 6, 51,
  51, 51, 51, 51, 51, 51, 51, 51, 51, 51, 51, 51, 19, 51, 51, 6, 52, 48, 49, 48, 6, 19, 48, 48,
  48, 48, 48, 48, 48, 6, 48, 48, 48, 48, 19, 48, 48, 6, 49, 48, 6, 48, 48, 48, 48, 48, 48, 48,
  48, 6, 48, 48, 48, 48, 19, 48, 48, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 53, 48, 48, 13, 54, 55,
  48, 48, 48, 19, 48, 54, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 48, 48, 48, 13, 48, 48, 48, 48, 48,
  19, 48, 48, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 53, 48, 48, 13, 48, 48, 48, 48, 48, 19, 48, 48,
  6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 53, 48, 48, 13, 54, 48, 48, 48, 48, 19, 48, 48, 6, 3, 48,
  49, 48, 6, 7, 48, 48, 48, 53, 48, 48, 13, 54, 48, 48, 48, 48, 19, 48, 54, 6, 49, 48, 6, 48, 48,
  48, 48, 48, 48, 48, 13, 48, 48, 48, 48, 48, 19, 48, 48, 6, 56, 48, 48, 48, 48, 48, 48, 48, 56,
  3, 4, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 6, 3, 48, 49,
  48, 6, 7, 48, 48, 48, 10, 11, 48, 13, 48, 48, 48, 48, 48, 19, 48, 48, 6, 3, 48, 49, 48, 6, 7,
  48, 48, 48, 48, 11, 48, 13, 48, 48, 48, 48, 48, 19, 48, 48, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48,
  10, 11, 12, 13, 48, 48, 48, 48, 48, 19, 57, 48, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12,
  13, 48, 48, 48, 48, 48, 19, 48, 48, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 14, 15,
  16, 17, 18, 19, 48, 21, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 57, 48, 48, 48, 48,
  19, 48, 21, 6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 57, 48, 48, 48, 48, 19, 48, 48,
  6, 3, 48, 49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 48, 15, 48, 17, 48, 19, 48, 21, 6, 3, 48,
  49, 48, 6, 7, 48, 48, 48, 10, 11, 12, 13, 57, 15, 48, 48, 48, 19, 48, 21, 6, 3, 48, 49, 48, 6,
  7, 48, 48, 48, 10, 11, 12, 13, 58, 15, 16, 17, 48, 19, 48, 21, 6, 3, 48, 49, 48, 6, 7, 48, 48,
  48, 10, 11, 12, 13, 48, 15, 16, 17, 48, 19, 48, 21, 6, 3, 4, 49, 48, 6, 7, 48, 48, 48, 10, 11,
  12, 13, 14, 15, 16, 17, 18, 19, 48, 21, 6, 24, 25, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32,
  59, 34, 35, 36, 37, 38, 39, 40, 27, 24, 60, 26, 23, 27, 28, 23, 23, 23, 29, 30, 31, 32, 33, 34,
  35, 36, 37, 38, 23, 40, 27, 2, 3, 4, 49, 48, 6, 7, 2, 2, 48, 10, 11, 12, 13, 14, 15, 16, 17,
  18, 19, 20, 21, 6, 2, 61, 61, 61, 61, 61, 61, 2, 2, 0, 0,
];
static _myanmar_syllable_machine_index_defaults: [u8; 55] = [
  1, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
  23, 48, 51, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
  48, 23, 23, 48, 61, 0, 0,
];
static _myanmar_syllable_machine_cond_targs: [u8; 64] = [
  0, 0, 1, 25, 35, 0, 26, 30, 49, 52, 37, 38, 39, 29, 41, 42, 44, 45, 46, 27, 48, 43, 26, 0, 2,
  12, 0, 3, 7, 13, 14, 15, 6, 17, 18, 20, 21, 22, 4, 24, 19, 11, 5, 8, 9, 10, 16, 23, 0, 0, 34,
  0, 28, 31, 32, 33, 36, 40, 47, 50, 51, 0, 0, 0,
];
static _myanmar_syllable_machine_cond_actions: [u8; 64] = [
  0, 3, 0, 0, 0, 4, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 0, 0, 8, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 10, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 12, 0,
  0,
];
static _myanmar_syllable_machine_to_state_actions: [u8; 55] = [
  1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
static _myanmar_syllable_machine_from_state_actions: [u8; 55] = [
  2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
static _myanmar_syllable_machine_eof_trans: [u16; 55] = [
  1, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
  24, 49, 52, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49,
  49, 24, 24, 49, 62, 0, 0,
];
static myanmar_syllable_machine_start: u8 = 0;

#[derive(Clone, Copy)]
pub enum SyllableType {
  ConsonantSyllable,
  PunctuationCluster,
  BrokenCluster,
  NonMyanmarCluster,
}

impl From<SyllableType> for u8 {
  fn from(value: SyllableType) -> Self {
    match value {
      SyllableType::ConsonantSyllable => 0,
      SyllableType::PunctuationCluster => 1,
      SyllableType::BrokenCluster => 2,
      SyllableType::NonMyanmarCluster => 3,
    }
  }
}

static TRANSITIONS: super::syllable_machine::Transitions = super::syllable_machine::Transitions {
  targets: &_myanmar_syllable_machine_cond_targs,
  actions: &_myanmar_syllable_machine_cond_actions,
  starts: &_myanmar_syllable_machine_from_state_actions,
  resets: &_myanmar_syllable_machine_to_state_actions,
  finish: &_myanmar_syllable_machine_eof_trans,
};

static CLASSES: super::syllable_machine::CharacterClasses =
  super::syllable_machine::CharacterClasses {
    first: 1,
    classes: &_myanmar_syllable_machine_char_class,
    keys: &_myanmar_syllable_machine_trans_keys,
    offsets: &_myanmar_syllable_machine_index_offsets,
    indices: &_myanmar_syllable_machine_indices,
    defaults: &_myanmar_syllable_machine_index_defaults,
  };

pub fn find_syllables_myanmar(
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), console_core_never::Never> {
  let mut ts = 0;
  let mut te = 0;
  let mut act = 0;
  let mut p = 0u64;
  let eof = buffer.len;
  let mut syllable_serial = 1u8;
  let mut state = myanmar_syllable_machine_start;

  for _transition in 0..buffer.max_ops {
    let category = match console_core_computer_concepts::Equality::from(p == eof) {
      console_core_computer_concepts::Equality::Equal => None,
      console_core_computer_concepts::Equality::Unequal => {
        let glyph = match buffer.info.font_record(p) {
          Ok(value) => value,
          Err(_missing) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        };
        Some(glyph.shaper_category)
      }
    };
    let next = CLASSES
      .transition(state, category)
      .and_then(|index| TRANSITIONS.step(state, index));
    let step = match next {
      Ok(step) => step,
      Err(_invalid_state) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    state = step.state;

    match step.start {
      0 => {}
      _ => ts = p,
    }

    let action = step.action;

    match action {
      8 => {
        te = u64::wrapping_add(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::ConsonantSyllable,
          buffer,
        );
      }
      4 => {
        te = u64::wrapping_add(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::NonMyanmarCluster,
          buffer,
        );
      }
      10 => {
        te = u64::wrapping_add(p, 1);

        {
          let Ok(()) = found_syllable(
            ts..te,
            &mut syllable_serial,
            SyllableType::BrokenCluster,
            buffer,
          );
          buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE;
        }
      }
      3 => {
        te = u64::wrapping_add(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::NonMyanmarCluster,
          buffer,
        );
      }
      7 => {
        te = p;
        p = u64::wrapping_sub(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::ConsonantSyllable,
          buffer,
        );
      }
      9 => {
        te = p;
        p = u64::wrapping_sub(p, 1);

        {
          let Ok(()) = found_syllable(
            ts..te,
            &mut syllable_serial,
            SyllableType::BrokenCluster,
            buffer,
          );
          buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE;
        }
      }
      12 => {
        te = p;
        p = u64::wrapping_sub(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::NonMyanmarCluster,
          buffer,
        );
      }
      11 => match act {
        2 => {
          p = u64::wrapping_sub(te, 1);

          let Ok(()) = found_syllable(
            ts..te,
            &mut syllable_serial,
            SyllableType::NonMyanmarCluster,
            buffer,
          );
        }
        3 => {
          p = u64::wrapping_sub(te, 1);

          {
            let Ok(()) = found_syllable(
              ts..te,
              &mut syllable_serial,
              SyllableType::BrokenCluster,
              buffer,
            );
            buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE;
          }
        }

        _ => {}
      },
      6 => {
        te = u64::wrapping_add(p, 1);

        act = 2;
      }
      5 => {
        te = u64::wrapping_add(p, 1);

        act = 3;
      }

      _ => {}
    }

    match console_core_computer_concepts::Equality::from(p == eof) {
      console_core_computer_concepts::Equality::Equal => return Ok(()),
      console_core_computer_concepts::Equality::Unequal => {}
    }

    match step.reset {
      0 => {}
      _ => ts = 0,
    }

    p = p.wrapping_add(1);
  }

  buffer.record_limit(crate::BufferLimit::Operations)
}

#[inline]
fn found_syllable(
  core::ops::Range { start, end }: core::ops::Range<u64>,
  syllable_serial: &mut u8,
  kind: SyllableType,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), console_core_never::Never> {
  for i in start..end {
    match buffer.info.font_record_mut(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }
    .layout
    .syllable = ::core::primitive::u8::wrapping_shl(*syllable_serial, 4_u32) | u8::from(kind);
  }

  *syllable_serial = u8::wrapping_add(*syllable_serial, 1);

  match console_core_computer_concepts::Equality::from(*syllable_serial == 16) {
    console_core_computer_concepts::Equality::Equal => {
      *syllable_serial = 1;
    }
    console_core_computer_concepts::Equality::Unequal => {}
  }

  Ok(())
}
