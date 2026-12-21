#![allow(
  non_upper_case_globals,
  reason = "generated state tables keep their original symbol names and transition structure"
)]
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::buffer::{HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE, hb_buffer_t};

static _khmer_syllable_machine_actions: [u8; 29] = [
  0, 1, 0, 1, 1, 1, 2, 1, 5, 1, 6, 1, 7, 1, 8, 1, 9, 1, 10, 1, 11, 2, 2, 3, 2, 2, 4, 0, 0,
];
static _khmer_syllable_machine_key_offsets: [u16; 45] = [
  0, 5, 8, 11, 15, 18, 21, 25, 28, 32, 35, 40, 45, 48, 51, 55, 58, 61, 65, 68, 72, 75, 90, 100,
  103, 113, 122, 123, 129, 134, 141, 149, 158, 168, 171, 181, 190, 191, 197, 202, 209, 217, 226,
  0, 0,
];
static _khmer_syllable_machine_trans_keys: [u8; 232] = [
  20, 25, 26, 5, 6, 26, 5, 6, 15, 1, 2, 20, 26, 5, 6, 26, 5, 6, 26, 5, 6, 20, 26, 5, 6, 26, 5, 6,
  20, 26, 5, 6, 26, 5, 6, 20, 25, 26, 5, 6, 20, 25, 26, 5, 6, 26, 5, 6, 15, 1, 2, 20, 26, 5, 6,
  26, 5, 6, 26, 5, 6, 20, 26, 5, 6, 26, 5, 6, 20, 26, 5, 6, 26, 5, 6, 4, 15, 20, 21, 22, 23, 25,
  26, 27, 1, 2, 5, 6, 10, 11, 4, 20, 21, 22, 23, 25, 26, 27, 5, 6, 15, 1, 2, 4, 20, 21, 22, 23,
  25, 26, 27, 5, 6, 4, 20, 21, 22, 23, 26, 27, 5, 6, 27, 4, 23, 26, 27, 5, 6, 4, 26, 27, 5, 6, 4,
  20, 23, 26, 27, 5, 6, 4, 20, 21, 23, 26, 27, 5, 6, 4, 20, 21, 22, 23, 26, 27, 5, 6, 4, 20, 21,
  22, 23, 25, 26, 27, 5, 6, 15, 1, 2, 4, 20, 21, 22, 23, 25, 26, 27, 5, 6, 4, 20, 21, 22, 23, 26,
  27, 5, 6, 27, 4, 23, 26, 27, 5, 6, 4, 26, 27, 5, 6, 4, 20, 23, 26, 27, 5, 6, 4, 20, 21, 23, 26,
  27, 5, 6, 4, 20, 21, 22, 23, 26, 27, 5, 6, 20, 26, 5, 6, 0, 0,
];
static _khmer_syllable_machine_single_lengths: [u8; 45] = [
  3, 1, 1, 2, 1, 1, 2, 1, 2, 1, 3, 3, 1, 1, 2, 1, 1, 2, 1, 2, 1, 9, 8, 1, 8, 7, 1, 4, 3, 5, 6, 7,
  8, 1, 8, 7, 1, 4, 3, 5, 6, 7, 2, 0, 0,
];
static _khmer_syllable_machine_range_lengths: [u8; 45] = [
  1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 3, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1,
  1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 0, 0,
];
static _khmer_syllable_machine_index_offsets: [u16; 45] = [
  0, 5, 8, 11, 15, 18, 21, 25, 28, 32, 35, 40, 45, 48, 51, 55, 58, 61, 65, 68, 72, 75, 88, 98,
  101, 111, 120, 122, 128, 133, 140, 148, 157, 167, 170, 180, 189, 191, 197, 202, 209, 217, 226,
  0, 0,
];
static _khmer_syllable_machine_cond_targs: [u8; 275] = [
  27, 31, 25, 1, 21, 25, 1, 21, 26, 26, 21, 27, 25, 1, 21, 27, 4, 21, 28, 5, 21, 27, 29, 7, 21,
  29, 7, 21, 27, 30, 9, 21, 30, 9, 21, 27, 32, 25, 1, 21, 37, 41, 35, 12, 21, 35, 12, 21, 36, 36,
  21, 37, 35, 12, 21, 37, 15, 21, 38, 16, 21, 37, 39, 18, 21, 39, 18, 21, 37, 40, 20, 21, 40, 20,
  21, 33, 22, 37, 39, 40, 38, 41, 35, 36, 22, 42, 32, 21, 23, 27, 29, 30, 28, 32, 25, 26, 10, 21,
  24, 24, 21, 23, 27, 29, 30, 28, 31, 25, 26, 0, 21, 2, 27, 29, 30, 28, 25, 26, 3, 21, 26, 21, 2,
  28, 27, 26, 4, 21, 2, 28, 26, 5, 21, 2, 27, 28, 29, 26, 6, 21, 2, 27, 29, 28, 30, 26, 8, 21,
  23, 27, 29, 30, 28, 25, 26, 3, 21, 23, 27, 29, 30, 28, 31, 25, 26, 3, 21, 34, 34, 21, 33, 37,
  39, 40, 38, 41, 35, 36, 11, 21, 13, 37, 39, 40, 38, 35, 36, 14, 21, 36, 21, 13, 38, 37, 36, 15,
  21, 13, 38, 36, 16, 21, 13, 37, 38, 39, 36, 17, 21, 13, 37, 39, 38, 40, 36, 19, 21, 33, 37, 39,
  40, 38, 35, 36, 14, 21, 37, 35, 12, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21,
  21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21,
  21, 21, 21, 21, 21, 0, 0,
];
static _khmer_syllable_machine_cond_actions: [u8; 275] = [
  5, 5, 5, 0, 15, 5, 0, 15, 0, 0, 15, 5, 5, 0, 15, 5, 0, 15, 5, 0, 15, 5, 5, 0, 15, 5, 0, 15, 5,
  5, 0, 15, 5, 0, 15, 5, 5, 5, 0, 15, 5, 21, 21, 0, 17, 21, 0, 19, 0, 0, 17, 5, 21, 0, 17, 5, 0,
  17, 5, 0, 17, 5, 5, 0, 17, 5, 0, 17, 5, 5, 0, 17, 5, 0, 17, 0, 5, 5, 5, 5, 5, 21, 21, 0, 5, 24,
  5, 7, 0, 5, 5, 5, 5, 5, 5, 0, 0, 9, 5, 5, 9, 0, 5, 5, 5, 5, 5, 5, 0, 0, 9, 0, 5, 5, 5, 5, 5, 0,
  0, 9, 0, 9, 0, 5, 5, 0, 0, 9, 0, 5, 0, 0, 9, 0, 5, 5, 5, 0, 0, 9, 0, 5, 5, 5, 5, 0, 0, 9, 0, 5,
  5, 5, 5, 5, 0, 0, 9, 0, 5, 5, 5, 5, 5, 5, 0, 0, 9, 21, 21, 11, 0, 5, 5, 5, 5, 21, 21, 0, 0, 11,
  0, 5, 5, 5, 5, 21, 0, 0, 11, 0, 11, 0, 5, 5, 0, 0, 11, 0, 5, 0, 0, 11, 0, 5, 5, 5, 0, 0, 11, 0,
  5, 5, 5, 5, 0, 0, 11, 0, 5, 5, 5, 5, 21, 0, 0, 11, 5, 21, 0, 13, 15, 15, 15, 15, 15, 15, 15,
  15, 15, 15, 15, 17, 19, 17, 17, 17, 17, 17, 17, 17, 17, 0, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 11,
  11, 11, 11, 11, 11, 11, 11, 11, 13, 0, 0,
];
static _khmer_syllable_machine_to_state_actions: [u8; 45] = [
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
static _khmer_syllable_machine_from_state_actions: [u8; 45] = [
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
static _khmer_syllable_machine_eof_trans: [u16; 45] = [
  231, 232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248, 249,
  250, 251, 252, 253, 254, 255, 256, 257, 258, 259, 260, 261, 262, 263, 264, 265, 266, 267, 268,
  269, 270, 271, 272, 273, 0, 0,
];
static khmer_syllable_machine_start: u8 = 21;

#[derive(Clone, Copy)]
pub enum SyllableType {
  ConsonantSyllable,
  BrokenCluster,
  NonKhmerCluster,
}

impl From<SyllableType> for u8 {
  fn from(value: SyllableType) -> Self {
    match value {
      SyllableType::ConsonantSyllable => 0,
      SyllableType::BrokenCluster => 1,
      SyllableType::NonKhmerCluster => 2,
    }
  }
}

static TRANSITIONS: super::syllable_machine::Transitions = super::syllable_machine::Transitions {
  targets: &_khmer_syllable_machine_cond_targs,
  actions: &_khmer_syllable_machine_cond_actions,
  starts: &_khmer_syllable_machine_from_state_actions,
  resets: &_khmer_syllable_machine_to_state_actions,
  finish: &_khmer_syllable_machine_eof_trans,
};

fn transition_index(
  state: u8,
  category: Option<u8>,
) -> Result<Option<u16>, console_core_font_reading::ReadError> {
  use console_core_font_reading::ReadError;
  let key = match category {
    Some(key) => key,
    None => return Ok(None),
  };
  let first = ::core::result::Result::<&_, _>::copied(
    _khmer_syllable_machine_key_offsets.font_record(state),
  )?;
  let checked_value = _khmer_syllable_machine_index_offsets.font_record(state)?;
  let mut index = *checked_value;
  let singles = ::core::result::Result::<&_, _>::copied(
    _khmer_syllable_machine_single_lengths.font_record(state),
  )?;
  let ranges = ::core::result::Result::<&_, _>::copied(
    _khmer_syllable_machine_range_lengths.font_record(state),
  )?;
  let Ok(start) = console_core_number_conversion::index(first);
  let keys = _khmer_syllable_machine_trans_keys
    .get(start..)
    .ok_or(ReadError::OutOfBounds)?;
  let Ok(count) = console_core_number_conversion::index(singles);
  let (single_keys, rest) = keys.split_at_checked(count).ok_or(ReadError::OutOfBounds)?;

  match single_keys.binary_search(&key) {
    Ok(position) => {
      let offset = u16::try_from(position).map_err(|_too_large| ReadError::OutOfBounds)?;
      return Ok(Some(index.saturating_add(offset)));
    }
    Err(_insertion_point) => index = index.saturating_add(u16::from(singles)),
  }

  let Ok(limit) = console_core_number_conversion::index(ranges);

  for pair in rest.chunks_exact(2).take(limit) {
    let (lower, upper) = match pair {
      [lower, upper] => (*lower, *upper),
      _ => return Err(ReadError::OutOfBounds),
    };

    match crate::explicit_answers::Membership::from((lower..=upper).contains(&key)) {
      crate::explicit_answers::Membership::Included => break,
      crate::explicit_answers::Membership::Excluded => index = index.saturating_add(1),
    }
  }

  Ok(Some(index))
}

fn transition_action(offset: u8) -> Result<u8, console_core_font_reading::ReadError> {
  let count =
    ::core::result::Result::<&_, _>::copied(_khmer_syllable_machine_actions.font_record(offset))?;
  let last = offset.saturating_add(count);
  let action =
    ::core::result::Result::<&_, _>::copied(_khmer_syllable_machine_actions.font_record(last))?;
  Ok(action)
}

pub fn find_syllables_khmer(buffer: &mut hb_buffer_t) -> Result<(), console_core_never::Never> {
  let mut ts = 0;
  let mut te = 0;
  let mut act = 0;
  let mut p = 0u64;
  let eof = buffer.len;
  let mut syllable_serial = 1u8;
  let mut state = khmer_syllable_machine_start;

  for _transition in 0..buffer.max_ops {
    let category = match Equality::from(p == eof) {
      Equality::Equal => None,
      Equality::Unequal => {
        let glyph = match buffer.info.font_record(p) {
          Ok(value) => value,
          Err(_missing) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        };
        Some(glyph.shaper_category)
      }
    };
    let next = transition_index(state, category).and_then(|index| TRANSITIONS.step(state, index));
    let step = match next {
      Ok(step) => step,
      Err(_invalid_state) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    state = step.state;

    match step.start {
      0 => {}
      _ => ts = p,
    }

    let action = match transition_action(step.action) {
      Ok(value) => value,
      Err(_invalid_action) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };

    match action {
      2 => {
        te = u64::wrapping_add(p, 1);
      }
      3 => {
        te = p.wrapping_add(1);
        act = 2;
      }
      4 => {
        te = p.wrapping_add(1);
        act = 3;
      }
      5 => {
        te = u64::wrapping_add(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::NonKhmerCluster,
          buffer,
        );
      }
      6 => {
        te = p;
        p = u64::wrapping_sub(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::ConsonantSyllable,
          buffer,
        );
      }
      7 => {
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
      8 => {
        te = p;
        p = u64::wrapping_sub(p, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::NonKhmerCluster,
          buffer,
        );
      }
      9 => {
        p = u64::wrapping_sub(te, 1);

        let Ok(()) = found_syllable(
          ts..te,
          &mut syllable_serial,
          SyllableType::ConsonantSyllable,
          buffer,
        );
      }
      10 => {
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
      11 => match act {
        2 => {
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
        3 => {
          p = u64::wrapping_sub(te, 1);

          let Ok(()) = found_syllable(
            ts..te,
            &mut syllable_serial,
            SyllableType::NonKhmerCluster,
            buffer,
          );
        }

        _ => {}
      },

      _ => {}
    }

    match Equality::from(p == eof) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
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
) -> Result<(), console_core_never::Never> {
  for i in start..end {
    match buffer.info.font_record_mut(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }
    .layout
    .syllable = u8::wrapping_shl(*syllable_serial, 4_u32) | u8::from(kind);
  }

  *syllable_serial = u8::wrapping_add(*syllable_serial, 1);

  match Equality::from(*syllable_serial == 16) {
    Equality::Equal => {
      *syllable_serial = 1;
    }
    Equality::Unequal => {}
  }

  Ok(())
}
