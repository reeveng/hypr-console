use crate::explicit_answers::{ActionReadiness, BreakSafety, Flag, PatternMatch, Presence};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::layout::DELETED_GLYPH;
use super::map::RangeFlags;
use crate::U32Set;
use crate::hb::buffer::{HB_BUFFER_SCRATCH_FLAG_SHAPER0, hb_buffer_t};
use crate::hb::face::Scale;
use crate::hb::face::Shaper;
use crate::hb::hb_mask_t;
use crate::hb::ot_layout_gsubgpos::MappingCache;
use crate::hb::ot_shape_plan::ShapePlan;
use console_core_font_reading::tables::aat::*;
use console_core_font_reading::types::{FixedSize, GlyphId};

pub const HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED: u32 = HB_BUFFER_SCRATCH_FLAG_SHAPER0;

pub(crate) const START_OF_TEXT: u16 = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateTransition {
  pub(crate) action: ActionReadiness,
  pub(crate) next_state: u16,
  pub(crate) advance: Presence,
}

impl StateTransition {
  pub(crate) fn break_safety(
    self,
    state: u16,
    safe_states: u64,
    initial: impl FnOnce() -> Option<Self>,
    end_action: impl FnOnce() -> Option<ActionReadiness>,
  ) -> Result<BreakSafety, console_core_never::Never> {
    match (self.action, state, self.advance, self.next_state) {
      (ActionReadiness::Ready, ..) => return Ok(BreakSafety::Unsafe),
      (_, START_OF_TEXT, ..) | (_, _, Presence::Absent, START_OF_TEXT) => {}
      _ => match Equality::from(initial() == Some(self)) {
        Equality::Unequal => return Ok(BreakSafety::Unsafe),
        Equality::Equal => {}
      },
    }

    Ok(match state {
      0..64 => match safe_states & 1_u64.wrapping_shl(u32::from(state)) {
        0 => BreakSafety::Unsafe,
        _ => BreakSafety::Safe,
      },
      _ => match end_action() {
        Some(ActionReadiness::Blocked) => BreakSafety::Safe,
        Some(ActionReadiness::Ready) | None => BreakSafety::Unsafe,
      },
    })
  }
}

pub(crate) fn mark_boundary(
  buffer: &mut hb_buffer_t,
  safety: BreakSafety,
) -> Result<(), console_core_never::Never> {
  let Ok(backtrack) = buffer.backtrack_len();

  match (safety, backtrack.checked_sub(1), buffer.idx < buffer.len) {
    (BreakSafety::Unsafe, Some(previous), true) => {
      buffer.unsafe_to_break_from_outbuffer(Some(previous), Some(buffer.idx.wrapping_add(1)))
    }
    _ => Ok(()),
  }
}

pub(crate) type ClassCache = MappingCache;

#[must_use]
pub(crate) fn get_class<T: bytemuck::AnyBitPattern + FixedSize>(
  machine: &ExtendedStateTable<'_, T>,
  glyph_id: GlyphId,
  cache: Option<&ClassCache>,
) -> Result<u16, Never> {
  let Ok(key) = glyph_id.to_u32();

  match cache {
    Some(entries) => match entries.get(key) {
      Ok(Some(known)) => return console_core_number_conversion::wrapped::<_, u16>(known),
      Ok(None) => {}
    },
    None => {}
  }

  let Ok(klass) = get_class_klass(machine, glyph_id, cache, key);

  Ok(klass)
}

fn get_class_klass<T: bytemuck::AnyBitPattern + FixedSize>(
  machine: &ExtendedStateTable<'_, T>,
  glyph_id: GlyphId,
  cache: Option<&ClassCache>,
  key: u32,
) -> Result<u16, Never> {
  let klass = match machine.class(glyph_id) {
    Ok(value) => value,
    Err(_unclassified_glyph) => {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u16>(class::OUT_OF_BOUNDS);
      migrated_value
    }
  };

  match cache {
    Some(entries) => {
      let Ok(()) = entries.set(crate::arguments::CacheMapping {
        key,
        value: u32::from(klass),
      });
    }
    None => {}
  }

  Ok(klass)
}

#[doc = " HB: hb_aat_apply_context_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-layout-common.hh#L108>"]
#[doc(alias = "hb_aat_apply_context_t")]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Font classes, buffer direction, feature ranges and optional per-machine caches vary independently"
  )
)]
pub struct AatApplyContext<'a> {
  pub plan: &'a ShapePlan,
  pub face: &'a Shaper<'a>,
  pub scale: Scale,
  pub buffer: &'a mut hb_buffer_t,
  pub has_glyph_classes: bool,
  pub range_flags: Option<&'a [RangeFlags]>,
  pub subtable_flags: hb_mask_t,
  pub(crate) buffer_is_reversed: bool,

  using_buffer_glyph_set: bool,
  pub(crate) first_set: Option<&'a U32Set>,
  pub(crate) second_set: Option<&'a U32Set>,
  pub(crate) machine_class_cache: Option<&'a ClassCache>,
  pub(crate) start_end_safe_to_break: u64,
}

impl<'a> AatApplyContext<'a> {
  pub fn new(
    plan: &'a ShapePlan,
    face: &'a Shaper<'a>,
    scale: Scale,
    buffer: &'a mut hb_buffer_t,
  ) -> Result<Self, Never> {
    Ok(Self {
      plan,
      face,
      scale,
      buffer,
      has_glyph_classes: matches!(
        {
          let Ok(explicit_value) = face.ot_tables.has_glyph_classes();
          explicit_value
        },
        crate::explicit_answers::Presence::Present
      ),
      range_flags: None,
      subtable_flags: 0,
      buffer_is_reversed: false,
      using_buffer_glyph_set: false,
      first_set: None,
      second_set: None,
      machine_class_cache: None,
      start_end_safe_to_break: 0,
    })
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_x(&self, value: i32) -> Result<i32, Never> {
    let Ok(explicit_value) = self.scale.scale_x(value);

    Ok(explicit_value)
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_y(&self, value: i32) -> Result<i32, Never> {
    let Ok(explicit_value) = self.scale.scale_y(value);

    Ok(explicit_value)
  }

  pub(crate) fn reverse_buffer(&mut self) -> Result<(), Never> {
    let Ok(()) = self.buffer.reverse();
    self.buffer_is_reversed = !self.buffer_is_reversed;

    Ok(())
  }

  pub(crate) fn setup_buffer_glyph_set(&mut self) -> Result<(), Never> {
    self.using_buffer_glyph_set = self.buffer.len >= 4;

    match Flag::from(self.using_buffer_glyph_set) {
      Flag::Set => {
        let Ok(()) = self.buffer.update_glyph_set();
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  #[must_use]
  pub(crate) fn buffer_intersects_machine(
    &self,
  ) -> Result<crate::explicit_answers::Overlap, Never> {
    Ok(crate::explicit_answers::Overlap::from(
      match &self.first_set {
        Some(first_set) => {
          match Flag::from(self.using_buffer_glyph_set) {
            Flag::Set => {
              return Ok(crate::explicit_answers::Overlap::from({
                let Ok(value) = self.buffer.glyph_set.intersects_set(first_set);

                matches!(value, console_core_integer_sets::Overlap::Intersecting)
              }));
            }
            Flag::Clear => {}
          }

          for info in &self.buffer.info {
            match PatternMatch::from({
              let Ok(value) = first_set.contains(info.glyph_id);

              matches!(value, console_core_integer_sets::Presence::Present)
            }) {
              PatternMatch::Matched => {
                return Ok(crate::explicit_answers::Overlap::from(true));
              }
              PatternMatch::Mismatched => {}
            }
          }

          false
        }
        None => true,
      },
    ))
  }

  pub fn output_glyph(&mut self, glyph: u32) -> Result<(), Never> {
    let Ok(()) = self.output_glyph_using_buffer_glyph_set(glyph);

    match Equality::from(glyph == DELETED_GLYPH) {
      Equality::Equal => {
        self.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED;
        let Ok(()) = (match self.buffer.cur_mut(0) {
          Ok(glyph_2) => glyph_2,
          Err(limit) => return self.buffer.record_limit(limit),
        })
        .set_aat_deleted();
      }
      Equality::Unequal => match Flag::from(self.has_glyph_classes) {
        Flag::Set => {
          (match self.buffer.cur_mut(0) {
            Ok(glyph_3) => glyph_3,
            Err(limit) => return self.buffer.record_limit(limit),
          })
          .layout
          .glyph_props = {
            let Ok(explicit_value) = self.face.ot_tables.glyph_props(
              <::console_core_font_reading::types::GlyphId as ::core::convert::From<u32>>::from(
                glyph,
              ),
            );
            explicit_value
          };
        }
        Flag::Clear => {}
      },
    }

    let Ok(()) = self.buffer.output_glyph(glyph);

    Ok(())
  }

  fn output_glyph_using_buffer_glyph_set(&mut self, glyph: u32) -> Result<(), Never> {
    match Flag::from(self.using_buffer_glyph_set) {
      Flag::Set => {
        let Ok(_) = self.buffer.glyph_set.insert(glyph);
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  fn update_properties(&mut self, index: u64, glyph: u32) -> Result<(), crate::BufferLimit> {
    let position = index;
    let info = self
      .buffer
      .info
      .get_mut({
        let Ok(position_2) = console_core_number_conversion::index(position);
        position_2
      })
      .ok_or(crate::BufferLimit::GlyphIndex)?;

    match glyph {
      DELETED_GLYPH => {
        self.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED;
        let Ok(()) = info.set_aat_deleted();
      }
      _ => {}
    }

    match Flag::from(self.using_buffer_glyph_set) {
      Flag::Set => {
        let Ok(_previous) = self.buffer.glyph_set.insert(glyph);
      }
      Flag::Clear => {}
    }

    match Flag::from(self.has_glyph_classes) {
      Flag::Set => {
        let Ok(properties) = self
          .face
          .ot_tables
          .glyph_props(console_core_font_reading::types::GlyphId::from(glyph));
        info.layout.glyph_props = properties;
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  pub fn replace_glyph(&mut self, glyph: u32) -> Result<(), Never> {
    let index = self.buffer.idx;

    match self.update_properties(index, glyph) {
      Ok(()) => self.buffer.replace_glyph(glyph),
      Err(limit) => self.buffer.record_limit(limit),
    }
  }

  pub fn delete_glyph(&mut self) -> Result<(), Never> {
    self.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED;
    let Ok(()) = ({
      let explicit_value = match self.buffer.cur_mut(0) {
        Ok(glyph) => glyph,
        Err(limit) => return self.buffer.record_limit(limit),
      };
      explicit_value
    })
    .set_aat_deleted();
    let Ok(()) = self.buffer.replace_glyph(DELETED_GLYPH);

    Ok(())
  }

  pub fn replace_glyph_inplace(&mut self, i: u64, glyph: u32) -> Result<(), Never> {
    let index = i;

    match self.update_properties(index, glyph) {
      Ok(()) => {}
      Err(limit) => return self.buffer.record_limit(limit),
    }

    match self.buffer.info.font_record_mut(i) {
      Ok(info) => info.glyph_id = glyph,
      Err(_out_of_bounds) => return self.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }

    Ok(())
  }
}

pub trait TypedCollectGlyphs<T: LookupValue> {
  #[doc = " Add all indices into `set`."]
  fn collect_glyphs(&self, set: &mut U32Set, num_glyphs: u32) -> Result<(), Never> {
    self.collect_glyphs_except::<_>(set, num_glyphs, |_| false);

    Ok(())
  }

  #[doc = " For each valid index, read the value of type `T`."]
  #[doc = " Insert the index into `set` unless `reject(value)` is true."]
  fn collect_glyphs_except<F>(&self, _set: &mut U32Set, _num_glyphs: u32, _reject: F)
  where
    F: Fn(T) -> bool;
}

impl<T> TypedCollectGlyphs<T> for TypedLookup<'_, T>
where
  T: LookupValue,
{
  fn collect_glyphs(&self, set: &mut U32Set, num_glyphs: u32) -> Result<(), Never> {
    let Ok(()) = self.lookup.collect_glyphs::<T>(set, num_glyphs);

    Ok(())
  }

  fn collect_glyphs_except<F>(&self, set: &mut U32Set, num_glyphs: u32, reject: F)
  where
    F: Fn(T) -> bool,
  {
    self
      .lookup
      .collect_glyphs_except::<T, F>(set, num_glyphs, reject);
  }
}

pub trait CollectGlyphs {
  #[doc = " Add all indices into `set`."]
  fn collect_glyphs<T>(&self, set: &mut U32Set, num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    self.collect_glyphs_except::<T, _>(set, num_glyphs, |_| false);

    Ok(())
  }

  #[doc = " For each valid index, read the value of type `T`."]
  #[doc = " Insert the index into `set` unless `reject(value)` is true."]
  fn collect_glyphs_except<T, F>(&self, _set: &mut U32Set, _num_glyphs: u32, _reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool;
}

impl CollectGlyphs for Lookup<'_> {
  fn collect_glyphs<T>(&self, set: &mut U32Set, num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    match self {
      Lookup::Format0(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
      Lookup::Format2(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
      Lookup::Format4(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
      Lookup::Format6(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
      Lookup::Format8(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
      Lookup::Format10(lookup) => {
        let Ok(explicit_value) = lookup.collect_glyphs::<T>(set, num_glyphs);
        explicit_value
      }
    };

    Ok(())
  }

  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    match self {
      Lookup::Format0(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
      Lookup::Format2(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
      Lookup::Format4(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
      Lookup::Format6(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
      Lookup::Format8(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
      Lookup::Format10(lookup) => {
        lookup.collect_glyphs_except::<T, F>(set, num_glyphs, reject);
      }
    }
  }
}

impl CollectGlyphs for Lookup0<'_> {
  fn collect_glyphs<T>(&self, set: &mut U32Set, num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    let Ok(()) = set.insert_range(0..=num_glyphs.within_limits_subtract(1));

    Ok(())
  }

  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let values = match self.values::<T>() {
      Ok(items) => items,
      Err(_invalid_lookup_value) => return,
    };

    for (i, value) in values
      .iter()
      .take({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(num_glyphs);
          migrated_value
        });
        position
      })
      .enumerate()
    {
      match PatternMatch::from(!reject({
        let Ok(value_2) = value.get();
        value_2
      })) {
        PatternMatch::Matched => {
          let Ok(_) = set.insert({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
            migrated_value
          });
        }
        PatternMatch::Mismatched => {}
      }
    }
  }
}

impl CollectGlyphs for Lookup2<'_> {
  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let segments = match self.segments::<T>() {
      Ok(items) => items,
      Err(_invalid_lookup_value) => return,
    };

    for segment in segments {
      let value = segment.value;

      match PatternMatch::from(!reject({
        let Ok(value_2) = value.get();
        value_2
      })) {
        PatternMatch::Mismatched => continue,
        PatternMatch::Matched => {}
      }

      match Equality::from(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value_3) = segment.first_glyph.get();
            value_3
          });
          migrated_value
        }) == DELETED_GLYPH,
      ) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let Ok(()) = set.insert_range(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value_4) = segment.first_glyph.get();
            value_4
          });
          migrated_value
        })..=({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value_5) = segment.last_glyph.get();
            value_5
          });
          migrated_value
        }),
      );
    }
  }
}

impl CollectGlyphs for Lookup4<'_> {
  fn collect_glyphs<T>(&self, set: &mut U32Set, _num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    let Ok(segments) = self.segments();

    for segment in segments {
      match Equality::from(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value) = segment.first_glyph.get();
            value
          });
          migrated_value
        }) == DELETED_GLYPH,
      ) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let Ok(()) = set.insert_range(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value) = segment.first_glyph.get();
            value
          });
          migrated_value
        })..=({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value) = segment.last_glyph.get();
            value
          });
          migrated_value
        }),
      );
    }

    Ok(())
  }

  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let Ok(segments) = self.segments();

    for (segment_idx, segment) in segments.iter().enumerate() {
      match Equality::from(
        ({
          let Ok(first_glyph_value) = segment.first_glyph.get();
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u32>(first_glyph_value);
          migrated_value
        }) == DELETED_GLYPH,
      ) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let segment_values = self.segment_values({
        let Ok(value) = console_core_number_conversion::fitted::<_, u64>(segment_idx);
        value
      });

      let segment_values_2 = match segment_values {
        Ok(values) => values,
        Err(_invalid_lookup_value) => continue,
      };

      'inner_for_2: for (i, value) in segment_values_2.iter().enumerate() {
        let Ok(value_4) = value.get();

        match PatternMatch::from(!reject(value_4)) {
          PatternMatch::Mismatched => continue 'inner_for_2,
          PatternMatch::Matched => {}
        }

        let Ok(_) = set.insert(u32::wrapping_add(
          {
            let Ok(first_glyph_value_2) = segment.first_glyph.get();
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u32>(first_glyph_value_2);
            migrated_value
          },
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
            migrated_value
          },
        ));
      }
    }
  }
}

impl CollectGlyphs for Lookup6<'_> {
  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let entries = self.entries();

    let entries_2 = match entries {
      Ok(items) => items,
      Err(_invalid_lookup_value) => return,
    };

    for entry in entries_2 {
      let value = entry.value;

      match PatternMatch::from(!reject({
        let Ok(value_2) = value.get();
        value_2
      })) {
        PatternMatch::Mismatched => continue,
        PatternMatch::Matched => {}
      }

      match Equality::from(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value_3) = entry.glyph.get();
            value_3
          });
          migrated_value
        }) == DELETED_GLYPH,
      ) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let Ok(_) = set.insert({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(value_4) = entry.glyph.get();
          value_4
        });
        migrated_value
      });
    }
  }
}

impl CollectGlyphs for Lookup8<'_> {
  fn collect_glyphs<T>(&self, set: &mut U32Set, _num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    let Ok(value_array) = self.value_array();
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(value_array.len());
    let n_values = fixed_index;
    let Ok(first_glyph) = self.first_glyph();

    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      }) == DELETED_GLYPH,
    ) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(()) = set.insert_range(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      })
        ..=u32::wrapping_add(
          {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u32>(first_glyph);
            migrated_value
          },
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
              (n_values).within_limits_subtract(1),
            );
            migrated_value
          },
        ),
    );

    Ok(())
  }

  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let Ok(values) = self.value_array();
    let Ok(first_glyph) = self.first_glyph();

    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      }) == DELETED_GLYPH,
    ) {
      Equality::Equal => {
        return;
      }
      Equality::Unequal => {}
    }

    for (i, value) in values.iter().enumerate() {
      match PatternMatch::from(!reject(T::from_u16({
        let value_2 = value.get();

        {
          let Ok(explicit_value) = value_2;
          explicit_value
        }
      }))) {
        PatternMatch::Matched => {
          let Ok(_) = set.insert(u32::wrapping_add(
            {
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u32>(first_glyph);
              migrated_value
            },
            {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
              migrated_value
            },
          ));
        }
        PatternMatch::Mismatched => {}
      }
    }
  }
}

impl CollectGlyphs for Lookup10<'_> {
  fn collect_glyphs<T>(&self, set: &mut U32Set, _num_glyphs: u32) -> Result<(), Never>
  where
    T: LookupValue,
  {
    let Ok(n_values) = self.glyph_count();
    let Ok(first_glyph) = self.first_glyph();

    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      }) == DELETED_GLYPH,
    ) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(()) = set.insert_range(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      })
        ..=u32::wrapping_add(
          {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u32>(first_glyph);
            migrated_value
          },
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
              n_values.within_limits_subtract(1),
            );
            migrated_value
          },
        ),
    );

    Ok(())
  }

  fn collect_glyphs_except<T, F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    T: LookupValue,
    F: Fn(T) -> bool,
  {
    let Ok(first_glyph) = self.first_glyph();

    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
        migrated_value
      }) == DELETED_GLYPH,
    ) {
      Equality::Equal => {
        return;
      }
      Equality::Unequal => {}
    }

    let Ok(glyph_count) = self.glyph_count();

    for i in 0..glyph_count {
      let idx = u32::wrapping_add(
        {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(first_glyph);
          migrated_value
        },
        {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
          migrated_value
        },
      );

      let value = self.value::<T>({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(idx);
        migrated_value
      });

      match value {
        Ok(value_2) => match PatternMatch::from(!reject(value_2)) {
          PatternMatch::Matched => {
            let Ok(_) = set.insert(idx);
          }
          PatternMatch::Mismatched => {}
        },
        Err(_invalid_lookup_value) => continue,
      }
    }
  }
}

#[test]
fn breaks_require_equivalent_transitions_and_a_quiet_end() {
  let step = StateTransition {
    action: ActionReadiness::Blocked,
    next_state: 2,
    advance: Presence::Present,
  };
  let different = StateTransition {
    advance: Presence::Absent,
    ..step
  };
  let active = StateTransition {
    action: ActionReadiness::Ready,
    ..step
  };
  let Ok(equivalent) = step.break_safety(1, 2, || Some(step), || None);
  let Ok(mismatch) = step.break_safety(1, 2, || Some(different), || None);
  let Ok(missing) = step.break_safety(1, 2, || None, || None);
  let Ok(action) = active.break_safety(1, 2, || Some(active), || None);
  let Ok(unsafe_end) = step.break_safety(1, 0, || Some(step), || None);
  assert_eq!(equivalent, BreakSafety::Safe);
  assert_eq!(mismatch, BreakSafety::Unsafe);
  assert_eq!(missing, BreakSafety::Unsafe);
  assert_eq!(action, BreakSafety::Unsafe);
  assert_eq!(unsafe_end, BreakSafety::Unsafe);
}

#[test]
fn breaks_use_the_end_entry_beyond_the_cached_states() {
  let step = StateTransition {
    action: ActionReadiness::Blocked,
    next_state: START_OF_TEXT,
    advance: Presence::Absent,
  };
  let Ok(cached) = step.break_safety(63, 1_u64.wrapping_shl(63), || None, || None);
  let Ok(quiet) = step.break_safety(64, 0, || None, || Some(ActionReadiness::Blocked));
  let Ok(active) = step.break_safety(64, u64::MAX, || None, || Some(ActionReadiness::Ready));
  let Ok(missing) = step.break_safety(64, u64::MAX, || None, || None);
  assert_eq!(cached, BreakSafety::Safe);
  assert_eq!(quiet, BreakSafety::Safe);
  assert_eq!(active, BreakSafety::Unsafe);
  assert_eq!(missing, BreakSafety::Unsafe);
}
