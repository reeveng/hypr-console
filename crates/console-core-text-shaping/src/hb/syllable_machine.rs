use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_font_reading::{ReadError, array::FontSlice};

pub(super) struct Transitions {
  pub targets: &'static [u8],
  pub actions: &'static [u8],
  pub starts: &'static [u8],
  pub resets: &'static [u8],
  pub finish: &'static [u16],
}

pub(super) struct Step {
  pub state: u8,
  pub action: u8,
  pub start: u8,
  pub reset: u8,
}

impl Transitions {
  pub fn step(&self, state: u8, transition: Option<u16>) -> Result<Step, ReadError> {
    let index = self.step_transition(state, transition)?;
    let target = ::core::result::Result::<&_, _>::copied(self.targets.font_record(index))?;
    let action = self.actions.font_record(index)?;
    let start = self.starts.font_record(state)?;
    let reset = self.resets.font_record(target)?;
    Ok(Step {
      state: target,
      action: *action,
      start: *start,
      reset: *reset,
    })
  }

  fn step_transition(&self, state: u8, transition: Option<u16>) -> Result<u16, ReadError> {
    Ok(match transition {
      Some(index) => index,
      None => {
        let final_transition = self.finish.font_record(state)?;
        final_transition
          .checked_sub(1)
          .ok_or(ReadError::OutOfBounds)?
      }
    })
  }
}

pub(super) struct CharacterClasses {
  pub first: u8,
  pub classes: &'static [u8],
  pub keys: &'static [u8],
  pub offsets: &'static [u16],
  pub indices: &'static [u8],
  pub defaults: &'static [u8],
}

impl CharacterClasses {
  pub fn transition(&self, state: u8, category: Option<u8>) -> Result<Option<u16>, ReadError> {
    let value = match category {
      None => return Ok(None),
      Some(value) => value,
    };
    let fallback = ::core::result::Result::<&_, _>::copied(self.defaults.font_record(state))?;
    let relative = match value.checked_sub(self.first) {
      Some(index) => index,
      None => return Ok(Some(u16::from(fallback))),
    };
    let class = match self.classes.font_record(relative) {
      Ok(&class) => class,
      Err(_unclassified) => return Ok(Some(u16::from(fallback))),
    };
    let pair = u16::from(state).within_limits_multiply(2);
    let lower = ::core::result::Result::<&_, _>::copied(self.keys.font_record(pair))?;
    let upper =
      ::core::result::Result::<&_, _>::copied(self.keys.font_record(pair.within_limits_add(1)))?;

    match console_core_arithmetic::checked_in(class, lower..=upper) {
      Ok(class_2) => {
        let offset = ::core::result::Result::<&_, _>::copied(self.offsets.font_record(state))?;
        let index = offset.within_limits_add(u16::from(class_2.within_limits_subtract(lower)));
        let transition =
          ::core::result::Result::<&_, _>::copied(self.indices.font_record(index))?;
        Ok(Some(u16::from(transition)))
      }
      Err(_out_of_range) => Ok(Some(u16::from(fallback))),
    }
  }
}

#[test]
fn final_consonant_is_assigned_to_a_syllable() -> Result<(), super::buffer::BufferLimit> {
  use super::buffer::{GlyphInfo, hb_buffer_t};
  use super::{
    ot_shaper_indic_machine, ot_shaper_khmer_machine, ot_shaper_myanmar_machine,
    ot_shaper_use_machine,
  };
  type Scanner = fn(&mut hb_buffer_t) -> Result<(), console_core_never::Never>;

  let scanners: [(Scanner, u8); 4] = [
    (
      ot_shaper_indic_machine::find_syllables_indic,
      u8::from(ot_shaper_indic_machine::SyllableType::ConsonantSyllable),
    ),
    (
      ot_shaper_khmer_machine::find_syllables_khmer,
      u8::from(ot_shaper_khmer_machine::SyllableType::ConsonantSyllable),
    ),
    (
      ot_shaper_myanmar_machine::find_syllables_myanmar,
      u8::from(ot_shaper_myanmar_machine::SyllableType::ConsonantSyllable),
    ),
    (
      ot_shaper_use_machine::find_syllables,
      u8::from(ot_shaper_use_machine::SyllableType::StandardCluster),
    ),
  ];
  for (scan, kind) in scanners {
    let Ok(mut buffer) = hb_buffer_t::new();
    buffer.info.push(GlyphInfo {
      shaper_category: 1,
      ..Default::default()
    });
    buffer.len = 1;
    let Ok(()) = scan(&mut buffer);
    let glyph = buffer
      .info
      .first()
      .ok_or(super::buffer::BufferLimit::GlyphIndex)?;
    assert_eq!(glyph.layout.syllable, 0x10 | kind);
    let Ok(state) = buffer.state();
    assert!(matches!(state, super::buffer::BufferState::Ready));
  }

  Ok(())
}
