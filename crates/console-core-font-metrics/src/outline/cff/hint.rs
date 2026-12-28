//! CFF hinting.

use crate::explicit_answers::{
  BottomClass, Flag, HintBit, HintCapture, HintEdge, HintPass, LockState, LowerBound, Minimum,
  PairClass, Requirements, Synthesis, TopClass, UpperBound, Validity,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_font_reading::types::Point;
use console_core_never::Never;

use console_core_font_reading::{
  ps::{cs::CommandSink, hinting::Blues},
  types::Fixed,
};

const ICF_TOP: Fixed = {
  let Ok(value) = Fixed::from_i32(880);
  value
};
const ICF_BOTTOM: Fixed = {
  let Ok(value) = Fixed::from_i32(-120);
  value
};

const MAX_BLUES: u8 = 7;
const MAX_OTHER_BLUES: u8 = 5;
const MAX_BLUE_ZONES: u8 = MAX_BLUES + MAX_OTHER_BLUES;

const MAX_HINTS: u8 = 96;

const HINT_MASK_SIZE: u8 = MAX_HINTS.div_ceil(8);

const MIN_COUNTER: Fixed = {
  let Ok(value) = Fixed::from_bits(0x8000);
  value
};

const EPSILON: Fixed = {
  let Ok(value) = Fixed::from_bits(1);
  value
};

#[doc = " Parameters used to generate the stem and counter zones for the hinting"]
#[doc = " algorithm."]
#[derive(Clone)]
pub(crate) struct HintParams {
  pub blues: Blues,
  pub family_blues: Blues,
  pub other_blues: Blues,
  pub family_other_blues: Blues,
  pub blue_scale: Fixed,
  pub blue_shift: Fixed,
  pub blue_fuzz: Fixed,
  pub language_group: i32,
}

impl Default for HintParams {
  fn default() -> Self {
    Self {
      blues: Blues::default(),
      other_blues: Blues::default(),
      family_blues: Blues::default(),
      family_other_blues: Blues::default(),

      blue_scale: ({
        let Ok(value) = Fixed::from_f64(0.039625);
        value
      }),
      blue_shift: ({
        let Ok(value) = Fixed::from_i32(7);
        value
      }),
      blue_fuzz: Fixed::ONE,
      language_group: 0,
    }
  }
}

#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/psblues.h#L129>"]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
struct BlueZone {
  is_bottom: bool,
  cs_bottom_edge: Fixed,
  cs_top_edge: Fixed,
  cs_flat_edge: Fixed,
  ds_flat_edge: Fixed,
}

#[doc = " Hinting state for a PostScript subfont."]
#[doc = ""]
#[doc = " Note that hinter states depend on the scale, subfont index and"]
#[doc = " variation coordinates of a glyph. They can be retained and reused"]
#[doc = " if those values remain the same."]
#[derive(Copy, Clone, PartialEq, Default)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Overshoot suppression is computed from scale and blue zones while em box hints depend on language and alignment zones"
  )
)]
pub(crate) struct HintState {
  scale: Fixed,
  blue_scale: Fixed,
  blue_shift: Fixed,
  blue_fuzz: Fixed,
  language_group: i32,
  suppress_overshoot: bool,
  do_em_box_hints: bool,
  boost: Fixed,
  darken_y: Fixed,
  zones: [BlueZone; match console_core_number_conversion::const_u8_index(MAX_BLUE_ZONES) {
    Ok(size) => size,
  }],
  zone_count: u64,
}

impl HintState {
  #[must_use]
  pub fn new(params: &HintParams, scale: Fixed) -> Result<Self, Never> {
    let mut state = Self {
      scale,
      blue_scale: params.blue_scale,
      blue_shift: params.blue_shift,
      blue_fuzz: params.blue_fuzz,
      language_group: params.language_group,
      suppress_overshoot: false,
      do_em_box_hints: false,
      boost: Fixed::ZERO,
      darken_y: Fixed::ZERO,
      zones: [BlueZone::default();
        match console_core_number_conversion::const_u8_index(MAX_BLUE_ZONES) {
          Ok(size) => size,
        }],
      zone_count: 0,
    };
    let Ok(()) = state.build_zones(params);

    Ok(state)
  }

  #[must_use]
  fn zones(&self) -> Result<&[BlueZone], Never> {
    Ok(
      match self.zones.get({
        let Ok(range) = console_core_number_conversion::indices_to(..self.zone_count);
        range
      }) {
        Some(element) => element,
        None => return Ok(&[]),
      },
    )
  }

  #[doc = " Initialize zones from the set of blues values."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/psblues.c#L66>"]
  fn build_zones(&mut self, params: &HintParams) -> Result<(), Never> {
    self.do_em_box_hints = false;

    match (self.language_group, params.blues.values()) {
      (1, [(bottom_min, bottom_max), (top_min, top_max)]) => {
        match (
          (*bottom_min).max(*bottom_max) < ICF_BOTTOM,
          (*top_min).min(*top_max) > ICF_TOP,
        ) {
          (true, true) => {
            self.do_em_box_hints = true;
            return Ok(());
          }
          _ => {}
        }
      }
      (1, []) => {
        self.do_em_box_hints = true;
        return Ok(());
      }
      _ => {}
    }

    let mut zones = [BlueZone::default();
      match console_core_number_conversion::const_u8_index(MAX_BLUE_ZONES) {
        Ok(size) => size,
      }];
    let mut max_zone_height = Fixed::ZERO;
    let mut zone_ix = 0u64;

    for blue in params.blues.values().iter().take({
      let Ok(position) = console_core_number_conversion::index(MAX_BLUES);
      position
    }) {
      let (bottom, top) = *blue;
      let zone_height = top - bottom;

      match LowerBound::from(zone_height < Fixed::ZERO) {
        LowerBound::Below => continue,
        LowerBound::NotBelow => {}
      }

      max_zone_height = max_zone_height.max(zone_height);
      let zone = match zones.font_record_mut(zone_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      zone.cs_bottom_edge = bottom;
      zone.cs_top_edge = top;

      match zone_ix {
        0 => {
          zone.is_bottom = true;
          zone.cs_flat_edge = top;
        }
        _ => {
          zone.is_bottom = false;

          let Ok(twice_2) = twice(self.darken_y);
          zone.cs_top_edge += twice_2;
          let Ok(twice_3) = twice(self.darken_y);
          zone.cs_bottom_edge += twice_3;
          zone.cs_flat_edge = zone.cs_bottom_edge;
        }
      }

      zone_ix = zone_ix.wrapping_add(1);
    }

    for blue in params.other_blues.values().iter().take({
      let Ok(position) = console_core_number_conversion::index(MAX_OTHER_BLUES);
      position
    }) {
      let (bottom, top) = *blue;
      let zone_height = top - bottom;

      match LowerBound::from(zone_height < Fixed::ZERO) {
        LowerBound::Below => continue,
        LowerBound::NotBelow => {}
      }

      max_zone_height = max_zone_height.max(zone_height);
      let zone = match zones.font_record_mut(zone_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };

      zone.is_bottom = true;
      zone.cs_bottom_edge = bottom;
      zone.cs_top_edge = top;
      zone.cs_flat_edge = top;
      zone_ix = zone_ix.wrapping_add(1);
    }

    let Ok(prefix) = console_core_number_conversion::indices_to(..zone_ix);
    let active = match zones.get_mut(prefix) {
      Some(values) => values,
      None => return Ok(()),
    };
    let Ok(()) = self.align_family_zones(params, active);

    let Ok(()) = self.build_max_zone_height(max_zone_height);

    let Ok(()) = self.build_darken_y(active);

    self.zones = zones;
    self.zone_count = zone_ix;

    Ok(())
  }

  fn build_max_zone_height(&mut self, max_zone_height: Fixed) -> Result<(), Never> {
    match max_zone_height.cmp(&Fixed::ZERO) {
      core::cmp::Ordering::Greater => {
        self.blue_scale = self.blue_scale.min(Fixed::ONE / max_zone_height)
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Less => {}
    }

    match LowerBound::from(self.scale < self.blue_scale) {
      LowerBound::Below => {
        self.suppress_overshoot = true;
        let Ok(fixed_value) = Fixed::from_f64(0.6);
        self.boost = fixed_value
          - ({
            let Ok(fixed_value_2) = Fixed::from_f64(0.6);
            let Ok(value) = fixed_value_2.mul_div(self.scale, self.blue_scale);
            value
          });

        let Ok(fixed_value_3) = Fixed::from_bits(0x7FFF);
        self.boost = self.boost.min(fixed_value_3);
      }
      LowerBound::NotBelow => {}
    }

    Ok(())
  }

  fn build_darken_y(&mut self, active: &mut [BlueZone]) -> Result<(), Never> {
    match Equality::from(self.darken_y == Fixed::ZERO) {
      Equality::Unequal => {
        self.boost = Fixed::ZERO;
      }
      Equality::Equal => {}
    }

    for zone in active {
      let adjust = match Flag::from(zone.is_bottom) {
        Flag::Set => -self.boost,
        Flag::Clear => self.boost,
      };
      let Ok(rounded) = (zone.cs_flat_edge * self.scale + adjust).round();
      zone.ds_flat_edge = rounded;
    }

    Ok(())
  }

  #[doc = " Check whether a hint is captured by one of the blue zones."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/psblues.c#L465>"]
  fn capture(
    &self,
    bottom_edge: &mut Hint,
    top_edge: &mut Hint,
  ) -> Result<crate::explicit_answers::HintCapture, Never> {
    let fuzz = self.blue_fuzz;
    let mut captured = false;
    let mut adjustment = Fixed::ZERO;

    let Ok(zones) = self.zones();
    let Ok(bottom) = bottom_edge.is_bottom();
    let Ok(top) = top_edge.is_top();

    for zone in zones {
      let edge = match (zone.is_bottom, bottom, top) {
        (true, BottomClass::Bottom, _) => &*bottom_edge,
        (false, _, TopClass::Top) => &*top_edge,
        _ => continue,
      };
      let Ok(low) = zone.cs_bottom_edge.wrapping_sub(fuzz);
      let Ok(high) = zone.cs_top_edge.wrapping_add(fuzz);

      match Flag::from((low..=high).contains(&edge.cs_coord)) {
        Flag::Set => {
          let Ok(offset) = self.capture_adjustment(zone, edge);
          adjustment = offset;
          captured = true;
          break;
        }
        Flag::Clear => {}
      }
    }

    match Flag::from(captured) {
      Flag::Set => {
        let Ok(is_valid) = bottom_edge.is_valid();

        let Ok(()) = Self::capture_is_valid(bottom_edge, top_edge, adjustment, is_valid);
      }
      Flag::Clear => {}
    }

    Ok(crate::explicit_answers::HintCapture::from(captured))
  }

  fn capture_is_valid(
    bottom_edge: &mut Hint,
    top_edge: &mut Hint,
    adjustment: Fixed,
    is_valid: Validity,
  ) -> Result<(), Never> {
    match is_valid {
      Validity::Valid => {
        bottom_edge.ds_coord += adjustment;
        let Ok(()) = bottom_edge.lock();
      }
      Validity::Invalid => {}
    }

    let Ok(top_edge_is_valid) = top_edge.is_valid();

    match top_edge_is_valid {
      Validity::Valid => {
        top_edge.ds_coord += adjustment;
        let Ok(()) = top_edge.lock();
      }
      Validity::Invalid => {}
    }

    Ok(())
  }
}

#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.h#L85>"]
#[derive(Copy, Clone, Default)]
struct StemHint {
  #[doc = " If true, device space position is valid"]
  is_used: bool,

  min: Fixed,
  max: Fixed,

  ds_min: Fixed,
  ds_max: Fixed,
}

const GHOST_BOTTOM: u8 = 0x1;
const GHOST_TOP: u8 = 0x2;
const PAIR_BOTTOM: u8 = 0x4;
const PAIR_TOP: u8 = 0x8;
const LOCKED: u8 = 0x10;
const SYNTHETIC: u8 = 0x20;

#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/psblues.h#L118>"]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
struct Hint {
  flags: u8,
  #[doc = " Index in original stem hint array (if not synthetic)"]
  index: u8,
  cs_coord: Fixed,
  ds_coord: Fixed,
  scale: Fixed,
}

impl Hint {
  #[must_use]
  fn is_valid(&self) -> Result<Validity, Never> {
    Ok(Validity::from(self.flags != 0))
  }

  #[must_use]
  fn is_bottom(&self) -> Result<crate::explicit_answers::BottomClass, Never> {
    Ok(crate::explicit_answers::BottomClass::from(
      self.flags & (GHOST_BOTTOM | PAIR_BOTTOM) != 0,
    ))
  }

  #[must_use]
  fn is_top(&self) -> Result<TopClass, Never> {
    Ok(TopClass::from(self.flags & (GHOST_TOP | PAIR_TOP) != 0))
  }

  #[must_use]
  fn is_pair(&self) -> Result<PairClass, Never> {
    Ok(PairClass::from(self.flags & (PAIR_BOTTOM | PAIR_TOP) != 0))
  }

  #[must_use]
  fn is_pair_top(&self) -> Result<crate::explicit_answers::PairTopClass, Never> {
    Ok(crate::explicit_answers::PairTopClass::from(
      self.flags & PAIR_TOP != 0,
    ))
  }

  #[must_use]
  fn is_locked(&self) -> Result<crate::explicit_answers::LockState, Never> {
    Ok(crate::explicit_answers::LockState::from(
      self.flags & LOCKED != 0,
    ))
  }

  #[must_use]
  fn is_synthetic(&self) -> Result<Synthesis, Never> {
    Ok(Synthesis::from(self.flags & SYNTHETIC != 0))
  }

  fn lock(&mut self) -> Result<(), Never> {
    self.flags |= LOCKED;
    Ok(())
  }

  #[doc = " Hint initialization from an incoming stem hint."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.c#L89>"]
  fn setup(
    &mut self,
    stem: &StemHint,
    index: u8,
    origin: Fixed,
    scale: Fixed,
    darken_y: Fixed,
    hint_edge: HintEdge,
  ) -> Result<(), Never> {
    let is_bottom = matches!(hint_edge, HintEdge::Bottom);

    const GHOST_BOTTOM_WIDTH: Fixed = {
      let Ok(value) = Fixed::from_i32(-21);
      value
    };
    const GHOST_TOP_WIDTH: Fixed = {
      let Ok(value) = Fixed::from_i32(-20);
      value
    };
    let width = stem.max - stem.min;

    match Equality::from(width == GHOST_BOTTOM_WIDTH) {
      Equality::Equal => match Flag::from(is_bottom) {
        Flag::Set => {
          self.cs_coord = stem.max;
          self.flags = GHOST_BOTTOM;
        }
        Flag::Clear => {
          self.flags = 0;
        }
      },
      Equality::Unequal => match Equality::from(width == GHOST_TOP_WIDTH) {
        Equality::Equal => match Flag::from(is_bottom) {
          Flag::Clear => {
            self.cs_coord = stem.min;
            self.flags = GHOST_TOP;
          }
          Flag::Set => {
            self.flags = 0;
          }
        },
        Equality::Unequal => match LowerBound::from(width < Fixed::ZERO) {
          LowerBound::Below => match Flag::from(is_bottom) {
            Flag::Set => {
              self.cs_coord = stem.max;
              self.flags = PAIR_BOTTOM;
            }
            Flag::Clear => {
              self.cs_coord = stem.min;
              self.flags = PAIR_TOP;
            }
          },
          LowerBound::NotBelow => match Flag::from(is_bottom) {
            Flag::Set => {
              self.cs_coord = stem.min;
              self.flags = PAIR_BOTTOM;
            }
            Flag::Clear => {
              self.cs_coord = stem.max;
              self.flags = PAIR_TOP;
            }
          },
        },
      },
    }

    let Ok(()) = self.setup_is_top(darken_y);

    self.cs_coord += origin;
    self.scale = scale;
    self.index = index;

    self.setup_stem(stem, scale)
  }

  fn setup_is_top(&mut self, darken_y: Fixed) -> Result<(), Never> {
    let Ok(is_top) = self.is_top();

    match is_top {
      TopClass::Top => {
        self.cs_coord += {
          let Ok(explicit_value) = twice(darken_y);
          explicit_value
        };
      }
      TopClass::Other => {}
    }

    Ok(())
  }

  fn setup_stem(&mut self, stem: &StemHint, scale: Fixed) -> Result<(), Never> {
    match (self.flags, stem.is_used) {
      (1.., true) => {
        let Ok(own_is_top) = self.is_top();

        match own_is_top {
          TopClass::Top => {
            self.ds_coord = stem.ds_max;
          }
          TopClass::Other => {
            self.ds_coord = stem.ds_min;
          }
        }

        let Ok(()) = self.lock();
      }
      _ => {
        self.ds_coord = self.cs_coord * scale;
      }
    }

    Ok(())
  }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum HintMapState {
  NeedsBuild,
  Built,
}

#[doc = " Collection of adjusted hint edges."]
#[doc = ""]
#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.h#L126>"]
#[derive(Copy, Clone)]
struct HintMap {
  edges: [Hint; match console_core_number_conversion::const_u8_index(MAX_HINTS) {
    Ok(size) => size,
  }],
  len: u64,
  state: HintMapState,
  scale: Fixed,
}

impl HintMap {
  #[must_use]
  fn new(scale: Fixed) -> Result<Self, Never> {
    Ok(Self {
      edges: [Hint::default(); match console_core_number_conversion::const_u8_index(MAX_HINTS) {
        Ok(size) => size,
      }],
      len: 0,
      state: HintMapState::NeedsBuild,
      scale,
    })
  }

  fn clear(&mut self) -> Result<(), Never> {
    self.len = 0;
    self.invalidate()
  }

  fn invalidate(&mut self) -> Result<(), Never> {
    self.state = HintMapState::NeedsBuild;

    Ok(())
  }

  #[doc = " Transform character space coordinate to device space."]
  #[doc = ""]
  #[doc = " Based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.c#L331>"]
  #[must_use]
  fn transform(&self, coord: Fixed) -> Result<Fixed, Never> {
    match self.len {
      0 => {
        return Ok(coord * self.scale);
      }
      _ => {}
    }

    let limit = self.len.wrapping_sub(1);
    let mut i = 0;

    let i_steps = i..limit;

    for _i_step in i_steps {
      match Requirements::from(
        coord
          >= match self.edges.font_record(u64::wrapping_add(i, 1)) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(coord * self.scale),
          }
          .cs_coord,
      ) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      i = u64::wrapping_add(i, 1);
    }

    let i_steps_2 = 0..i;

    for _i_step in i_steps_2 {
      match Requirements::from(
        coord
          < match self.edges.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(coord * self.scale),
          }
          .cs_coord,
      ) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      i = u64::wrapping_sub(i, 1);
    }

    self.transform_first_edge(coord, i)
  }

  fn transform_first_edge(&self, coord: Fixed, i: u64) -> Result<Fixed, Never> {
    let first_edge = {
      let [_explicit_part, ..] = &self.edges;
      _explicit_part
    };

    Ok(match (i, coord < first_edge.cs_coord) {
      (0, true) => ((coord - first_edge.cs_coord) * self.scale) + first_edge.ds_coord,
      _ => {
        let edge = match self.edges.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(coord * self.scale),
        };
        ((coord - edge.cs_coord) * edge.scale) + edge.ds_coord
      }
    })
  }

  #[doc = " Insert hint edges into map, sorted by character space coordinate."]
  #[doc = ""]
  #[doc = " Based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.c#L606>"]
  fn insert(
    &mut self,
    bottom: &Hint,
    top: &Hint,
    initial: Option<&HintMap>,
  ) -> Result<(), Never> {
    let Ok(is_valid) = bottom.is_valid();
    let (is_pair, mut first_edge) = {
      let Ok(selected_is_valid) = Self::insert_is_valid(bottom, top, is_valid);
      selected_is_valid
    };
    let mut second_edge = *top;

    match (is_pair, top.cs_coord < bottom.cs_coord) {
      (true, true) => return Ok(()),
      _ => {}
    }

    let edge_count = match Flag::from(is_pair) {
      Flag::Set => 2,
      Flag::Clear => 1,
    };

    match UpperBound::from(
      self.len.wrapping_add({
        let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>(edge_count);
        native_position
      }) > u64::from(MAX_HINTS),
    ) {
      UpperBound::Above => return Ok(()),
      UpperBound::NotAbove => {}
    }

    let mut insert_ix = 0;

    for _ in (::core::ops::Range {
      start: insert_ix,
      end: self.len,
    }) {
      match Minimum::from(
        match self.edges.font_record(insert_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        }
        .cs_coord
          >= first_edge.cs_coord,
      ) {
        Minimum::Reached => break,
        Minimum::NotReached => {}
      }

      insert_ix = (::core::num::Wrapping(insert_ix) + ::core::num::Wrapping(1)).0;
    }

    match LowerBound::from(insert_ix < self.len) {
      LowerBound::Below => {
        let current = match self.edges.font_record(insert_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };

        let Ok(pair_top) = current.is_pair_top();

        match (
          current.cs_coord == first_edge.cs_coord,
          is_pair,
          current.cs_coord <= second_edge.cs_coord,
          pair_top,
        ) {
          (true, ..)
          | (_, true, true, _)
          | (_, _, _, crate::explicit_answers::PairTopClass::PairTop) => return Ok(()),
          _ => {}
        }
      }
      LowerBound::NotBelow => {}
    }

    let Ok(is_locked) = first_edge.is_locked();

    match is_locked {
      crate::explicit_answers::LockState::Unlocked => match initial {
        Some(initial_2) => match Flag::from(is_pair) {
          Flag::Set => {
            let Ok(mid) = initial_2.transform({
              let Ok(explicit_value) = midpoint(first_edge.cs_coord, second_edge.cs_coord);
              explicit_value
            });
            let half_width = ({
              let Ok(explicit_value) = half(second_edge.cs_coord - first_edge.cs_coord);
              explicit_value
            }) * self.scale;
            first_edge.ds_coord = mid - half_width;
            second_edge.ds_coord = mid + half_width;
          }
          Flag::Clear => {
            first_edge.ds_coord = {
              let Ok(explicit_value) = initial_2.transform(first_edge.cs_coord);
              explicit_value
            };
          }
        },
        None => {}
      },
      crate::explicit_answers::LockState::Locked => {}
    }

    match insert_ix.checked_sub(1) {
      Some(previous) => {
        let left = match self.edges.font_record(previous) {
          Ok(edge) => edge,
          Err(_out_of_bounds) => return Ok(()),
        };

        match LowerBound::from(first_edge.ds_coord < left.ds_coord) {
          LowerBound::Below => return Ok(()),
          LowerBound::NotBelow => {}
        }
      }
      None => {}
    }

    match LowerBound::from(insert_ix < self.len) {
      LowerBound::Below => {
        let right = match self.edges.font_record(insert_ix) {
          Ok(edge) => edge,
          Err(_out_of_bounds) => return Ok(()),
        };
        let end = match Flag::from(is_pair) {
          Flag::Set => first_edge.ds_coord.max(second_edge.ds_coord),
          Flag::Clear => first_edge.ds_coord,
        };

        match LowerBound::from(right.ds_coord < end) {
          LowerBound::Below => return Ok(()),
          LowerBound::NotBelow => {}
        }
      }
      LowerBound::NotBelow => {}
    }

    match Equality::from(insert_ix == self.len) {
      Equality::Unequal => {
        let Ok(shift) = console_core_number_conversion::fitted::<_, u64>(edge_count);

        for src_index in (insert_ix..self.len).rev() {
          let dst_index = src_index.wrapping_add(shift);
          let source = match self.edges.font_record(src_index) {
            Ok(edge) => *edge,
            Err(_missing_source) => return Ok(()),
          };

          match self.edges.font_record_mut(dst_index) {
            Ok(destination) => *destination = source,
            Err(_missing_destination) => return Ok(()),
          }
        }
      }
      Equality::Equal => {}
    }

    *match self.edges.font_record_mut(insert_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    } = first_edge;

    match Flag::from(is_pair) {
      Flag::Set => {
        *match self.edges.font_record_mut(u64::wrapping_add(insert_ix, 1)) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        } = second_edge;
      }
      Flag::Clear => {}
    }

    self.len = self.len.wrapping_add({
      let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>(edge_count);
      native_position
    });

    Ok(())
  }

  fn insert_is_valid(
    bottom: &Hint,
    top: &Hint,
    is_valid: Validity,
  ) -> Result<(bool, Hint), Never> {
    Ok(match is_valid {
      Validity::Invalid => (false, *top),
      Validity::Valid => {
        let Ok(top_is_valid) = top.is_valid();

        match top_is_valid {
          Validity::Invalid => (false, *bottom),
          Validity::Valid => (true, *bottom),
        }
      }
    })
  }

  #[doc = " Adjust hint pairs so that one of the two edges is on a pixel boundary."]
  #[doc = ""]
  #[doc = " Based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.c#L396>"]
  fn adjust(&mut self) -> Result<(), Never> {
    match self.adjust_checked() {
      Ok(()) => Ok(()),
      Err(_invalid_hint_index) => Ok(()),
    }
  }

  #[doc = " Builds a hintmap from hints and mask."]
  #[doc = ""]
  #[doc = " If `initial_map` is invalid, first run a separate pass to initialize"]
  #[doc = " it. If `is_initial` is true, simply build the initial map."]
  #[doc = ""]
  #[doc = " Based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.c#L814>"]
  fn build(
    &mut self,
    state: &HintState,
    mask: Option<HintMask>,
    mut initial_map: Option<&mut HintMap>,
    stems: &mut [StemHint],
    origin: Fixed,
    hint_pass: HintPass,
  ) -> Result<(), Never> {
    let is_initial = matches!(hint_pass, HintPass::Initial);

    match Flag::from(is_initial) {
      Flag::Clear => match &mut initial_map {
        Some(initial_map_2) => match initial_map_2.state {
          HintMapState::NeedsBuild => {
            let Ok(()) = initial_map_2.build_pass(
              state,
              Some({
                let Ok(explicit_value) = HintMask::all();
                explicit_value
              }),
              None,
              stems,
              origin,
              HintPass::Initial,
            );
          }
          HintMapState::Built => {}
        },
        None => {}
      },
      Flag::Set => {}
    }

    self.build_pass(state, mask, initial_map, stems, origin, hint_pass)
  }

  fn build_pass(
    &mut self,
    state: &HintState,
    mask: Option<HintMask>,
    initial_map: Option<&mut HintMap>,
    stems: &mut [StemHint],
    origin: Fixed,
    hint_pass: HintPass,
  ) -> Result<(), Never> {
    let is_initial = matches!(hint_pass, HintPass::Initial);

    let scale = state.scale;
    let darken_y = Fixed::ZERO;

    let initial_map_3 = initial_map.as_deref();
    let Ok(()) = self.clear();

    let mask_2 = match mask {
      Some(option_value) => option_value,
      None => {
        let Ok(explicit_value) = HintMask::all();
        explicit_value
      }
    };

    match Flag::from(state.do_em_box_hints) {
      Flag::Set => {
        let mut bottom = Hint::default();
        bottom.cs_coord = ICF_BOTTOM - EPSILON;
        bottom.ds_coord = ({
          let Ok(value) = (bottom.cs_coord * scale).round();
          value
        }) - MIN_COUNTER;
        bottom.scale = scale;
        bottom.flags = GHOST_BOTTOM | LOCKED | SYNTHETIC;
        let mut top = Hint::default();
        top.cs_coord = ICF_TOP
          + EPSILON
          + ({
            let Ok(explicit_value) = twice(state.darken_y);
            explicit_value
          });
        top.ds_coord = ({
          let Ok(value) = (top.cs_coord * scale).round();
          value
        }) + MIN_COUNTER;
        top.scale = scale;
        top.flags = GHOST_TOP | LOCKED | SYNTHETIC;
        let invalid = Hint::default();
        let Ok(()) = self.insert(&bottom, &invalid, initial_map_3);
        let Ok(()) = self.insert(&invalid, &top, initial_map_3);
      }
      Flag::Clear => {}
    }

    let mut tmp_mask = mask_2;

    for (i, stem) in stems.iter().enumerate() {
      {
        let Ok(fixed_index) = console_core_number_conversion::fixed_index(i);
        let Ok(explicit_value) = tmp_mask.get(fixed_index);

        match explicit_value {
          HintBit::Clear => continue,
          HintBit::Set => {}
        }
      }

      let Ok(hint_ix) = console_core_number_conversion::wrapped::<_, u8>(i);
      let mut bottom = Hint::default();
      let mut top = Hint::default();
      let Ok(()) = bottom.setup(stem, hint_ix, origin, scale, darken_y, HintEdge::Bottom);
      let Ok(()) = top.setup(stem, hint_ix, origin, scale, darken_y, HintEdge::Top);

      let Ok(bottom_lock) = bottom.is_locked();
      let Ok(top_lock) = top.is_locked();

      match (bottom_lock, top_lock) {
        (LockState::Unlocked, LockState::Unlocked) => {
          let Ok(capture) = state.capture(&mut bottom, &mut top);

          match capture {
            HintCapture::Missed => continue,
            HintCapture::Captured => {}
          }
        }
        _ => {}
      }

      let initial = match Flag::from(is_initial) {
        Flag::Set => None,
        Flag::Clear => initial_map_3,
      };
      let Ok(()) = self.insert(&bottom, &top, initial);
      let Ok(mask_index) = console_core_number_conversion::fixed_index(i);
      let Ok(()) = tmp_mask.clear(mask_index);
    }

    match Flag::from(is_initial) {
      Flag::Set => {
        let Ok(count) = console_core_number_conversion::index(self.len);
        let active = match self.edges.get(..count) {
          Some(active_edges) => active_edges,
          None => return Ok(()),
        };
        let covers_zero = match (active.first(), active.last()) {
          (Some(first), Some(last)) => (first.cs_coord..=last.cs_coord).contains(&Fixed::ZERO),
          _ => false,
        };

        match Flag::from(covers_zero) {
          Flag::Clear => {
            let edge = Hint {
              flags: GHOST_BOTTOM | LOCKED | SYNTHETIC,
              scale,
              ..Default::default()
            };
            let invalid = Hint::default();
            let Ok(()) = self.insert(&edge, &invalid, None);
          }
          Flag::Set => {}
        }
      }
      Flag::Clear => {
        for (i, stem) in stems.iter().enumerate() {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(i);
          let Ok(explicit_value) = tmp_mask.get(fixed_index);

          match explicit_value {
            HintBit::Clear => continue,
            HintBit::Set => {}
          }

          let Ok(hint_ix) = console_core_number_conversion::wrapped::<_, u8>(i);
          let mut bottom = Hint::default();
          let mut top = Hint::default();
          let Ok(()) = bottom.setup(stem, hint_ix, origin, scale, darken_y, HintEdge::Bottom);
          let Ok(()) = top.setup(stem, hint_ix, origin, scale, darken_y, HintEdge::Top);
          let Ok(()) = self.insert(&bottom, &top, initial_map_3);
        }
      }
    }

    let Ok(()) = self.adjust();

    match Flag::from(is_initial) {
      Flag::Clear => {
        let Ok(len_prefix) = console_core_number_conversion::indices_to(..self.len);

        for edge in match self.edges.get(len_prefix) {
          Some(element) => element,
          None => return Ok(()),
        } {
          let Ok(is_synthetic) = edge.is_synthetic();

          match is_synthetic {
            Synthesis::Synthesized => continue,
            Synthesis::Original => {}
          }

          let Ok(index_u64) = console_core_number_conversion::wrapped::<_, u64>(edge.index);
          let Ok(index) = console_core_number_conversion::index(index_u64);
          let stem = match stems.get_mut(index) {
            Some(element) => element,
            None => return Ok(()),
          };
          let Ok(is_top) = edge.is_top();

          match is_top {
            TopClass::Top => {
              stem.ds_max = edge.ds_coord;
            }
            TopClass::Other => {
              stem.ds_min = edge.ds_coord;
            }
          }

          stem.is_used = true;
        }
      }
      Flag::Set => {}
    }

    self.state = HintMapState::Built;

    Ok(())
  }
}

#[doc = " Bitmask that specifies which hints are currently active."]
#[doc = ""]
#[doc = " \"Each bit of the mask, starting with the most-significant bit of"]
#[doc = " the first byte, represents the corresponding hint zone in the"]
#[doc = " order in which the hints were declared at the beginning of"]
#[doc = " the charstring.\""]
#[doc = ""]
#[doc = " See <https://adobe-type-tools.github.io/font-tech-notes/pdfs/5177.Type2.pdf#page=24>"]
#[doc = " Also <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/pshints.h#L70>"]
#[derive(Copy, Clone, PartialEq, Default)]
struct HintMask {
  mask: [u8; match console_core_number_conversion::const_u8_index(HINT_MASK_SIZE) {
    Ok(size) => size,
  }],
}

impl HintMask {
  #[must_use]
  fn new(bytes: &[u8]) -> Result<Option<Self>, Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(bytes.len());
    let len = fixed_index;

    match UpperBound::from((len) > u64::from(HINT_MASK_SIZE)) {
      UpperBound::Above => return Ok(None),
      UpperBound::NotAbove => {}
    }

    let mut mask = Self::default();

    for (slot, &byte) in mask.mask.iter_mut().zip(bytes) {
      *slot = byte;
    }

    Ok(Some(mask))
  }

  #[must_use]
  fn all() -> Result<Self, Never> {
    Ok(Self {
      mask: [0xFF; match console_core_number_conversion::const_u8_index(HINT_MASK_SIZE) {
        Ok(size) => size,
      }],
    })
  }

  fn clear(&mut self, bit: u64) -> Result<(), Never> {
    *match self.mask.font_record_mut(bit.wrapping_shr(3_u32)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    } &= !({
      let Ok(explicit_value) = msb_mask(bit);
      explicit_value
    });

    Ok(())
  }

  #[must_use]
  fn get(&self, bit: u64) -> Result<HintBit, Never> {
    Ok(HintBit::from(
      *match self.mask.font_record(bit.wrapping_shr(3_u32)) {
        Ok(item) => item,
        Err(_out_of_bounds) => return Ok(HintBit::Clear),
      } & ({
        let Ok(explicit_value) = msb_mask(bit);
        explicit_value
      }) != 0,
    ))
  }
}

#[doc = " Returns a bit mask for the selected bit with the"]
#[doc = " most significant bit at index 0."]
#[must_use]
fn msb_mask(bit: u64) -> Result<u8, Never> {
  Ok(u8::wrapping_shl(1, {
    let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(
      (::core::num::Wrapping(7) - ::core::num::Wrapping(bit & 0x7)).0,
    );
    numeric_value
  }))
}

pub(super) struct HintingSink<'a, S> {
  state: &'a HintState,
  sink: &'a mut S,
  stem_hints: [StemHint; match console_core_number_conversion::const_u8_index(MAX_HINTS) {
    Ok(size) => size,
  }],
  stem_count: u8,
  mask: HintMask,
  initial_map: HintMap,
  map: HintMap,
  #[doc = " Most recent move_to in character space."]
  start_point: Option<[Fixed; 2]>,
  #[doc = " Most recent line_to. First two elements are coords in character"]
  #[doc = " space and the last two are in device space."]
  pending_line: Option<[Fixed; 4]>,
}

impl<'a, S: CommandSink> HintingSink<'a, S> {
  pub fn new(state: &'a HintState, sink: &'a mut S) -> Result<Self, Never> {
    let scale = state.scale;

    Ok(Self {
      state,
      sink,
      stem_hints: [StemHint::default();
        match console_core_number_conversion::const_u8_index(MAX_HINTS) {
          Ok(size) => size,
        }],
      stem_count: 0,
      mask: ({
        let Ok(explicit_value) = HintMask::all();
        explicit_value
      }),
      initial_map: ({
        let Ok(explicit_value) = HintMap::new(scale);
        explicit_value
      }),
      map: ({
        let Ok(explicit_value) = HintMap::new(scale);
        explicit_value
      }),
      start_point: None,
      pending_line: None,
    })
  }

  fn maybe_close_subpath(&mut self) -> Result<(), Never> {
    match (self.start_point.take(), self.pending_line.take()) {
      (Some(start), Some([cs_x, cs_y, ds_x, ds_y])) => {
        match Equality::from(start == [cs_x, cs_y]) {
          Equality::Unequal => {
            self.sink.line_to(ds_x, ds_y);
          }
          Equality::Equal => {}
        }

        self.sink.close();
      }
      (Some(_), _) => self.sink.close(),
      _ => {}
    };

    Ok(())
  }

  fn flush_pending_line(&mut self) -> Result<(), Never> {
    match self.pending_line.take() {
      Some([_, _, x, y]) => {
        self.sink.line_to(x, y);
      }
      None => {}
    };

    Ok(())
  }

  fn hint(&mut self, coord: Fixed) -> Result<Fixed, Never> {
    match self.map.state {
      HintMapState::NeedsBuild => {
        let Ok(()) = self.build_hint_map(Some(self.mask), Fixed::ZERO);
      }
      HintMapState::Built => {}
    }

    trunc({
      let Ok(explicit_value) = self.map.transform(coord);
      explicit_value
    })
  }

  #[must_use]
  fn scale(&self, coord: Fixed) -> Result<Fixed, Never> {
    let Ok(explicit_value) = trunc(coord * self.state.scale);

    Ok(explicit_value)
  }

  fn add_stem(&mut self, min: Fixed, max: Fixed) -> Result<(), Never> {
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.stem_count);
      migrated_value
    };

    match (index < u64::from(MAX_HINTS), self.map.state) {
      (true, HintMapState::NeedsBuild) => {}
      _ => return Ok(()),
    }

    let stem = match self.stem_hints.font_record_mut(index) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    stem.min = min;
    stem.max = max;
    stem.is_used = false;
    stem.ds_min = Fixed::ZERO;
    stem.ds_max = Fixed::ZERO;
    self.stem_count = u8::wrapping_add(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(index);
        migrated_value
      },
      1,
    );

    Ok(())
  }

  fn build_hint_map(&mut self, mask: Option<HintMask>, origin: Fixed) -> Result<(), Never> {
    let Ok(()) = self.map.build(
      self.state,
      mask,
      Some(&mut self.initial_map),
      match self.stem_hints.get_mut({
        let Ok(position) = console_core_number_conversion::indices_to(
          ..({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u64>(self.stem_count);
            migrated_value
          }),
        );
        position
      }) {
        Some(element) => element,
        None => return Ok(()),
      },
      origin,
      HintPass::Subsequent,
    );

    Ok(())
  }
}

impl<S: CommandSink> CommandSink for HintingSink<'_, S> {
  fn hstem(&mut self, min: Fixed, max: Fixed) {
    let Ok(()) = self.add_stem(min, max);
  }

  fn hint_mask(&mut self, mask: &[u8]) {
    let mask_2 = {
      let Ok(explicit_value) = HintMask::new(mask);

      match explicit_value {
        Some(option_value) => option_value,
        None => {
          let Ok(explicit_value_2) = HintMask::all();
          explicit_value_2
        }
      }
    };

    match Equality::from(mask_2 == self.mask) {
      Equality::Unequal => {
        self.mask = mask_2;
        let Ok(()) = self.map.invalidate();
      }
      Equality::Equal => {}
    }
  }

  fn counter_mask(&mut self, mask: &[u8]) {
    let mask_2 = {
      let Ok(explicit_value) = HintMask::new(mask);

      match explicit_value {
        Some(option_value) => option_value,
        None => {
          let Ok(explicit_value_2) = HintMask::all();
          explicit_value_2
        }
      }
    };
    let Ok(count) = console_core_number_conversion::index(self.stem_count);
    let stems = match self.stem_hints.get_mut(..count) {
      Some(stems) => stems,
      None => return,
    };
    let Ok(mut map) = HintMap::new(self.state.scale);
    let Ok(()) = map.build(
      self.state,
      Some(mask_2),
      Some(&mut self.initial_map),
      stems,
      Fixed::ZERO,
      HintPass::Subsequent,
    );
  }

  fn clear_hints(&mut self) {
    self.stem_count = 0;
    self.map = {
      let Ok(explicit_value) = HintMap::new(self.state.scale);
      explicit_value
    };
    self.initial_map = {
      let Ok(explicit_value) = HintMap::new(self.state.scale);
      explicit_value
    };
    self.mask = {
      let Ok(explicit_value) = HintMask::all();
      explicit_value
    };
  }

  fn move_to(&mut self, x: Fixed, y: Fixed) {
    let Ok(()) = self.maybe_close_subpath();
    self.start_point = Some([x, y]);
    let Ok(x_2) = self.scale(x);
    let Ok(y_2) = self.hint(y);
    self.sink.move_to(x_2, y_2);
  }

  fn line_to(&mut self, x: Fixed, y: Fixed) {
    let Ok(()) = self.flush_pending_line();
    let Ok(ds_x) = self.scale(x);
    let Ok(ds_y) = self.hint(y);
    self.pending_line = Some([x, y, ds_x, ds_y]);
  }

  console_core_font_reading::font_curve_coordinates!(curve_to_fixed, Fixed, Point);

  fn curve_to_fixed(
    &mut self,
    Point { x: cx1, y: cy1 }: Point<Fixed>,
    Point { x: cx2, y: cy2 }: Point<Fixed>,
    Point { x, y }: Point<Fixed>,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(()) = self.flush_pending_line();
    let Ok(cx1_2) = self.scale(cx1);
    let Ok(cy1_2) = self.hint(cy1);
    let Ok(cx2_2) = self.scale(cx2);
    let Ok(cy2_2) = self.hint(cy2);
    let Ok(x_2) = self.scale(x);
    let Ok(y_2) = self.hint(y);
    self.sink.curve_to_fixed(
      Point { x: cx1_2, y: cy1_2 },
      Point { x: cx2_2, y: cy2_2 },
      Point { x: x_2, y: y_2 },
    )
  }

  fn close(&mut self) {}

  fn finish(&mut self) {
    let Ok(()) = self.maybe_close_subpath();
    self.sink.finish();
  }
}

#[doc = " FreeType converts from 16.16 to 26.6 by truncation. We keep our"]
#[doc = " values in 16.16 so simply zero the low 10 bits to match the"]
#[doc = " precision when converting to f32."]
#[must_use]
fn trunc(value: Fixed) -> Result<Fixed, Never> {
  let Ok(value_3) = Fixed::from_bits(
    {
      let Ok(value_2) = value.to_bits();
      value_2
    } & !0x3FF,
  );

  Ok(value_3)
}

#[must_use]
fn half(value: Fixed) -> Result<Fixed, Never> {
  let Ok(value_3) = Fixed::from_bits(i32::wrapping_div(
    {
      let Ok(value_2) = value.to_bits();
      value_2
    },
    2,
  ));

  Ok(value_3)
}

#[must_use]
fn twice(value: Fixed) -> Result<Fixed, Never> {
  let Ok(value_3) = Fixed::from_bits(
    {
      let Ok(value_2) = value.to_bits();
      value_2
    }
    .wrapping_mul(2),
  );

  Ok(value_3)
}

#[doc = " Computes midpoint between `a` and `b`, avoiding overflow if the sum"]
#[doc = " of the high 16 bits exceeds `i16::MAX`."]
#[must_use]
fn midpoint(a: Fixed, b: Fixed) -> Result<Fixed, Never> {
  Ok(
    a + ({
      let Ok(explicit_value) = half(b - a);
      explicit_value
    }),
  )
}

impl HintState {
  fn align_family_zones(&self, params: &HintParams, zones: &mut [BlueZone]) -> Result<(), Never> {
    let units_per_pixel = Fixed::ONE / self.scale;
    let Ok(darkening) = twice(self.darken_y);
    let family = params.family_blues.values();
    let other = params.family_other_blues.values();

    for zone in zones {
      let limits = (zone.cs_flat_edge, units_per_pixel);
      let Ok(nearest) = match Flag::from(zone.is_bottom) {
        Flag::Set => nearest_family_edge(
          limits,
          other.iter().chain(family.first()).map(|blue| blue.1),
        ),
        Flag::Clear => {
          nearest_family_edge(limits, family.iter().skip(1).map(|blue| blue.0 + darkening))
        }
      };
      zone.cs_flat_edge = nearest;
    }

    Ok(())
  }

  fn capture_adjustment(&self, zone: &BlueZone, edge: &Hint) -> Result<Fixed, Never> {
    match Flag::from(self.suppress_overshoot) {
      Flag::Set => return Ok(zone.ds_flat_edge - edge.ds_coord),
      Flag::Clear => {}
    }

    let Ok(rounded) = edge.ds_coord.round();
    let desired = match Flag::from(zone.is_bottom) {
      Flag::Set => {
        let Ok(shift) = zone.cs_top_edge.wrapping_sub(edge.cs_coord);

        match Minimum::from(shift >= self.blue_shift) {
          Minimum::Reached => rounded.min(zone.ds_flat_edge - Fixed::ONE),
          Minimum::NotReached => rounded,
        }
      }
      Flag::Clear => {
        let Ok(shift) = edge.cs_coord.wrapping_sub(zone.cs_bottom_edge);

        match Minimum::from(shift >= self.blue_shift) {
          Minimum::Reached => rounded.max(zone.ds_flat_edge + Fixed::ONE),
          Minimum::NotReached => rounded,
        }
      }
    };
    Ok(desired - edge.ds_coord)
  }
}

use console_core_font_reading::ReadError;

impl HintMap {
  fn adjust_checked(&mut self) -> Result<(), ReadError> {
    let mut saved = [(0u64, Fixed::ZERO);
      match console_core_number_conversion::const_u8_index(MAX_HINTS) {
        Ok(size) => size,
      }];
    let mut saved_count = 0u64;
    let mut i = 0;

    let limit = self.len;

    let i_steps = i..limit;

    for _step in i_steps {
      match Requirements::from(i < limit) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      let first = self.edges.font_record(i)?;
      let Ok(pair) = first.is_pair();
      let Ok(j) = Self::adjust_checked_for_i_steps(i, pair);
      let Ok(lock) = first.is_locked();

      match lock {
        crate::explicit_answers::LockState::Unlocked => {
          let retry = self.adjust_pair(i..=j)?;

          match retry {
            Some(delta) => {
              let slot = saved.font_record_mut(saved_count)?;
              *slot = (j, delta);
              saved_count = saved_count.wrapping_add(1);
            }
            None => {}
          }
        }
        crate::explicit_answers::LockState::Locked => {}
      }

      self.update_hint_scale(i)?;

      self.adjust_checked_on_i_steps(pair, j)?;

      i = j.wrapping_add(1);
    }

    let Ok(prefix) = console_core_number_conversion::indices_to(..saved_count);
    let deferred = saved.get(prefix).ok_or(ReadError::OutOfBounds)?;

    for &(index, delta) in deferred.iter().rev() {
      let next = self.edges.font_record(index.wrapping_add(1))?;
      let limit_2 = next.ds_coord;
      let hint = self.edges.font_record_mut(index)?;

      match Minimum::from(limit_2 >= hint.ds_coord + delta + MIN_COUNTER) {
        Minimum::Reached => {}
        Minimum::NotReached => continue,
      }

      hint.ds_coord += delta;
      let Ok(pair) = hint.is_pair();

      self.adjust_checked_for_delta(index, delta, pair)?;
    }

    Ok(())
  }

  fn adjust_checked_for_i_steps(i: u64, pair: PairClass) -> core::result::Result<u64, Never> {
    Ok(match pair {
      PairClass::Pair => i.wrapping_add(1),
      PairClass::Other => i,
    })
  }

  fn adjust_checked_on_i_steps(&mut self, pair: PairClass, j: u64) -> Result<(), ReadError> {
    match pair {
      PairClass::Pair => self.update_hint_scale(j)?,
      PairClass::Other => {}
    }

    Ok(())
  }

  fn adjust_checked_for_delta(
    &mut self,
    index: u64,
    delta: Fixed,
    pair: PairClass,
  ) -> Result<(), ReadError> {
    match pair {
      PairClass::Pair => {
        let other = self.edges.font_record_mut(index.wrapping_sub(1))?;
        other.ds_coord += delta;
      }
      PairClass::Other => {}
    }

    Ok(())
  }

  fn update_hint_scale(&mut self, index: u64) -> Result<(), ReadError> {
    let previous = match index.checked_sub(1) {
      Some(previous) => previous,
      None => return Ok(()),
    };
    let current = self.edges.font_record(index)?;
    let a = *current;
    let b = self.edges.font_record_mut(previous)?;

    Self::update_cs_coord(a, b)
  }

  fn update_cs_coord(a: Hint, b: &mut Hint) -> Result<(), ReadError> {
    match Equality::from(a.cs_coord == b.cs_coord) {
      Equality::Unequal => b.scale = (a.ds_coord - b.ds_coord) / (a.cs_coord - b.cs_coord),
      Equality::Equal => {}
    }

    Ok(())
  }

  fn adjust_pair(
    &mut self,
    range: core::ops::RangeInclusive<u64>,
  ) -> Result<Option<Fixed>, ReadError> {
    let (i, j) = range.into_inner();
    let first = self.edges.font_record(i)?;
    let last = self.edges.font_record(j)?;
    let Ok(frac_down) = first.ds_coord.fract();
    let Ok(frac_up) = last.ds_coord.fract();
    let down_move_down = Fixed::ZERO - frac_down;
    let up_move_down = Fixed::ZERO - frac_up;
    let Ok((down_move_up, up_move_up)) = Self::adjust_pair_down_move_up(frac_down, frac_up);

    let move_up = down_move_up.min(up_move_up);
    let move_down = down_move_down.max(up_move_down);
    let next = match LowerBound::from(j < self.len.wrapping_sub(1)) {
      LowerBound::Below => {
        let following = self.edges.font_record(j.wrapping_add(1))?;
        Some(following)
      }
      LowerBound::NotBelow => None,
    };
    let can_raise =
      next.is_none_or(|after| after.ds_coord >= last.ds_coord + move_up + MIN_COUNTER);
    let can_lower = match i.checked_sub(1) {
      Some(index) => {
        let previous = self.edges.font_record(index)?;
        previous.ds_coord <= first.ds_coord + move_down - MIN_COUNTER
      }
      None => true,
    };
    let (adjustment, save) = match (can_raise, can_lower) {
      (true, true) => {
        let Ok(fixedbool) = Self::adjust_pair_move_down(move_up, move_down);
        fixedbool
      }
      (true, false) => (move_up, false),
      (false, true) => (move_down, move_up < -move_down),
      (false, false) => (Fixed::ZERO, true),
    };
    let retry = match (save, next) {
      (true, Some(after)) => {
        let Ok(locked) = after.is_locked();

        {
          let Ok(selected_locked) = Self::adjust_pair_locked(move_up, adjustment, locked);
          selected_locked
        }
      }
      _ => None,
    };
    let bottom = self.edges.font_record_mut(i)?;
    bottom.ds_coord += adjustment;

    match Equality::from(i == j) {
      Equality::Equal => {}
      Equality::Unequal => {
        let top = self.edges.font_record_mut(j)?;
        top.ds_coord += adjustment;
      }
    }

    Ok(retry)
  }

  fn adjust_pair_down_move_up(
    frac_down: Fixed,
    frac_up: Fixed,
  ) -> core::result::Result<(Fixed, Fixed), Never> {
    let down_move_up = match Equality::from(frac_down == Fixed::ZERO) {
      Equality::Equal => Fixed::ZERO,
      Equality::Unequal => Fixed::ONE - frac_down,
    };
    let up_move_up = match Equality::from(frac_up == Fixed::ZERO) {
      Equality::Equal => Fixed::ZERO,
      Equality::Unequal => Fixed::ONE - frac_up,
    };
    Ok((down_move_up, up_move_up))
  }

  fn adjust_pair_move_down(
    move_up: Fixed,
    move_down: Fixed,
  ) -> core::result::Result<(Fixed, bool), Never> {
    Ok(match LowerBound::from(-move_down < move_up) {
      LowerBound::Below => (move_down, false),
      LowerBound::NotBelow => (move_up, false),
    })
  }

  fn adjust_pair_locked(
    move_up: Fixed,
    adjustment: Fixed,
    locked: LockState,
  ) -> core::result::Result<Option<Fixed>, Never> {
    Ok(match locked {
      crate::explicit_answers::LockState::Unlocked => Some(move_up - adjustment),
      crate::explicit_answers::LockState::Locked => None,
    })
  }
}

fn nearest_family_edge(
  (flat, units_per_pixel): (Fixed, Fixed),
  candidates: impl Iterator<Item = Fixed>,
) -> Result<Fixed, Never> {
  let mut nearest = flat;
  let mut min_diff = Fixed::MAX;

  for family_flat in candidates {
    let Ok(diff) = (flat - family_flat).abs();

    match Requirements::from(diff < min_diff.min(units_per_pixel)) {
      Requirements::Met => {
        nearest = family_flat;
        min_diff = diff;
      }
      Requirements::Unmet => {}
    }
  }

  Ok(nearest)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_reading::{FontRef, types::F2Dot14};

  #[must_use]
  fn make_hint_state() -> Result<HintState, Never> {
    #[must_use]
    fn make_blues(values: &[f64]) -> Result<Blues, Never> {
      Ok(Blues::new(values.iter().copied().map(|input| {
        let Ok(value) = Fixed::from_f64(input);
        value
      })))
    }

    let params = HintParams {
      blues: ({
        let Ok(explicit_value) = make_blues(&[
          -15.0, 0.0, 536.0, 547.0, 571.0, 582.0, 714.0, 726.0, 760.0, 772.0,
        ]);
        explicit_value
      }),
      other_blues: ({
        let Ok(explicit_value) = make_blues(&[-255.0, -240.0]);
        explicit_value
      }),
      blue_scale: ({
        let Ok(value) = Fixed::from_f64(0.05);
        value
      }),
      blue_shift: ({
        let Ok(value) = Fixed::from_i32(7);
        value
      }),
      blue_fuzz: Fixed::ZERO,
      ..Default::default()
    };

    HintState::new(
      &params,
      Fixed::ONE
        / ({
          let Ok(value) = Fixed::from_i32(64);
          value
        }),
    )
  }

  #[test]
  fn scaled_blue_zones() {
    let Ok(state) = make_hint_state();
    assert!(!state.do_em_box_hints);
    assert_eq!(state.zone_count, 6);
    assert_eq!(
      state.boost,
      ({
        let Ok(value) = Fixed::from_bits(27035);
        value
      })
    );
    assert!(state.suppress_overshoot);

    let expected_zones = [
      (-983040, 0, 0, 0, true),
      (35127296, 35848192, 35127296, 589824, false),
      (37421056, 38141952, 37421056, 589824, false),
      (46792704, 47579136, 46792704, 786432, false),
      (49807360, 50593792, 49807360, 786432, false),
      (-16711680, -15728640, -15728640, -262144, true),
    ]
    .map(|(bottom, top, flat, scaled, is_bottom)| {
      let Ok(cs_bottom_edge) = Fixed::from_bits(bottom);
      let Ok(cs_top_edge) = Fixed::from_bits(top);
      let Ok(cs_flat_edge) = Fixed::from_bits(flat);
      let Ok(ds_flat_edge) = Fixed::from_bits(scaled);
      BlueZone {
        cs_bottom_edge,
        cs_top_edge,
        cs_flat_edge,
        ds_flat_edge,
        is_bottom,
      }
    });
    let Ok(zones) = state.zones();
    assert_eq!(zones, &expected_zones);
  }

  #[test]
  fn blue_zone_capture() {
    use crate::explicit_answers::{
      HintCapture::{Captured, Missed},
      LockState::{Locked, Unlocked},
    };
    let Ok(state) = make_hint_state();
    let Ok(ds_coord) = Fixed::from_f64(2.3);
    let Ok(cs_coord) = Fixed::from_bits(35127297);
    let bottom = Hint {
      flags: PAIR_BOTTOM,
      ds_coord,
      ..Default::default()
    };
    let top = Hint {
      flags: PAIR_TOP,
      cs_coord,
      ds_coord,
      ..Default::default()
    };

    let cases = [
      (bottom, top, Captured, Locked, Locked),
      (
        Hint {
          cs_coord: Fixed::MIN,
          ..bottom
        },
        Hint {
          cs_coord: Fixed::MIN,
          ..top
        },
        Missed,
        Unlocked,
        Unlocked,
      ),
      (bottom, Hint { flags: 0, ..top }, Captured, Locked, Unlocked),
      (Hint { flags: 0, ..bottom }, top, Captured, Unlocked, Locked),
    ];
    for (mut lower, mut upper, expected, lower_lock, upper_lock) in cases {
      let Ok(capture) = state.capture(&mut lower, &mut upper);
      let Ok(lower_state) = lower.is_locked();
      let Ok(upper_state) = upper.is_locked();
      assert_eq!(capture, expected);
      assert_eq!(lower_state, lower_lock);
      assert_eq!(upper_state, upper_lock);
    }
  }

  #[test]
  fn hint_mask_ops() -> Result<(), &'static str> {
    let max_bits = u64::from(HINT_MASK_SIZE).wrapping_mul(8);
    let Ok(all_bits) = HintMask::all();

    for i in 0..max_bits {
      let Ok(all_bit) = all_bits.get(i);
      assert!(matches!(all_bit, HintBit::Set));
    }

    let odd_bits = match HintMask::new(
      &[0b01010101; match console_core_number_conversion::const_u8_index(HINT_MASK_SIZE) {
        Ok(size) => size,
      }],
    ) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    let Ok(cleared_bits) = hint_mask_ops_cleared_bits(max_bits, odd_bits);

    assert_eq!(cleared_bits.mask, HintMask::default().mask);
    Ok(())
  }

  #[cfg(test)]
  fn hint_mask_ops_cleared_bits(
    max_bits: u64,
    odd_bits: HintMask,
  ) -> core::result::Result<HintMask, Never> {
    for i in 0..max_bits {
      assert_eq!(
        i & 1 != 0,
        matches!(
          {
            let Ok(explicit_value) = odd_bits.get(i);
            explicit_value
          },
          HintBit::Set
        )
      );
    }

    let mut cleared_bits = odd_bits;

    for i in 0..max_bits {
      match Equality::from(i & 1 == 0) {
        Equality::Unequal => {
          let Ok(()) = cleared_bits.clear(i);
        }
        Equality::Equal => {}
      }
    }

    Ok(cleared_bits)
  }

  fn expected_hint_edges() -> Result<[Hint; 4], console_core_never::Never> {
    Ok(
      [
        (0, 0, 0, 526, GHOST_BOTTOM | LOCKED),
        (1, 16318464, 131072, 524, PAIR_BOTTOM),
        (1, 17563648, 141028, 592, PAIR_TOP),
        (2, 45481984, 393216, 524, GHOST_TOP | LOCKED),
      ]
      .map(|(index, source, target, factor, flags)| {
        let Ok(cs_coord) = Fixed::from_bits(source);
        let Ok(ds_coord) = Fixed::from_bits(target);
        let Ok(scale) = Fixed::from_bits(factor);
        Hint {
          index,
          cs_coord,
          ds_coord,
          scale,
          flags,
        }
      }),
    )
  }

  #[test]
  fn hint_mapping() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let Ok(outlines_value) = super::super::Outlines::new(&font);
    let cff_font = outlines_value.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let Ok(coord) = F2Dot14::from_f32(-1.0);
    let subfont = cff_font.subfont(0, Some(8.0), &[coord; 2])?;
    let state = subfont.hint_state;
    let Ok(mut initial_map) = HintMap::new(state.scale);
    let Ok(mut map) = HintMap::new(state.scale);

    let mut stems =
      [(1376256, 0), (16318464, 17563648), (45481984, 44171264)].map(|(start, end)| {
        let Ok(min) = Fixed::from_bits(start);
        let Ok(max) = Fixed::from_bits(end);
        StemHint {
          min,
          max,
          ..Default::default()
        }
      });
    let Ok(()) = map.build(
      &state,
      Some({
        let Ok(explicit_value) = HintMask::all();
        explicit_value
      }),
      Some(&mut initial_map),
      &mut stems,
      Fixed::ZERO,
      HintPass::Subsequent,
    );

    let Ok(expected_edges) = expected_hint_edges();
    let Ok(range) = console_core_number_conversion::indices_to(..map.len);
    let edges = map
      .edges
      .get(range)
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    assert_eq!(expected_edges, edges);

    let mappings = [
      (0, 0),
      (44302336, 382564),
      (45481984, 393216),
      (16318464, 131072),
      (17563648, 141028),
      (49676288, 426752),
      (56754176, 483344),
      (57868288, 492252),
      (50069504, 429896),
    ];
    for (coord_2, expected) in mappings {
      let Ok(source) = Fixed::from_bits(coord_2);
      let Ok(actual) = map.transform(source);
      let Ok(target) = Fixed::from_bits(expected);
      assert_eq!(actual, target);
    }

    Ok(())
  }

  #[test]
  fn midpoint_avoids_overflow() {
    let Ok(a) = console_core_number_conversion::wrapped::<_, i32>(i16::MAX);
    let b = i32::wrapping_sub(a, 1);
    assert!(
      i32::wrapping_add(a, b)
        > ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(i16::MAX);
          migrated_value
        })
    );
    let Ok(mid) = super::midpoint(
      {
        let Ok(value) = Fixed::from_i32(a);
        value
      },
      {
        let Ok(value) = Fixed::from_i32(b);
        value
      },
    );
    assert_eq!(
      i32::wrapping_div(i32::wrapping_add(a, b), 2),
      i32::wrapping_shr(
        {
          let Ok(value) = mid.to_bits();
          value
        },
        16_u32
      )
    );
  }

  #[doc = " HintingSink is mostly pass-through. This test captures the logic"]
  #[doc = " around omission of pending lines that match subpath start."]
  #[doc = " See HintingSink::maybe_close_subpath for details."]
  #[test]
  fn hinting_sink_omits_closing_line_that_matches_start() {
    let state = HintState {
      scale: Fixed::ONE,
      ..Default::default()
    };
    let mut path = Path::default();
    let Ok(mut sink) = HintingSink::new(&state, &mut path);
    let [one, two, three, four, five, six] = [1., 2., 3., 4., 5., 6.].map(|n| {
      let Ok(coord) = Fixed::from_f64(n);
      coord
    });
    let move1_2 = [one, two];
    let line2_3 = [two, three];
    let line3_4 = [three, four];
    let curve = [three, four, five, six, one, two];

    sink.move_to(one, two);
    sink.line_to(two, three);
    sink.line_to(one, two);

    sink.move_to(one, two);
    sink.line_to(two, three);
    sink.line_to(three, four);

    sink.move_to(one, two);
    sink.line_to(two, three);
    sink.curve_to(three, four, five, six, one, two);
    sink.finish();

    assert_eq!(
      &path.0,
      &[
        MoveTo(move1_2),
        LineTo(line2_3),
        Close,
        MoveTo(move1_2),
        LineTo(line2_3),
        LineTo(line3_4),
        Close,
        MoveTo(move1_2),
        LineTo(line2_3),
        CurveTo(curve),
        Close,
      ]
    );
  }

  #[derive(Copy, Clone, PartialEq, Debug)]
  enum Command {
    MoveTo([Fixed; 2]),
    LineTo([Fixed; 2]),
    CurveTo([Fixed; 6]),
    Close,
  }

  use Command::*;

  #[derive(Default)]
  struct Path(Vec<Command>);

  impl CommandSink for Path {
    fn move_to(&mut self, x: Fixed, y: Fixed) {
      self.0.push(MoveTo([x, y]));
    }

    fn line_to(&mut self, x: Fixed, y: Fixed) {
      self.0.push(LineTo([x, y]));
    }

    console_core_font_reading::font_curve_coordinates!(curve_to_fixed, Fixed, Point);

    fn curve_to_fixed(
      &mut self,
      Point { x: cx0, y: cy0 }: Point<Fixed>,
      Point { x: cx1, y: cy1 }: Point<Fixed>,
      Point { x, y }: Point<Fixed>,
    ) -> core::result::Result<(), console_core_never::Never> {
      self.0.push(CurveTo([cx0, cy0, cx1, cy1, x, y]));
      Ok(())
    }

    fn close(&mut self) {
      self.0.push(Close);
    }
  }
}
