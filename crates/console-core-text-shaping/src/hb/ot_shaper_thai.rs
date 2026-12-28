use crate::explicit_answers::{AboveBaseMarkClass, Presence, Requirements, SaraAmClass};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::*;
use super::ot_shape_normalize::HB_OT_SHAPE_NORMALIZATION_MODE_AUTO;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::script;
use super::unicode::GeneralCategory;

pub const THAI_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: None,
  override_features: None,
  create_data: None,
  preprocess_text: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = preprocess_text(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_AUTO,
  decompose: None,
  compose: None,
  setup_masks: None,
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE,
  fallback_position: false,
};

#[derive(Clone, Copy, PartialEq)]
enum Consonant {
  NC,
  AC,
  RC,
  DC,
  Other,
}

impl From<Consonant> for u8 {
  fn from(value: Consonant) -> Self {
    match value {
      Consonant::NC => 0,
      Consonant::AC => 1,
      Consonant::RC => 2,
      Consonant::DC => 3,
      Consonant::Other => 4,
    }
  }
}

#[must_use]
fn get_consonant_type(u: u32) -> Result<Consonant, ::console_core_never::Never> {
  Ok(match u {
    0x0E1B | 0x0E1D | 0x0E1F => Consonant::AC,
    0x0E0D | 0x0E10 => Consonant::RC,
    0x0E0E | 0x0E0F => Consonant::DC,
    0x0E01..=0x0E2E => Consonant::NC,
    _ => Consonant::Other,
  })
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
  AV,
  BV,
  T,
  Other,
}

impl From<Mark> for u8 {
  fn from(value: Mark) -> Self {
    match value {
      Mark::AV => 0,
      Mark::BV => 1,
      Mark::T => 2,
      Mark::Other => 3,
    }
  }
}

#[must_use]
fn get_mark_type(u: u32) -> Result<Mark, ::console_core_never::Never> {
  Ok(match u {
    0x0E31 | 0x0E34..=0x0E37 | 0x0E47 | 0x0E4D..=0x0E4E => Mark::AV,
    0x0E38..=0x0E3A => Mark::BV,
    0x0E48..=0x0E4C => Mark::T,
    _ => Mark::Other,
  })
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
  NoChange,
  #[doc = " Shift combining-mark down."]
  SD,
  #[doc = " Shift combining-mark left."]
  SL,
  #[doc = " Shift combining-mark down-left."]
  ShiftDownLeft,
  #[doc = " Remove descender from base."]
  RD,
}

#[derive(Clone, Copy)]
struct PuaMapping {
  u: u16,
  win_pua: u16,
  mac_pua: u16,
}

impl PuaMapping {
  #[must_use]
  const fn new(
    crate::arguments::ThaiFallback {
      unicode: u,
      win_pua,
      mac_pua,
    }: crate::arguments::ThaiFallback,
  ) -> Result<Self, console_core_never::Never> {
    Ok(PuaMapping {
      u,
      win_pua,
      mac_pua,
    })
  }
}

static SD_MAPPINGS: &[PuaMapping] = &[
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E48,
      win_pua: 0xF70A,
      mac_pua: 0xF88B,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E49,
      win_pua: 0xF70B,
      mac_pua: 0xF88E,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4A,
      win_pua: 0xF70C,
      mac_pua: 0xF891,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4B,
      win_pua: 0xF70D,
      mac_pua: 0xF894,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4C,
      win_pua: 0xF70E,
      mac_pua: 0xF897,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E38,
      win_pua: 0xF718,
      mac_pua: 0xF89B,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E39,
      win_pua: 0xF719,
      mac_pua: 0xF89C,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E3A,
      win_pua: 0xF71A,
      mac_pua: 0xF89D,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0000,
      win_pua: 0x0000,
      mac_pua: 0x0000,
    });
    explicit_value
  }),
];

static SDL_MAPPINGS: &[PuaMapping] = &[
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E48,
      win_pua: 0xF705,
      mac_pua: 0xF88C,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E49,
      win_pua: 0xF706,
      mac_pua: 0xF88F,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4A,
      win_pua: 0xF707,
      mac_pua: 0xF892,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4B,
      win_pua: 0xF708,
      mac_pua: 0xF895,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4C,
      win_pua: 0xF709,
      mac_pua: 0xF898,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0000,
      win_pua: 0x0000,
      mac_pua: 0x0000,
    });
    explicit_value
  }),
];

static SL_MAPPINGS: &[PuaMapping] = &[
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E48,
      win_pua: 0xF713,
      mac_pua: 0xF88A,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E49,
      win_pua: 0xF714,
      mac_pua: 0xF88D,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4A,
      win_pua: 0xF715,
      mac_pua: 0xF890,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4B,
      win_pua: 0xF716,
      mac_pua: 0xF893,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4C,
      win_pua: 0xF717,
      mac_pua: 0xF896,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E31,
      win_pua: 0xF710,
      mac_pua: 0xF884,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E34,
      win_pua: 0xF701,
      mac_pua: 0xF885,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E35,
      win_pua: 0xF702,
      mac_pua: 0xF886,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E36,
      win_pua: 0xF703,
      mac_pua: 0xF887,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E37,
      win_pua: 0xF704,
      mac_pua: 0xF888,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E47,
      win_pua: 0xF712,
      mac_pua: 0xF889,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E4D,
      win_pua: 0xF711,
      mac_pua: 0xF899,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0000,
      win_pua: 0x0000,
      mac_pua: 0x0000,
    });
    explicit_value
  }),
];

static RD_MAPPINGS: &[PuaMapping] = &[
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E0D,
      win_pua: 0xF70F,
      mac_pua: 0xF89A,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0E10,
      win_pua: 0xF700,
      mac_pua: 0xF89E,
    });
    explicit_value
  }),
  ({
    let Ok(explicit_value) = PuaMapping::new(crate::arguments::ThaiFallback {
      unicode: 0x0000,
      win_pua: 0x0000,
      mac_pua: 0x0000,
    });
    explicit_value
  }),
];

fn pua_shape(
  u: u32,
  action: Action,
  face: &mut FontFuncsDispatch,
) -> Result<u32, console_core_never::Never> {
  let mappings = match action {
    Action::NoChange => return Ok(u),
    Action::SD => SD_MAPPINGS,
    Action::SL => SL_MAPPINGS,
    Action::ShiftDownLeft => SDL_MAPPINGS,
    Action::RD => RD_MAPPINGS,
  };

  for m in mappings {
    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(m.u);
        migrated_value
      }) == u,
    ) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    match Presence::from(
      ({
        let Ok(explicit_value) = face.nominal_glyph({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(m.win_pua);
          migrated_value
        });
        explicit_value
      })
      .is_some(),
    ) {
      Presence::Present => {
        return console_core_number_conversion::wrapped::<_, u32>(m.win_pua);
      }
      Presence::Absent => {}
    }

    match Presence::from(
      ({
        let Ok(explicit_value) = face.nominal_glyph({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(m.mac_pua);
          migrated_value
        });
        explicit_value
      })
      .is_some(),
    ) {
      Presence::Present => {
        return console_core_number_conversion::wrapped::<_, u32>(m.mac_pua);
      }
      Presence::Absent => {}
    }

    break;
  }

  Ok(u)
}

#[derive(Clone, Copy)]
enum AboveState {
  T0,
  T1,
  T2,
  T3,
}

impl From<AboveState> for u8 {
  fn from(value: AboveState) -> Self {
    match value {
      AboveState::T0 => 0,
      AboveState::T1 => 1,
      AboveState::T2 => 2,
      AboveState::T3 => 3,
    }
  }
}

static ABOVE_START_STATE: &[AboveState] = &[
  AboveState::T0,
  AboveState::T1,
  AboveState::T0,
  AboveState::T0,
  AboveState::T3,
];

#[derive(Clone, Copy)]
struct AboveStateMachineEdge {
  action: Action,
  next_state: AboveState,
}

impl AboveStateMachineEdge {
  #[must_use]
  const fn new(
    action: Action,
    next_state: AboveState,
  ) -> Result<Self, console_core_never::Never> {
    Ok(AboveStateMachineEdge { action, next_state })
  }
}

static ABOVE_STATE_MACHINE: &[[AboveStateMachineEdge; 3]] = &[
  [
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T3);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T0);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::SD, AboveState::T3);
      explicit_value
    }),
  ],
  [
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::SL, AboveState::T2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T1);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::ShiftDownLeft, AboveState::T2);
      explicit_value
    }),
  ],
  [
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T3);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::SL, AboveState::T3);
      explicit_value
    }),
  ],
  [
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T3);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T3);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = AboveStateMachineEdge::new(Action::NoChange, AboveState::T3);
      explicit_value
    }),
  ],
];

#[derive(Clone, Copy)]
enum BelowState {
  #[doc = " No descender."]
  B0,
  #[doc = " Removable descender."]
  B1,
  #[doc = " Strict descender."]
  B2,
}

impl From<BelowState> for u8 {
  fn from(value: BelowState) -> Self {
    match value {
      BelowState::B0 => 0,
      BelowState::B1 => 1,
      BelowState::B2 => 2,
    }
  }
}

static BELOW_START_STATE: &[BelowState] = &[
  BelowState::B0,
  BelowState::B0,
  BelowState::B1,
  BelowState::B2,
  BelowState::B2,
];

#[derive(Clone, Copy)]
struct BelowStateMachineEdge {
  action: Action,
  next_state: BelowState,
}

impl BelowStateMachineEdge {
  #[must_use]
  const fn new(
    action: Action,
    next_state: BelowState,
  ) -> Result<Self, console_core_never::Never> {
    Ok(BelowStateMachineEdge { action, next_state })
  }
}

static BELOW_STATE_MACHINE: &[[BelowStateMachineEdge; 3]] = &[
  [
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B0);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B0);
      explicit_value
    }),
  ],
  [
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B1);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::RD, BelowState::B2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B1);
      explicit_value
    }),
  ],
  [
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::SD, BelowState::B2);
      explicit_value
    }),
    ({
      let Ok(explicit_value) = BelowStateMachineEdge::new(Action::NoChange, BelowState::B2);
      explicit_value
    }),
  ],
];

fn do_pua_shaping(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let mut above_state = *match ABOVE_START_STATE.get({
    let Ok(converted_position) =
      ::console_core_number_conversion::index::<u8>(u8::from(Consonant::Other));
    converted_position
  }) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  };
  let mut below_state = *match BELOW_START_STATE.get({
    let Ok(converted_position) =
      ::console_core_number_conversion::index::<u8>(u8::from(Consonant::Other));
    converted_position
  }) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  };
  let mut base = 0;

  for i in 0..buffer.len {
    let Ok(mt) = get_mark_type(
      match buffer.info.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
      }
      .glyph_id,
    );

    match Equality::from(mt == Mark::Other) {
      Equality::Equal => {
        let Ok(ct) = get_consonant_type(
          match buffer.info.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
          }
          .glyph_id,
        );
        above_state = *match ABOVE_START_STATE.get({
          let Ok(converted_position) =
            ::console_core_number_conversion::index::<u8>(u8::from(ct));
          converted_position
        }) {
          Some(element) => element,
          None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        };
        below_state = *match BELOW_START_STATE.get({
          let Ok(converted_position) =
            ::console_core_number_conversion::index::<u8>(u8::from(ct));
          converted_position
        }) {
          Some(element) => element,
          None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        };
        base = i;
        continue;
      }
      Equality::Unequal => {}
    }

    let above_edge = *match match ABOVE_STATE_MACHINE.get({
      let Ok(converted_position) =
        ::console_core_number_conversion::index::<u8>(u8::from(above_state));
      converted_position
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }
    .get({
      let Ok(converted_position) = ::console_core_number_conversion::index::<u8>(u8::from(mt));
      converted_position
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    let below_edge = *match match BELOW_STATE_MACHINE.get({
      let Ok(converted_position) =
        ::console_core_number_conversion::index::<u8>(u8::from(below_state));
      converted_position
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }
    .get({
      let Ok(converted_position) = ::console_core_number_conversion::index::<u8>(u8::from(mt));
      converted_position
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    above_state = above_edge.next_state;
    below_state = below_edge.next_state;

    let action = match Equality::from(above_edge.action == Action::NoChange) {
      Equality::Unequal => above_edge.action,
      Equality::Equal => below_edge.action,
    };

    let Ok(()) = buffer.unsafe_to_break(Some(base), Some(i));

    match Equality::from(action == Action::RD) {
      Equality::Equal => {
        match buffer.info.font_record_mut(base) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id = {
          let Ok(explicit_value) = pua_shape(
            match buffer.info.font_record(base) {
              Ok(element) => element,
              Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
            }
            .glyph_id,
            action,
            face,
          );
          explicit_value
        };
      }
      Equality::Unequal => {
        match buffer.info.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id = {
          let Ok(explicit_value) = pua_shape(
            match buffer.info.font_record(i) {
              Ok(element) => element,
              Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
            }
            .glyph_id,
            action,
            face,
          );
          explicit_value
        };
      }
    }
  }

  Ok(())
}

fn preprocess_text(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match preprocess_text_checked(plan, face, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn preprocess_text_checked(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let Ok(()) = buffer.clear_output();
  buffer.idx = 0;

  let idx_steps = buffer.idx..buffer.len;

  for _idx_step in idx_steps {
    match Requirements::from(buffer.idx < buffer.len) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let current = buffer.cur(0)?;
    let u = (current).glyph_id;

    {
      let Ok(explicit_value) = is_sara_am(u);

      match explicit_value {
        SaraAmClass::Other => {
          let Ok(()) = buffer.next_glyph();
          continue;
        }
        SaraAmClass::SaraAm => {}
      }
    }

    let Ok(()) = buffer.output_glyph({
      let Ok(explicit_value) = nikhahit_from_sara_am(u);
      explicit_value
    });

    prepare_replace_glyph(buffer, u)?;
  }

  let Ok(()) = buffer.sync();

  finish_script(plan, face, buffer)
}

fn prepare_replace_glyph(buffer: &mut hb_buffer_t, u: u32) -> Result<(), crate::BufferLimit> {
  {
    let out_idx = buffer.out_len.wrapping_sub(1);
    let Ok(buffer_out_info_mut) = buffer.out_info_mut();
    let Ok(out_idx_index) = console_core_number_conversion::index(out_idx);
    let glyph_2 = buffer_out_info_mut
      .get(out_idx_index)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let mut info = *glyph_2;
    let Ok(()) = info.set_continuation(&mut buffer.scratch_flags);
  }

  let Ok(()) = buffer.replace_glyph({
    let Ok(explicit_value) = sara_aa_from_sara_am(u);
    explicit_value
  });

  let end = buffer.out_len;

  let start = prepare_idx_step(buffer, end)?;

  match start {
    0 => {}
    _ => {
      let Ok(()) = buffer.merge_out_grapheme_clusters(start.wrapping_sub(1)..end);
    }
  }

  Ok(())
}

fn prepare_idx_step(buffer: &mut hb_buffer_t, end: u64) -> Result<u64, crate::BufferLimit> {
  let glyph_3 = ({
    let Ok(explicit_value) = buffer.out_info_mut();
    explicit_value
  })
  .get_mut({
    let Ok(position) = console_core_number_conversion::index(end.wrapping_sub(2));
    position
  })
  .ok_or(crate::BufferLimit::GlyphIndex)?;
  let Ok(()) = glyph_3.set_general_category(GeneralCategory::NON_SPACING_MARK);

  let start = nikhahit_position(buffer, end)?;

  match crate::explicit_answers::LowerBound::from(start.wrapping_add(2) < end) {
    crate::explicit_answers::LowerBound::Below => {
      reposition_nikhahit(buffer, start..end)?;
    }
    crate::explicit_answers::LowerBound::NotBelow => {}
  }

  Ok(start)
}

fn finish_script(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let script_requirements = match Requirements::from(plan.script == Some(script::THAI)) {
    Requirements::Met => Requirements::from(!matches!(
      {
        let Ok(explicit_value) = plan.ot_map.found_script(TableIndex::Substitution);
        explicit_value
      },
      Presence::Present
    )),
    Requirements::Unmet => Requirements::Unmet,
  };

  match script_requirements {
    Requirements::Met => {
      let Ok(()) = do_pua_shaping(face, buffer);
    }
    Requirements::Unmet => {}
  }

  Ok(())
}

fn reposition_nikhahit(
  buffer: &mut hb_buffer_t,
  span: core::ops::Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let Ok(()) = buffer.merge_out_clusters(span.clone());
  let Ok(output) = buffer.out_info_mut();
  move_last_to_front(output, span.start..span.end.within_limits_subtract(1))
}

#[test]
fn nikhahit_precedes_all_tone_marks_without_overwriting_them() -> Result<(), crate::BufferLimit> {
  let Ok(mut buffer) = hb_buffer_t::new();

  for id in [0x0E48, 0x0E49, 0x0E4D, 0x0E32] {
    buffer.info.push(GlyphInfo {
      glyph_id: id,
      ..Default::default()
    });
  }

  buffer.len = 4;
  let Ok(()) = buffer.clear_output();
  let Ok(()) = buffer.next_glyphs(4);
  reposition_nikhahit(&mut buffer, 0..4)?;
  let Ok(output) = buffer.out_info();
  let actual: alloc::vec::Vec<_> = output.iter().map(|glyph| glyph.glyph_id).collect();
  assert_eq!(actual, [0x0E4D, 0x0E48, 0x0E49, 0x0E32]);
  Ok(())
}

#[inline]
#[must_use]
fn is_sara_am(u: u32) -> Result<SaraAmClass, console_core_never::Never> {
  Ok(SaraAmClass::from((u & !0x0080) == 0x0E33))
}

#[inline]
#[must_use]
fn nikhahit_from_sara_am(u: u32) -> Result<u32, console_core_never::Never> {
  Ok(u32::wrapping_add(u32::wrapping_sub(u, 0x0E33), 0x0E4D))
}

#[inline]
#[must_use]
fn sara_aa_from_sara_am(u: u32) -> Result<u32, console_core_never::Never> {
  Ok(u32::wrapping_sub(u, 1))
}

#[inline]
#[must_use]
fn is_above_base_mark(u: u32) -> Result<AboveBaseMarkClass, console_core_never::Never> {
  let thai_codepoint = u & !0x0080;

  Ok(AboveBaseMarkClass::from(
    matches!(thai_codepoint, 0x0E34..=0x0E37 | 0x0E47..=0x0E4E | 0x0E31..=0x0E31 | 0x0E3B..=0x0E3B),
  ))
}

fn nikhahit_position(buffer: &hb_buffer_t, end: u64) -> Result<u64, crate::BufferLimit> {
  let mut start = end.wrapping_sub(2);

  let start_steps = 0..start;

  for _start_step in start_steps {
    let Ok(output) = buffer.out_info();
    let Ok(position) = console_core_number_conversion::index(start.wrapping_sub(1));
    let glyph = output.get(position).ok_or(crate::BufferLimit::GlyphIndex)?;
    let Ok(mark) = is_above_base_mark(glyph.glyph_id);

    match mark {
      AboveBaseMarkClass::AboveBaseMark => {}
      AboveBaseMarkClass::Other => break,
    }

    start = start.wrapping_sub(1);
  }

  Ok(start)
}
