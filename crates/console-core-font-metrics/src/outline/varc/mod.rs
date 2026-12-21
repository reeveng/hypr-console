//! Support for rendering variable composite glyphs from the VARC table.

use crate::explicit_answers::{Flag, Membership, Minimum, Requirements, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use alloc::vec::Vec;
use console_core_font_reading::{
  FontRef, ReadError, TableProvider,
  tables::{
    layout::Condition,
    varc::{
      DecomposedTransform, MultiItemVariationStore, SparseVariationRegionList, Varc,
      VarcComponent, VarcFlags,
    },
    variations::NO_VARIATION_INDEX,
  },
  types::{F2Dot14, GlyphId, Matrix},
};

use crate::{
  GLYF_COMPOSITE_RECURSION_LIMIT,
  instance::Size,
  outline::{DrawError, OutlinePen, cff, glyf, metrics::GlyphHMetrics, pen::PathStyle},
  provider::MetadataProvider,
};

use super::OutlineKind;
use crate::explicit_answers::PatternMatch;
use console_core_font_reading::{ArrayOfOffsets, types::Offset24};

enum ConditionStep<'a> {
  Evaluate(Condition<'a>),
  Negate,
  Next {
    children: ArrayOfOffsets<'a, Condition<'a>, Offset24>,
    index: u64,
    proceed_on: PatternMatch,
  },
}

impl<'a> ConditionStep<'a> {
  fn next_child(
    pending: &mut Vec<Self>,
    children: ArrayOfOffsets<'a, Condition<'a>, Offset24>,
    index: u64,
    proceed_on: PatternMatch,
  ) -> Result<(), DrawError> {
    let Ok(count) = children.len();

    match Minimum::from(index >= count) {
      Minimum::Reached => return Ok(()),
      Minimum::NotReached => {}
    }

    let child = children.get(index)?;
    pending.push(Self::Next {
      children,
      index: index.wrapping_add(1),
      proceed_on,
    });
    pending.push(Self::Evaluate(child));
    Ok(())
  }
}

type GlyphStack = Vec<GlyphId>;
type CoordVec = Vec<F2Dot14>;
type AxisIndexVec = Vec<u16>;
type AxisValueVec = Vec<f32>;
type DeltaVec = Vec<f32>;
type ScalarCacheVec = Vec<f32>;
type Affine = Matrix<f32>;

struct Scratchpad {
  deltas: DeltaVec,
  axis_indices: AxisIndexVec,
  axis_values: AxisValueVec,
}

impl Scratchpad {
  #[must_use]
  fn new() -> Result<Self, Never> {
    Ok(Self {
      deltas: DeltaVec::new(),
      axis_indices: AxisIndexVec::new(),
      axis_values: AxisValueVec::new(),
    })
  }
}

struct DrawingTarget<'a> {
  buf: &'a mut [u8],
  pen: &'a mut dyn OutlinePen,
}

struct GlyphPlacement<'a> {
  glyph_id: GlyphId,
  coverage_index: u16,
  current_coords: &'a [F2Dot14],
  parent_matrix: Affine,
}

struct VarcSharedContext<'a, 'b> {
  font_coords: &'b [F2Dot14],
  size: Size,
  path_style: PathStyle,
  coverage: &'b console_core_font_reading::tables::layout::CoverageTable<'a>,
  var_store: Option<&'b MultiItemVariationStore<'a>>,
  store_regions: Option<(
    &'b MultiItemVariationStore<'a>,
    &'b SparseVariationRegionList<'a>,
  )>,
}

#[derive(Clone)]
enum BaseOutlines<'a> {
  Glyf(glyf::Outlines<'a>),
  Cff(cff::Outlines<'a>),
}

impl<'a> BaseOutlines<'a> {
  #[must_use]
  fn glyph_count(&self) -> Result<u32, Never> {
    Ok(match self {
      Self::Glyf(glyf) => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(explicit_value) = glyf.glyph_count();
          explicit_value
        });
        migrated_value
      }
      Self::Cff(cff) => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(explicit_value) = cff.glyph_count();
          explicit_value
        });
        migrated_value
      }
    })
  }

  #[must_use]
  fn font(&self) -> Result<&FontRef<'a>, Never> {
    Ok(match self {
      Self::Glyf(glyf) => &glyf.font,
      Self::Cff(cff) => &cff.font,
    })
  }

  #[must_use]
  fn base_outline_kind(&self, glyph_id: GlyphId) -> Result<Option<OutlineKind<'a>>, Never> {
    Ok(match self {
      Self::Glyf(glyf) => Some(OutlineKind::Glyf(
        glyf.clone(),
        match match glyf.outline(glyph_id) {
          Ok(value) => Some(value),
          Err(_missing_glyph_outline) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
      )),
      Self::Cff(cff) => Some(OutlineKind::Cff(cff.clone(), glyph_id, {
        let Ok(explicit_value) = cff.subfont_index(glyph_id);
        explicit_value
      })),
    })
  }

  #[must_use]
  fn base_outline_memory(&self, glyph_id: GlyphId) -> Result<u64, Never> {
    match self {
      Self::Glyf(glyf) => match glyf.outline(glyph_id) {
        Ok(outline) => outline.required_buffer_size(super::Hinting::None),
        Err(_missing_outline) => Ok(0),
      },
      Self::Cff(..) => Ok(0),
    }
  }
}

#[derive(Clone)]
pub(crate) struct Outlines<'a> {
  varc: Varc<'a>,
  coverage: console_core_font_reading::tables::layout::CoverageTable<'a>,
  var_store: Option<MultiItemVariationStore<'a>>,
  regions: Option<SparseVariationRegionList<'a>>,
  base: BaseOutlines<'a>,
  glyph_metrics: GlyphHMetrics<'a>,
  units_per_em: u16,
  axis_count: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Outline {
  pub(crate) glyph_id: GlyphId,
  pub(crate) coverage_index: u16,
  max_component_memory: u64,
}

impl Outline {
  #[must_use]
  pub fn required_buffer_size(&self) -> Result<u64, Never> {
    Ok(self.max_component_memory)
  }
}

impl<'a> Outlines<'a> {
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> Result<Option<Self>, Never> {
    let varc = match match font.varc() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    {
      let Ok(explicit_value) = glyf::Outlines::new(font);

      match explicit_value {
        Some(glyf) => {
          return Self::from_base(font, varc, BaseOutlines::Glyf(glyf));
        }
        None => {}
      }
    }

    {
      let Ok(explicit_value) = cff::Outlines::new(font);

      match explicit_value {
        Some(cff) => {
          return Self::from_base(font, varc, BaseOutlines::Cff(cff));
        }
        None => {}
      }
    }

    Ok(None)
  }

  #[must_use]
  fn from_base(
    font: &FontRef<'a>,
    varc: Varc<'a>,
    base: BaseOutlines<'a>,
  ) -> Result<Option<Self>, Never> {
    let glyph_metrics = {
      let Ok(explicit_value) = GlyphHMetrics::new(font);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let Ok(units_per_em) = (match match font.head() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .units_per_em();
    let Ok(fixed_index) = match font.axes().len() {
      Ok(count) => console_core_number_conversion::fixed_index(count),
    };
    let coverage = match match varc.coverage() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let var_store = match match varc.multi_var_store() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let regions = match match var_store.as_ref().map(|s| s.region_list()).transpose() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(Self {
      varc,
      coverage,
      var_store,
      regions,
      base,
      glyph_metrics,
      units_per_em: (units_per_em),
      axis_count: fixed_index,
    }))
  }

  #[must_use]
  pub fn units_per_em(&self) -> Result<u16, Never> {
    Ok(self.units_per_em)
  }

  #[must_use]
  pub fn glyph_count(&self) -> Result<u32, Never> {
    let Ok(explicit_value) = self.base.glyph_count();

    Ok(explicit_value)
  }

  #[must_use]
  pub fn prefer_interpreter(&self) -> Result<crate::explicit_answers::HintPreference, Never> {
    Ok(crate::explicit_answers::HintPreference::from(false))
  }

  #[must_use]
  pub fn fractional_size_hinting(&self) -> Result<crate::explicit_answers::Switch, Never> {
    Ok(crate::explicit_answers::Switch::from(false))
  }

  #[must_use]
  pub fn font(&self) -> Result<&FontRef<'a>, Never> {
    let Ok(explicit_value) = self.base.font();

    Ok(explicit_value)
  }

  #[must_use]
  pub(crate) fn fallback_outline_kind(
    &self,
    glyph_id: GlyphId,
  ) -> Result<Option<OutlineKind<'a>>, Never> {
    let Ok(explicit_value) = self.base.base_outline_kind(glyph_id);

    Ok(explicit_value)
  }

  pub fn outline(&self, glyph_id: GlyphId) -> Result<Option<Outline>, ReadError> {
    let coverage_index = match self.coverage.get(glyph_id) {
      Some(coverage_index) => coverage_index,
      None => return Ok(None),
    };
    let max_component_memory = self.compute_max_component_memory(glyph_id, coverage_index)?;
    Ok(Some(Outline {
      glyph_id,
      coverage_index,
      max_component_memory,
    }))
  }

  #[doc = " Lightweight coverage lookup without computing max_component_memory."]
  fn coverage_index(&self, glyph_id: GlyphId) -> Result<Option<u16>, ReadError> {
    Ok(self.coverage.get(glyph_id))
  }

  fn compute_max_component_memory(
    &self,
    glyph_id: GlyphId,
    coverage_index: u16,
  ) -> Result<u64, ReadError> {
    let mut stack = GlyphStack::new();
    self.max_component_memory_for_glyph(glyph_id, coverage_index, &mut stack)
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "The component stack rejects cycles and stops at GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  fn max_component_memory_for_glyph(
    &self,
    glyph_id: GlyphId,
    coverage_index: u16,
    stack: &mut GlyphStack,
  ) -> Result<u64, ReadError> {
    match Membership::from(stack.contains(&glyph_id)) {
      Membership::Included => return Ok(0),
      Membership::Excluded => {}
    }

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(stack.len());

    match Minimum::from(fixed_index >= GLYF_COMPOSITE_RECURSION_LIMIT) {
      Minimum::Reached => return Ok(0),
      Minimum::NotReached => {}
    }

    stack.push(glyph_id);
    let mut max_memory = 0u64;
    let glyph = self.varc.glyph({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(coverage_index);
      migrated_value
    })?;

    for component in glyph.components() {
      let component_2 = component?;
      let component_gid = component_2.gid();
      let component_memory = match Equality::from(component_gid == glyph_id) {
        Equality::Equal => {
          let Ok(explicit_value) = self.base.base_outline_memory(component_gid);
          explicit_value
        }
        Equality::Unequal => {
          let match_value = { self.coverage_index(component_gid)? };

          match match_value {
            Some(coverage_index_2) => {
              self.max_component_memory_for_glyph(component_gid, coverage_index_2, stack)?
            }
            None => {
              let Ok(explicit_value) = self.base.base_outline_memory(component_gid);
              explicit_value
            }
          }
        }
      };
      max_memory = max_memory.max(component_memory);
    }

    stack.pop();
    Ok(max_memory)
  }

  pub fn draw(
    &self,
    outline: &Outline,
    buf: &mut [u8],
    size: Size,
    coords: &[F2Dot14],
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<(), DrawError> {
    let mut font_coords = CoordVec::new();
    let Ok(()) = expand_coords(&mut font_coords, self.axis_count, coords);
    let mut stack = GlyphStack::new();
    let pen_2: &mut dyn OutlinePen = pen;
    let mut scalar_cache = ScalarCache::from_store(self.var_store.as_ref())?;
    let Ok(mut scratch) = Scratchpad::new();
    let ctx = VarcSharedContext {
      font_coords: &font_coords,
      size,
      path_style,
      coverage: &self.coverage,
      var_store: self.var_store.as_ref(),
      store_regions: self.var_store.as_ref().zip(self.regions.as_ref()),
    };
    self.draw_glyph(
      GlyphPlacement {
        glyph_id: outline.glyph_id,
        coverage_index: outline.coverage_index,
        current_coords: &font_coords,
        parent_matrix: Affine::IDENTITY,
      },
      &ctx,
      DrawingTarget { buf, pen: pen_2 },
      &mut stack,
      &mut scalar_cache,
      &mut scratch,
    )
  }

  pub fn draw_unscaled(
    &self,
    outline: &Outline,
    buf: &mut [u8],
    coords: &[F2Dot14],
    pen: &mut impl OutlinePen,
  ) -> Result<i32, DrawError> {
    let Ok(size) = Size::unscaled();
    self.draw(outline, buf, size, coords, PathStyle::default(), pen)?;
    Ok({
      let Ok(explicit_value) = self.glyph_metrics.advance_width(outline.glyph_id, coords);
      explicit_value
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Each descent pushes a glyph onto the cycle checked stack capped at GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit028_no_search_in_a_loop",
    expect(
      explicit028_no_search_in_a_loop,
      reason = "Cycle detection scans only the current ancestor path bounded by GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  fn draw_glyph(
    &self,
    GlyphPlacement {
      glyph_id,
      coverage_index,
      current_coords,
      parent_matrix,
    }: GlyphPlacement<'_>,
    ctx: &VarcSharedContext<'a, '_>,
    DrawingTarget { buf, pen }: DrawingTarget<'_>,
    stack: &mut GlyphStack,
    scalar_cache: &mut ScalarCache,
    scratch: &mut Scratchpad,
  ) -> Result<(), DrawError> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(stack.len());

    match Minimum::from(fixed_index >= GLYF_COMPOSITE_RECURSION_LIMIT) {
      Minimum::Reached => {
        return Err(DrawError::RecursionLimitExceeded(glyph_id));
      }
      Minimum::NotReached => {}
    }

    let glyph = self.varc.glyph({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(coverage_index);
      migrated_value
    })?;
    stack.push(glyph_id);
    let coverage = ctx.coverage;
    let store_regions = ctx.store_regions;
    let mut component_coords_buffer = CoordVec::new();
    let mut child_scalar_cache: Option<ScalarCache> = None;

    for component in glyph.components() {
      let component_2 = component?;

      let component_condition_met = self.component_condition_met(
        &component_2,
        current_coords,
        scalar_cache,
        scratch,
        store_regions,
      )?;

      match component_condition_met {
        PatternMatch::Mismatched => continue,
        PatternMatch::Matched => {}
      }

      let component_gid = component_2.gid();
      let flags = component_2.flags();

      let coords_the_same = !({
        let Ok(explicit_value) = flags.contains(VarcFlags::HAVE_AXES);
        explicit_value == console_core_font_reading::Presence::Present
      }) && !({
        let Ok(explicit_value) = flags.contains(VarcFlags::RESET_UNSPECIFIED_AXES);
        explicit_value == console_core_font_reading::Presence::Present
      });

      let component_coords = match Flag::from(coords_the_same) {
        Flag::Set => current_coords,
        Flag::Clear => {
          self.component_coords(
            &component_2,
            current_coords,
            &mut component_coords_buffer,
            scalar_cache,
            scratch,
            ctx,
          )?;
          component_coords_buffer.as_slice()
        }
      };

      let mut transform = *component_2.transform();
      self.apply_transform_variations(
        &component_2,
        current_coords,
        &mut transform,
        scalar_cache,
        scratch,
        store_regions,
      )?;
      let Ok(scale) = ctx.size.linear_scale(self.units_per_em);
      let matrix = parent_matrix
        * ({
          let Ok(explicit_value) = scale_matrix(transform.matrix(), scale);
          explicit_value
        });

      let child =
        match Requirements::from(component_gid != glyph_id && !stack.contains(&component_gid)) {
          Requirements::Met => coverage.get(component_gid),
          Requirements::Unmet => None,
        };

      match (child, Flag::from(coords_the_same)) {
        (Some(coverage_index_2), Flag::Set) => {
          self.draw_glyph(
            GlyphPlacement {
              glyph_id: component_gid,
              coverage_index: coverage_index_2,
              current_coords,
              parent_matrix: matrix,
            },
            ctx,
            DrawingTarget { buf, pen },
            stack,
            scalar_cache,
            scratch,
          )?;
          continue;
        }
        (Some(coverage_index_2), Flag::Clear) => {
          let child_cache = match child_scalar_cache {
            Some(ref mut cache) => {
              cache.values.fill(ScalarCache::INVALID);
              cache
            }
            None => {
              let fresh = ScalarCache::from_store(ctx.var_store)?;
              child_scalar_cache.insert(fresh)
            }
          };

          self.draw_glyph(
            GlyphPlacement {
              glyph_id: component_gid,
              coverage_index: coverage_index_2,
              current_coords: component_coords,
              parent_matrix: matrix,
            },
            ctx,
            DrawingTarget { buf, pen },
            stack,
            child_cache,
            scratch,
          )?;
          continue;
        }
        (None, _) => {}
      }

      let Ok(mut transform_pen) = TransformPen::new(pen, matrix);
      self.draw_base_glyph(
        component_gid,
        component_coords,
        ctx.size,
        ctx.path_style,
        buf,
        &mut transform_pen,
      )?;
    }

    stack.pop();
    Ok(())
  }

  fn draw_base_glyph(
    &self,
    glyph_id: GlyphId,
    coords: &[F2Dot14],
    size: Size,
    path_style: PathStyle,
    buf: &mut [u8],
    pen: &mut impl OutlinePen,
  ) -> Result<(), DrawError> {
    let kind = {
      let Ok(explicit_value) = self.base.base_outline_kind(glyph_id);

      match explicit_value {
        Some(kind) => kind,
        None => {
          return Err(DrawError::GlyphNotFound(glyph_id));
        }
      }
    };
    let Ok(location) = crate::instance::LocationRef::new(coords);
    let Ok(effective) = location.effective_coords();
    crate::outline::OutlineGlyph { kind }.draw_base(
      size,
      effective,
      Some(buf),
      path_style,
      pen,
    )?;
    Ok(())
  }

  fn component_coords(
    &self,
    component: &VarcComponent<'_>,
    current_coords: &[F2Dot14],
    coords: &mut CoordVec,
    scalar_cache: &mut ScalarCache,
    scratch: &mut Scratchpad,
    ctx: &VarcSharedContext<'a, '_>,
  ) -> Result<(), DrawError> {
    let font_coords = ctx.font_coords;
    let store_regions = ctx.store_regions;
    let flags = component.flags();
    let Ok(contains) = flags.contains(VarcFlags::RESET_UNSPECIFIED_AXES);

    match contains {
      console_core_font_reading::Presence::Present => {
        ({
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(font_coords.len());
          let Ok(explicit_value) = expand_coords(coords, fixed_index, font_coords);
          explicit_value
        });
      }
      console_core_font_reading::Presence::Absent => {
        ({
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(current_coords.len());
          let Ok(explicit_value) = expand_coords(coords, fixed_index, current_coords);
          explicit_value
        });
      }
    }

    let Ok(flags_contains) = flags.contains(VarcFlags::HAVE_AXES);

    match Flag::from(flags_contains == console_core_font_reading::Presence::Present) {
      Flag::Clear => return Ok(()),
      Flag::Set => {}
    }

    let axis_indices_index = component
      .axis_indices_index()
      .ok_or(ReadError::MalformedData("Missing axisIndicesIndex"))?;
    let num_axes = self.axis_indices(
      {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(axis_indices_index);
        migrated_value
      },
      &mut scratch.axis_indices,
    )?;

    self.axis_values(component, num_axes, &mut scratch.axis_values)?;

    match component.axis_values_var_index() {
      Some(var_idx) => {
        let (store, regions) = store_regions.ok_or(ReadError::NullOffset)?;
        let Ok(fixed_index) =
          console_core_number_conversion::fixed_index(scratch.axis_indices.len());
        compute_tuple_deltas(
          store,
          regions,
          var_idx,
          current_coords,
          fixed_index,
          scalar_cache,
          &mut scratch.deltas,
        )?;

        for (value, delta) in scratch.axis_values.iter_mut().zip(scratch.deltas.iter()) {
          *value += *delta;
        }
      }
      None => {}
    }

    for (axis_index, value) in scratch
      .axis_indices
      .iter()
      .zip(scratch.axis_values.iter().copied())
    {
      let slot = match coords.font_record_mut(u64::from(*axis_index)) {
        Ok(slot) => slot,
        Err(_out_of_bounds) => {
          return Err(DrawError::Read(ReadError::OutOfBounds));
        }
      };
      #[cfg(feature = "libm")]
      let rounded = libm::roundf(value);
      #[cfg(not(feature = "libm"))]
      let rounded = value.round();
      let Ok(raw) = console_core_number_conversion::toward_zero_i16(f64::from(
        rounded.clamp(f32::from(i16::MIN), f32::from(i16::MAX)),
      ));
      *slot = {
        let Ok(coordinate) = F2Dot14::from_bits(raw);
        coordinate
      };
    }

    Ok(())
  }

  fn axis_indices(&self, nth: u64, out: &mut AxisIndexVec) -> Result<u64, DrawError> {
    let packed = self.varc.axis_indices(nth)?;
    out.clear();

    for value in packed.iter() {
      out.push({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(value);
        migrated_value
      });
    }

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(out.len());

    Ok(fixed_index)
  }

  fn axis_values(
    &self,
    component: &VarcComponent<'_>,
    count: u64,
    out: &mut AxisValueVec,
  ) -> Result<(), DrawError> {
    let packed = match component.axis_values() {
      Some(packed) => packed,
      None => {
        out.clear();
        return Ok(());
      }
    };
    out.clear();

    match UpperBound::from(count > u64::from(u16::MAX)) {
      UpperBound::Above => {
        return Err(DrawError::Read(ReadError::InvalidArrayLen));
      }
      UpperBound::NotAbove => {}
    }

    let Ok(length) = console_core_number_conversion::index(count);
    out.resize(length.min(65_535), 0.0);

    for (slot, value) in out.iter_mut().zip(packed.iter().by_ref().take({
      let Ok(position) = console_core_number_conversion::index(count);
      position
    })) {
      *slot = {
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
          <i64 as ::core::convert::From<i32>>::from(value),
        );
        _converted_number
      };
    }

    Ok(())
  }

  fn apply_transform_variations(
    &self,
    component: &VarcComponent<'_>,
    coords: &[F2Dot14],
    transform: &mut DecomposedTransform,
    scalar_cache: &mut ScalarCache,
    scratch: &mut Scratchpad,
    store_regions: Option<(&MultiItemVariationStore<'a>, &SparseVariationRegionList<'a>)>,
  ) -> Result<(), DrawError> {
    let var_idx = match component.transform_var_index() {
      Some(var_idx) => var_idx,
      None => return Ok(()),
    };

    let flags = component.flags();

    let Ok(field_count) = transform_field_count(flags);

    match Equality::from((field_count) == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let (store, regions) = store_regions.ok_or(ReadError::NullOffset)?;
    compute_tuple_deltas(
      store,
      regions,
      var_idx,
      coords,
      field_count,
      scalar_cache,
      &mut scratch.deltas,
    )?;

    let mut delta_iter = scratch.deltas.iter().copied();

    let Ok(contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_X);

    match contains {
      console_core_font_reading::Presence::Present => {
        let delta = match delta_iter.next() {
          Some(present) => present,
          None => 0.0,
        };
        transform.set_translate_x(transform.translate_x() + delta);
      }
      console_core_font_reading::Presence::Absent => {}
    }

    let Ok(flags_contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_Y);

    match flags_contains {
      console_core_font_reading::Presence::Present => {
        let delta = match delta_iter.next() {
          Some(present) => present,
          None => 0.0,
        };
        transform.set_translate_y(transform.translate_y() + delta);
      }
      console_core_font_reading::Presence::Absent => {}
    }

    let Ok(flags_contains_2) = flags.contains(VarcFlags::HAVE_ROTATION);

    match Equality::from(flags_contains_2 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        let delta = match delta_iter.next() {
          Some(present) => present,
          None => 0.0,
        };
        transform.set_rotation(transform.rotation() + delta / 4096.0);
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_3) = flags.contains(VarcFlags::HAVE_SCALE_X);

    match Equality::from(flags_contains_3 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        let delta = match delta_iter.next() {
          Some(present) => present,
          None => 0.0,
        };
        transform.set_scale_x(transform.scale_x() + delta / 1024.0);
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_4) = flags.contains(VarcFlags::HAVE_SCALE_Y);

    match Equality::from(flags_contains_4 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        let delta = match delta_iter.next() {
          Some(present) => present,
          None => 0.0,
        };
        transform.set_scale_y(transform.scale_y() + delta / 1024.0);
      }
      Equality::Unequal => {}
    }

    const SKEW_OR_CENTER: VarcFlags = {
      let Ok(bits_2) = VarcFlags::HAVE_SKEW_X.bits();
      let Ok(explicit_value) = VarcFlags::from_bits_truncate(
        bits_2
          | ({
            let Ok(explicit_value) = VarcFlags::HAVE_SKEW_Y.bits();
            explicit_value
          })
          | ({
            let Ok(explicit_value) = VarcFlags::HAVE_TCENTER_X.bits();
            explicit_value
          })
          | ({
            let Ok(explicit_value) = VarcFlags::HAVE_TCENTER_Y.bits();
            explicit_value
          }),
      );
      explicit_value
    };
    let Ok(intersects) = flags.intersects(SKEW_OR_CENTER);

    match Equality::from(intersects == console_core_font_reading::Overlap::Intersecting) {
      Equality::Equal => {
        let Ok(flags_contains_5) = flags.contains(VarcFlags::HAVE_SKEW_X);

        match Equality::from(flags_contains_5 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            let delta = match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            };
            transform.set_skew_x(transform.skew_x() + delta / 4096.0);
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_6) = flags.contains(VarcFlags::HAVE_SKEW_Y);

        match Equality::from(flags_contains_6 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            let delta = match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            };
            transform.set_skew_y(transform.skew_y() + delta / 4096.0);
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_7) = flags.contains(VarcFlags::HAVE_TCENTER_X);

        match Equality::from(flags_contains_7 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            let delta = match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            };
            transform.set_center_x(transform.center_x() + delta);
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_8) = flags.contains(VarcFlags::HAVE_TCENTER_Y);

        match Equality::from(flags_contains_8 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            let delta = match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            };
            transform.set_center_y(transform.center_y() + delta);
          }
          Equality::Unequal => {}
        }
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_9) = flags.contains(VarcFlags::HAVE_SCALE_Y);

    match Flag::from(flags_contains_9 == console_core_font_reading::Presence::Present) {
      Flag::Clear => {
        transform.set_scale_y(transform.scale_x());
      }
      Flag::Set => {}
    }

    Ok(())
  }

  fn component_condition_met(
    &self,
    component: &VarcComponent<'_>,
    coords: &[F2Dot14],
    scalar_cache: &mut ScalarCache,
    scratch: &mut Scratchpad,
    store_regions: Option<(&MultiItemVariationStore<'a>, &SparseVariationRegionList<'a>)>,
  ) -> Result<PatternMatch, DrawError> {
    let condition_index = match component.condition_index() {
      Some(condition_index) => condition_index,
      None => return Ok(PatternMatch::Matched),
    };
    let own_condition_list = self.varc.condition_list()?;
    let condition_list = match own_condition_list {
      Some(condition_list) => condition_list,
      None => {
        return Err(DrawError::Read(ReadError::NullOffset));
      }
    };

    let Ok(conditions) = condition_list.conditions();
    let condition = (conditions.get({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(condition_index);
      migrated_value
    }))?;
    let (store, regions) = store_regions.ok_or(ReadError::NullOffset)?;
    Self::eval_condition(condition, coords, store, regions, scalar_cache, scratch)
  }

  fn eval_condition(
    condition: Condition<'a>,
    coords: &[F2Dot14],
    var_store: &MultiItemVariationStore<'a>,
    regions: &SparseVariationRegionList<'a>,
    scalar_cache: &mut ScalarCache,
    scratch: &mut Scratchpad,
  ) -> Result<PatternMatch, DrawError> {
    const MAX_CONDITION_STEPS: u32 = 65_536;
    const MAX_PENDING: u64 = 64;
    let mut pending = Vec::new();
    pending.push(ConditionStep::Evaluate(condition));
    let mut outcome = PatternMatch::Matched;

    for _step in 0..MAX_CONDITION_STEPS {
      let Ok(depth) = console_core_number_conversion::fixed_index(pending.len());

      match UpperBound::from(depth > MAX_PENDING) {
        UpperBound::Above => {
          return Err(
            <crate::outline::error::DrawError as ::core::convert::From<
              ::console_core_font_reading::ReadError,
            >>::from(ReadError::MalformedData(
              "VARC condition nesting limit exceeded",
            )),
          );
        }
        UpperBound::NotAbove => {}
      }

      let step = match pending.pop() {
        Some(next) => next,
        None => return Ok(outcome),
      };

      match step {
        ConditionStep::Negate => {
          outcome = PatternMatch::from(outcome == PatternMatch::Mismatched)
        }
        ConditionStep::Next {
          children,
          index,
          proceed_on,
        } => match Equality::from(outcome == proceed_on) {
          Equality::Equal => {
            ConditionStep::next_child(&mut pending, children, index, proceed_on)?
          }
          Equality::Unequal => {}
        },
        ConditionStep::Evaluate(test) => match test {
          Condition::Format1AxisRange(range) => {
            let Ok(axis) = range.axis_index();
            let coord = match coords.font_record(axis) {
              Ok(value) => *value,
              Err(_missing_axis) => F2Dot14::ZERO,
            };
            let Ok(min) = range.filter_range_min_value();
            let Ok(max) = range.filter_range_max_value();
            outcome = PatternMatch::from((min..=max).contains(&coord));
          }
          Condition::Format2VariableValue(variable) => {
            let Ok(initial) = variable.default_value();
            let Ok(slot) = variable.var_index();
            compute_tuple_deltas(
              var_store,
              regions,
              slot,
              coords,
              1,
              scalar_cache,
              &mut scratch.deltas,
            )?;
            let delta = match scratch.deltas.first() {
              Some(value) => *value,
              None => 0.0,
            };
            outcome = PatternMatch::from(f32::from(initial) + delta > 0.0);
          }
          Condition::Format3And(all) => {
            let Ok(children) = all.conditions();
            outcome = PatternMatch::Matched;
            ConditionStep::next_child(&mut pending, children, 0, outcome)?;
          }
          Condition::Format4Or(any) => {
            let Ok(children) = any.conditions();
            outcome = PatternMatch::Mismatched;
            ConditionStep::next_child(&mut pending, children, 0, outcome)?;
          }
          Condition::Format5Negate(negation) => {
            let child = negation.condition()?;
            pending.push(ConditionStep::Negate);
            pending.push(ConditionStep::Evaluate(child));
          }
        },
      }
    }

    Err(
      <crate::outline::error::DrawError as ::core::convert::From<
        ::console_core_font_reading::ReadError,
      >>::from(ReadError::MalformedData(
        "VARC condition evaluation limit exceeded",
      )),
    )
  }
}

struct ScalarCache {
  values: ScalarCacheVec,
}

impl ScalarCache {
  const INVALID: f32 = 2.0;

  fn from_store(store: Option<&MultiItemVariationStore<'_>>) -> Result<Self, DrawError> {
    let count = match store {
      Some(variations) => {
        let regions = variations.region_list()?;
        let Ok(total) = regions.region_count();
        total
      }
      None => 0,
    };
    let Ok(capacity) = console_core_number_conversion::fitted::<_, u64>(count);
    let Ok(cache) = Self::new(capacity);
    Ok(cache)
  }

  #[must_use]
  fn new(count: u64) -> Result<Self, Never> {
    let Ok(length) = console_core_number_conversion::index(count);
    Ok(Self {
      values: alloc::vec![Self::INVALID;length.min(65_535)],
    })
  }

  #[must_use]
  fn get(&self, index: u64) -> Result<f32, Never> {
    Ok(
      match (self.values.get({
        let Ok(position) = console_core_number_conversion::index(index);
        position
      }))
      .copied()
      {
        Some(present) => present,
        None => Self::INVALID,
      },
    )
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "The cache stores a dimensionless region contribution for a variation location"
    )
  )]
  fn set(&mut self, index: u64, value: f32) -> Result<(), Never> {
    let slot = match self.values.font_record_mut(index) {
      Ok(entry) => entry,
      Err(_outside_cache) => return Ok(()),
    };
    *slot = value;
    Ok(())
  }
}

fn expand_coords(out: &mut CoordVec, axis_count: u64, coords: &[F2Dot14]) -> Result<(), Never> {
  out.clear();
  let Ok(length) = console_core_number_conversion::index(axis_count);
  out.resize(length.min(65_535), F2Dot14::ZERO);

  for (slot, value) in out.iter_mut().zip(coords.iter().copied()) {
    *slot = value;
  }

  Ok(())
}

fn compute_tuple_deltas(
  store: &MultiItemVariationStore,
  regions: &SparseVariationRegionList,
  var_idx: u32,
  coords: &[F2Dot14],
  tuple_len: u64,
  cache: &mut ScalarCache,
  out: &mut DeltaVec,
) -> Result<(), ReadError> {
  out.clear();

  match UpperBound::from(tuple_len > u64::from(u16::MAX)) {
    UpperBound::Above => return Err(ReadError::InvalidArrayLen),
    UpperBound::NotAbove => {}
  }

  let Ok(length) = console_core_number_conversion::index(tuple_len);
  out.resize(length.min(65_535), 0.0);

  match crate::explicit_answers::Alternatives::from(
    tuple_len == 0 || var_idx == NO_VARIATION_INDEX,
  ) {
    crate::explicit_answers::Alternatives::Any => return Ok(()),
    crate::explicit_answers::Alternatives::None => {}
  }

  let Ok(outer) =
    console_core_number_conversion::wrapped::<_, u64>(u32::wrapping_shr(var_idx, 16_u32));
  let inner = {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(var_idx & 0xFFFF);
    migrated_value
  };
  let Ok(variation_data) = store.variation_data();
  let data = (variation_data.get(outer)).map_err(|_| {
    ReadError::InvalidCollectionIndex({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(outer);
      migrated_value
    })
  })?;
  let Ok(region_indices) = data.region_indices();
  let delta_set = data.delta_set(inner)?;
  let mut deltas = delta_set.fetcher();
  let Ok(regions_2) = regions.regions();
  let out_slice = out.as_mut_slice();

  let mut skip = 0;

  for region_index in region_indices.iter() {
    let Ok(region_idx) = console_core_number_conversion::wrapped::<_, u64>({
      let Ok(value) = region_index.get();
      value
    });
    let Ok(mut scalar) = cache.get(region_idx);

    match Minimum::from(scalar >= 2.0) {
      Minimum::Reached => {
        let region = (regions_2.get(region_idx))?;
        scalar = region.compute_scalar_f32(coords);
        let Ok(()) = cache.set(region_idx, scalar);
      }
      Minimum::NotReached => {}
    }

    match crate::explicit_answers::PatternMatch::from(::core::matches!(
      f32::classify(scalar),
      ::core::num::FpCategory::Zero
    )) {
      crate::explicit_answers::PatternMatch::Matched => {
        {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(out_slice.len());
          let amount = fixed_index;
          skip = (::core::num::Wrapping(skip) + ::core::num::Wrapping(amount)).0;
        };
      }
      crate::explicit_answers::PatternMatch::Mismatched => {
        match skip {
          0 => {}
          _ => {
            deltas.skip(skip)?;
            skip = 0;
          }
        }

        deltas.add_to_f32_scaled(out_slice, scalar)?;
      }
    }
  }

  Ok(())
}

#[inline(always)]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The scalar is a ratio applied to both translation coefficients"
  )
)]
fn scale_matrix(mut m: Affine, s: f32) -> Result<Affine, Never> {
  m.dx *= s;
  m.dy *= s;

  Ok(m)
}

struct TransformPen<'a, P: OutlinePen + ?Sized> {
  pen: &'a mut P,
  matrix: Affine,
}

impl<'a, P: OutlinePen + ?Sized> TransformPen<'a, P> {
  fn new(pen: &'a mut P, matrix: Affine) -> Result<Self, Never> {
    Ok(Self { pen, matrix })
  }

  #[inline(always)]
  #[must_use]
  fn transform(
    &self,
    console_core_font_reading::types::Point { x, y }: console_core_font_reading::types::Point<
      f32,
    >,
  ) -> Result<(f32, f32), Never> {
    let Ok(value) = self.matrix.transform(x, y);

    Ok(value)
  }
}

impl<P: OutlinePen + ?Sized> OutlinePen for TransformPen<'_, P> {
  fn move_to(&mut self, x: f32, y: f32) {
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(console_core_font_reading::types::Point { x, y });
      explicit_value
    };
    self.pen.move_to(x_2, y_2);
  }

  fn line_to(&mut self, x: f32, y: f32) {
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(console_core_font_reading::types::Point { x, y });
      explicit_value
    };
    self.pen.line_to(x_2, y_2);
  }

  fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
    let (cx0_2, cy0_2) = {
      let Ok(explicit_value) =
        self.transform(console_core_font_reading::types::Point { x: cx0, y: cy0 });
      explicit_value
    };
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(console_core_font_reading::types::Point { x, y });
      explicit_value
    };
    self.pen.quad_to(cx0_2, cy0_2, x_2, y_2);
  }

  fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
    let (cx0_2, cy0_2) = {
      let Ok(explicit_value) =
        self.transform(console_core_font_reading::types::Point { x: cx0, y: cy0 });
      explicit_value
    };
    let (cx1_2, cy1_2) = {
      let Ok(explicit_value) =
        self.transform(console_core_font_reading::types::Point { x: cx1, y: cy1 });
      explicit_value
    };
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(console_core_font_reading::types::Point { x, y });
      explicit_value
    };
    self.pen.curve_to(cx0_2, cy0_2, cx1_2, cy1_2, x_2, y_2);
  }

  fn close(&mut self) {
    self.pen.close();
  }
}

fn transform_field_count(flags: VarcFlags) -> Result<u64, Never> {
  let Ok(have_translate_x_bits) = VarcFlags::HAVE_TRANSLATE_X.bits();
  let Ok(have_translate_y_bits) = VarcFlags::HAVE_TRANSLATE_Y.bits();
  let Ok(have_rotation_bits) = VarcFlags::HAVE_ROTATION.bits();
  let Ok(have_scale_x_bits) = VarcFlags::HAVE_SCALE_X.bits();
  let Ok(have_scale_y_bits) = VarcFlags::HAVE_SCALE_Y.bits();
  let Ok(have_skew_x_bits) = VarcFlags::HAVE_SKEW_X.bits();
  let Ok(have_skew_y_bits) = VarcFlags::HAVE_SKEW_Y.bits();
  let Ok(have_tcenter_x_bits) = VarcFlags::HAVE_TCENTER_X.bits();
  let Ok(have_tcenter_y_bits) = VarcFlags::HAVE_TCENTER_Y.bits();
  let Ok(transform_mask) = VarcFlags::from_bits_truncate(
    have_translate_x_bits
      | have_translate_y_bits
      | have_rotation_bits
      | have_scale_x_bits
      | have_scale_y_bits
      | have_skew_x_bits
      | have_skew_y_bits
      | have_tcenter_x_bits
      | have_tcenter_y_bits,
  );
  let field_count = {
    let Ok(flags_bits) = flags.bits();
    let Ok(transform_mask_bits) = transform_mask.bits();
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
      (flags_bits & transform_mask_bits).count_ones(),
    );
    migrated_value
  };
  Ok(field_count)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::outline::pen::PathElement;
  use console_core_font_reading::{FontRef, TableProvider};

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "This test constructor converts a normalized fraction to a fixed point coordinate"
    )
  )]
  fn coord(value: f32) -> Result<F2Dot14, Never> {
    let Ok(value_2) = F2Dot14::from_f32(value);

    Ok(value_2)
  }

  fn assert_close(
    AssertCloseArguments { actual, expected }: AssertCloseArguments,
  ) -> Result<(), Never> {
    let diff = (actual - expected).abs();
    assert!(
      diff <= 1e-6,
      "expected {expected}, got {actual}, diff {diff}"
    );

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "The test compares corresponding matrix coefficients with a common numerical tolerance"
    )
  )]
  struct AssertCloseArguments {
    actual: f32,
    expected: f32,
  }

  #[must_use]
  fn path_head_signature(path: &[PathElement], n: u64) -> Result<Vec<String>, Never> {
    Ok(
      path
        .iter()
        .take({
          let Ok(position) = console_core_number_conversion::index(n);
          position
        })
        .map(|el| match *el {
          PathElement::MoveTo { x, y } => format!("M{:.2},{:.2}", x, y),
          PathElement::LineTo { x, y } => format!("L{:.2},{:.2}", x, y),
          PathElement::QuadTo { cx0, cy0, x, y } => {
            format!("Q{:.2},{:.2} {:.2},{:.2}", cx0, cy0, x, y)
          }
          PathElement::CurveTo {
            cx0,
            cy0,
            cx1,
            cy1,
            x,
            y,
          } => format!(
            "C{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}",
            cx0, cy0, cx1, cy1, x, y
          ),
          PathElement::Close => "Z".to_string(),
        })
        .collect(),
    )
  }

  fn condition_result(bytes: &[u8]) -> Result<PatternMatch, DrawError> {
    use console_core_font_reading::{FontData, FontRead};
    let Ok(data) = FontData::new(bytes);
    let condition = Condition::read(data)?;
    let Ok(mut scratch) = Scratchpad::new();
    let mut cache = ScalarCache::from_store(None)?;
    Outlines::eval_condition(
      condition,
      &[],
      &MultiItemVariationStore::default(),
      &SparseVariationRegionList::default(),
      &mut cache,
      &mut scratch,
    )
  }

  #[test]
  fn logical_conditions_stop_before_an_invalid_second_offset() -> Result<(), DrawError> {
    let disjunction = condition_result(&[0, 4, 2, 0, 0, 9, 0, 1, 0, 0, 3, 0])?;
    assert_eq!(disjunction, PatternMatch::Matched);
    let conjunction = condition_result(&[0, 3, 2, 0, 0, 9, 0, 1, 0, 0, 4, 0])?;
    assert_eq!(conjunction, PatternMatch::Mismatched);
    let negated = condition_result(&[0, 5, 0, 0, 5, 0, 3, 0])?;
    assert_eq!(negated, PatternMatch::Mismatched);
    Ok(())
  }

  #[test]
  fn nested_negations_have_a_depth_limit() {
    let mut bytes = Vec::new();

    for _level in 0..100 {
      bytes.extend_from_slice(&[0, 5, 0, 0, 5]);
    }

    bytes.extend_from_slice(&[0, 3, 0]);
    assert!(matches!(
      condition_result(&bytes),
      Err(DrawError::Read(ReadError::MalformedData(
        "VARC condition nesting limit exceeded"
      )))
    ));
  }

  #[test]
  fn absent_variation_store_needs_no_cache_entries() -> Result<(), DrawError> {
    let cache = super::ScalarCache::from_store(None)?;
    assert!(cache.values.is_empty());
    assert_eq!(cache.get(0), Ok(super::ScalarCache::INVALID));
    Ok(())
  }

  #[test]
  fn expand_coords_pads_and_truncates() {
    let mut out = CoordVec::new();
    let Ok(()) = expand_coords(
      &mut out,
      4,
      &[
        ({
          let Ok(explicit_value) = coord(0.25);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = coord(-0.5);
          explicit_value
        }),
      ],
    );
    assert_eq!(
      out.as_slice(),
      &[
        ({
          let Ok(explicit_value) = coord(0.25);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = coord(-0.5);
          explicit_value
        }),
        F2Dot14::ZERO,
        F2Dot14::ZERO
      ]
    );

    let Ok(()) = expand_coords(
      &mut out,
      1,
      &[
        ({
          let Ok(explicit_value) = coord(0.25);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = coord(-0.5);
          explicit_value
        }),
      ],
    );
    assert_eq!(
      out.as_slice(),
      &[({
        let Ok(explicit_value) = coord(0.25);
        explicit_value
      })]
    );
  }

  #[test]
  fn scale_matrix_only_scales_translation() {
    let Ok(matrix) = Matrix::from_elements([1.0, 2.0, 3.0, 4.0, 5.0, -6.0]);
    assert_eq!(
      ({
        let Ok(value) = ({
          let Ok(explicit_value) = scale_matrix(matrix, 10.0);
          explicit_value
        })
        .elements();
        value
      }),
      [1.0, 2.0, 3.0, 4.0, 50.0, -60.0]
    );
  }

  #[test]
  fn compute_tuple_deltas_no_variation_index_is_noop_after_resize()
  -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let varc = font.varc()?;
    let multi_var_store = varc.multi_var_store()?;
    let store = multi_var_store.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let regions = store.region_list()?;
    let Ok(mut cache) = ScalarCache::new({
      let Ok(region_count) = regions.region_count();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(region_count);
      migrated_value
    });
    let mut out = DeltaVec::new();
    out.push(42.0);

    compute_tuple_deltas(
      &store,
      &regions,
      NO_VARIATION_INDEX,
      &[({
        let Ok(explicit_value) = coord(0.0);
        explicit_value
      })],
      3,
      &mut cache,
      &mut out,
    )?;
    assert_eq!(out.as_slice(), &[0.0, 0.0, 0.0]);

    compute_tuple_deltas(
      &store,
      &regions,
      NO_VARIATION_INDEX,
      &[({
        let Ok(explicit_value) = coord(0.0);
        explicit_value
      })],
      0,
      &mut cache,
      &mut out,
    )?;
    assert!(out.is_empty());
    Ok(())
  }

  #[test]
  fn compute_tuple_deltas_invalid_outer_index_errors()
  -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let varc = font.varc()?;
    let multi_var_store = varc.multi_var_store()?;
    let store = multi_var_store.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let regions = store.region_list()?;
    let Ok(mut cache) = ScalarCache::new({
      let Ok(region_count) = regions.region_count();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(region_count);
      migrated_value
    });
    let mut out = DeltaVec::new();

    let err = compute_tuple_deltas(&store, &regions, 0xFFFF_0000, &[], 1, &mut cache, &mut out)
      .unwrap_err();
    assert!(matches!(err, ReadError::InvalidCollectionIndex(_)));
    Ok(())
  }

  #[test]

  fn compute_tuple_deltas_matches_manual_decode()
  -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let varc = font.varc()?;
    let multi_var_store = varc.multi_var_store()?;
    let store = multi_var_store.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let regions = store.region_list()?;

    let Ok(coord_2) = coord(0.5);
    let coords = [(coord_2); 8];

    let mut tried = 0u64;

    let Ok(array) = store.variation_data();
    let Ok(items) = array.iter();
    let Ok(total) = regions.region_count();

    for (outer, data) in items.enumerate() {
      let data_2 = data?;
      let Ok(region_indices) = data_2.region_indices();
      let Ok(region_count) = console_core_number_conversion::fixed_index(region_indices.len());

      match region_count {
        0 => continue,
        _ => {}
      }

      let delta_sets = data_2.delta_sets()?;
      let Ok(count) = delta_sets.count();
      let Ok(delta_set_count) = console_core_number_conversion::wrapped::<_, u64>(count);

      'over_inner_2: for inner in 0..delta_set_count.min(3) {
        let delta_set = data_2.delta_set(inner)?;
        let decoded = delta_set.iter().collect::<Vec<_>>();

        let Ok(length) = console_core_number_conversion::fixed_index(decoded.len());
        let tuple_len = match (
          length.checked_rem(region_count),
          length.checked_div(region_count),
        ) {
          (Some(0), Some(n @ 1..)) => n,
          _ => continue 'over_inner_2,
        };

        let Ok(outer_u32) = console_core_number_conversion::wrapped::<_, u32>(outer);
        let Ok(inner_u32) = console_core_number_conversion::wrapped::<_, u32>(inner);
        let var_idx = u32::wrapping_shl(outer_u32, 16_u32) | inner_u32;

        let Ok(mut cache) = ScalarCache::new(u64::from(total));
        let mut actual = DeltaVec::new();
        compute_tuple_deltas(
          &store,
          &regions,
          var_idx,
          &coords,
          tuple_len,
          &mut cache,
          &mut actual,
        )?;
        let first = actual.as_slice().to_vec();

        compute_tuple_deltas(
          &store,
          &regions,
          var_idx,
          &coords,
          tuple_len,
          &mut cache,
          &mut actual,
        )?;
        assert_eq!(actual.as_slice(), first.as_slice());

        check_decoded_tuple(&data_2, &regions, &coords, &decoded, tuple_len, &actual)?;

        tried = tried.wrapping_add(1);
      }
    }

    assert!(tried > 0, "expected at least one tuple to be exercised");
    Ok(())
  }

  fn apply_transform_variations_reference(
    component: &VarcComponent<'_>,
    coords: &[F2Dot14],
    transform: &mut DecomposedTransform,
    var_store: Option<&MultiItemVariationStore<'_>>,
    regions: Option<&SparseVariationRegionList<'_>>,
    scalar_cache: &mut ScalarCache,
    deltas: &mut DeltaVec,
  ) -> Result<(), DrawError> {
    let var_idx = match component.transform_var_index() {
      Some(var_idx) => var_idx,
      None => return Ok(()),
    };
    let flags = component.flags();
    let mut field_count = 0_u64;

    for field in [
      VarcFlags::HAVE_TRANSLATE_X,
      VarcFlags::HAVE_TRANSLATE_Y,
      VarcFlags::HAVE_ROTATION,
      VarcFlags::HAVE_SCALE_X,
      VarcFlags::HAVE_SCALE_Y,
      VarcFlags::HAVE_SKEW_X,
      VarcFlags::HAVE_SKEW_Y,
      VarcFlags::HAVE_TCENTER_X,
      VarcFlags::HAVE_TCENTER_Y,
    ] {
      let Ok(present) = flags.contains(field);

      match present {
        console_core_font_reading::Presence::Present => field_count = field_count.wrapping_add(1),
        console_core_font_reading::Presence::Absent => {}
      }
    }

    match Equality::from((field_count) == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let store = var_store.ok_or(ReadError::NullOffset)?;
    let regions_2 = regions.ok_or(ReadError::NullOffset)?;
    compute_tuple_deltas(
      store,
      regions_2,
      var_idx,
      coords,
      field_count,
      scalar_cache,
      deltas,
    )?;

    let mut delta_iter = deltas.iter().copied();
    let Ok(contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_X);

    match contains {
      console_core_font_reading::Presence::Present => {
        transform.set_translate_x(
          transform.translate_x()
            + match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            },
        );
      }
      console_core_font_reading::Presence::Absent => {}
    }

    let Ok(flags_contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_Y);

    match flags_contains {
      console_core_font_reading::Presence::Present => {
        transform.set_translate_y(
          transform.translate_y()
            + match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            },
        );
      }
      console_core_font_reading::Presence::Absent => {}
    }

    let Ok(flags_contains_2) = flags.contains(VarcFlags::HAVE_ROTATION);

    match Equality::from(flags_contains_2 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        transform.set_rotation(
          transform.rotation()
            + (match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            }) / 4096.0,
        );
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_3) = flags.contains(VarcFlags::HAVE_SCALE_X);

    match Equality::from(flags_contains_3 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        transform.set_scale_x(
          transform.scale_x()
            + (match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            }) / 1024.0,
        );
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_4) = flags.contains(VarcFlags::HAVE_SCALE_Y);

    match Equality::from(flags_contains_4 == console_core_font_reading::Presence::Present) {
      Equality::Equal => {
        transform.set_scale_y(
          transform.scale_y()
            + (match delta_iter.next() {
              Some(present) => present,
              None => 0.0,
            }) / 1024.0,
        );
      }
      Equality::Unequal => {}
    }

    let skew_or_center = VarcFlags::HAVE_SKEW_X
      | VarcFlags::HAVE_SKEW_Y
      | VarcFlags::HAVE_TCENTER_X
      | VarcFlags::HAVE_TCENTER_Y;
    let Ok(intersects) = flags.intersects(skew_or_center);

    match Equality::from(intersects == console_core_font_reading::Overlap::Intersecting) {
      Equality::Equal => {
        let Ok(flags_contains_5) = flags.contains(VarcFlags::HAVE_SKEW_X);

        match Equality::from(flags_contains_5 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            transform.set_skew_x(
              transform.skew_x()
                + (match delta_iter.next() {
                  Some(present) => present,
                  None => 0.0,
                }) / 4096.0,
            );
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_6) = flags.contains(VarcFlags::HAVE_SKEW_Y);

        match Equality::from(flags_contains_6 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            transform.set_skew_y(
              transform.skew_y()
                + (match delta_iter.next() {
                  Some(present) => present,
                  None => 0.0,
                }) / 4096.0,
            );
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_7) = flags.contains(VarcFlags::HAVE_TCENTER_X);

        match Equality::from(flags_contains_7 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            transform.set_center_x(
              transform.center_x()
                + match delta_iter.next() {
                  Some(present) => present,
                  None => 0.0,
                },
            );
          }
          Equality::Unequal => {}
        }

        let Ok(flags_contains_8) = flags.contains(VarcFlags::HAVE_TCENTER_Y);

        match Equality::from(flags_contains_8 == console_core_font_reading::Presence::Present) {
          Equality::Equal => {
            transform.set_center_y(
              transform.center_y()
                + match delta_iter.next() {
                  Some(present) => present,
                  None => 0.0,
                },
            );
          }
          Equality::Unequal => {}
        }
      }
      Equality::Unequal => {}
    }

    let Ok(flags_contains_9) = flags.contains(VarcFlags::HAVE_SCALE_Y);

    match Flag::from(flags_contains_9 == console_core_font_reading::Presence::Present) {
      Flag::Clear => {
        transform.set_scale_y(transform.scale_x());
      }
      Flag::Set => {}
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The reference vector mirrors the tuple length in the embedded VARC fixture"
    )
  )]
  fn check_decoded_tuple(
    data: &console_core_font_reading::tables::varc::MultiItemVariationData,
    regions: &SparseVariationRegionList,
    coords: &[F2Dot14],
    decoded: &[i32],
    tuple_len: u64,
    actual: &[f32],
  ) -> Result<(), ReadError> {
    let Ok(width) = console_core_number_conversion::index(tuple_len);
    let mut remaining = decoded;
    let mut expected = vec![0.0f32; width];
    let Ok(region_list) = regions.regions();
    let Ok(data_region_indices) = data.region_indices();

    for region_idx in data_region_indices {
      let (values, rest) = remaining
        .split_at_checked(width)
        .ok_or(ReadError::OutOfBounds)?;
      remaining = rest;
      let region = region_list.get({
        let Ok(region_idx_value) = region_idx.get();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(region_idx_value);
        migrated_value
      })?;
      let scalar = region.compute_scalar_f32(coords);

      match crate::explicit_answers::PatternMatch::from(::core::matches!(
        f32::classify(scalar),
        ::core::num::FpCategory::Zero
      )) {
        crate::explicit_answers::PatternMatch::Matched => continue,
        crate::explicit_answers::PatternMatch::Mismatched => {}
      }

      for (slot, value) in expected.iter_mut().zip(values) {
        let Ok(delta) = console_core_number_conversion::nearest_f32_from_i64(i64::from(*value));
        *slot += delta * scalar;
      }
    }

    assert_eq!(
      match console_core_number_conversion::fixed_index(actual.len()) {
        Ok(length_2) => length_2,
      },
      match console_core_number_conversion::fixed_index(expected.len()) {
        Ok(length_3) => length_3,
      }
    );

    for (a, e) in actual.iter().zip(expected.iter()) {
      let Ok(()) = assert_close(self::AssertCloseArguments {
        actual: *a,
        expected: *e,
      });
    }

    Ok(())
  }

  fn compare_transforms(
    transform_new: &DecomposedTransform,
    transform_ref: &DecomposedTransform,
  ) -> Result<(), Never> {
    for (actual, expected) in [
      (transform_new.translate_x(), transform_ref.translate_x()),
      (transform_new.translate_y(), transform_ref.translate_y()),
      (transform_new.rotation(), transform_ref.rotation()),
      (transform_new.scale_x(), transform_ref.scale_x()),
      (transform_new.scale_y(), transform_ref.scale_y()),
      (transform_new.skew_x(), transform_ref.skew_x()),
      (transform_new.skew_y(), transform_ref.skew_y()),
      (transform_new.center_x(), transform_ref.center_x()),
      (transform_new.center_y(), transform_ref.center_y()),
    ] {
      let Ok(()) = assert_close(self::AssertCloseArguments { actual, expected });
    }

    Ok(())
  }

  fn sample_coords(count: u64) -> Result<CoordVec, Never> {
    let mut coords = CoordVec::new();

    let Ok(axis_count) = console_core_number_conversion::index(count);
    coords.resize(axis_count.min(65_535), F2Dot14::ZERO);

    let variations = [0.5, -0.5, 0.25, -0.25].map(|value| {
      let Ok(coordinate) = coord(value);
      coordinate
    });

    let [first, second, third, fourth] = variations;

    for (index, slot) in coords.iter_mut().enumerate() {
      *slot = match index.wrapping_rem(4) {
        0 => first,
        1 => second,
        2 => third,
        _ => fourth,
      };
    }

    Ok(coords)
  }

  #[test]
  fn apply_transform_variations_matches_reference_path()
  -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let Ok(outlines_value) = Outlines::new(&font);
    let outlines = outlines_value.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let coverage = outlines.varc.coverage()?;
    let var_store = outlines.varc.multi_var_store()?;
    let regions = var_store.as_ref().map(|s| s.region_list()).transpose()?;
    let region_count = match &regions {
      Some(region_list) => {
        let Ok(count) = region_list.region_count();
        u64::from(count)
      }
      None => 0,
    };

    let Ok(coords) = sample_coords(outlines.axis_count);
    let mut tested = 0u64;

    for gid16 in coverage.iter() {
      let gid = GlyphId::from(gid16);
      let index = coverage
        .get(gid)
        .ok_or(ReadError::MalformedData("missing fixture entry"))?;
      let Ok(coverage_index) = console_core_number_conversion::wrapped::<_, u64>(index);
      let glyph = outlines.varc.glyph(coverage_index)?;

      'over_component_2: for component in glyph.components() {
        let component_2 = component?;

        match crate::explicit_answers::Presence::from(component_2.transform_var_index().is_some())
        {
          crate::explicit_answers::Presence::Absent => continue 'over_component_2,
          crate::explicit_answers::Presence::Present => {}
        }

        let mut transform_new = *component_2.transform();
        let mut transform_ref = *component_2.transform();
        let Ok(mut cache_new) = ScalarCache::new(region_count);
        let Ok(mut cache_ref) = ScalarCache::new(region_count);
        let mut deltas_ref = DeltaVec::new();
        let Ok(mut scratch) = Scratchpad::new();
        let store_regions = var_store.as_ref().zip(regions.as_ref());

        outlines.apply_transform_variations(
          &component_2,
          &coords,
          &mut transform_new,
          &mut cache_new,
          &mut scratch,
          store_regions,
        )?;
        apply_transform_variations_reference(
          &component_2,
          &coords,
          &mut transform_ref,
          var_store.as_ref(),
          regions.as_ref(),
          &mut cache_ref,
          &mut deltas_ref,
        )?;

        let Ok(()) = compare_transforms(&transform_new, &transform_ref);
        tested = tested.wrapping_add(1);

        match Minimum::from(tested >= 32) {
          Minimum::Reached => break 'over_component_2,
          Minimum::NotReached => {}
        }
      }

      match Minimum::from(tested >= 32) {
        Minimum::Reached => break,
        Minimum::NotReached => {}
      }
    }

    assert!(tested > 0, "expected at least one transformed component");
    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The path snapshot uses the exact scratch requirement for one glyph in the embedded VARC fixture"
    )
  )]
  fn draw_varc_6868_freetype_path_head_snapshot() -> Result<(), crate::outline::error::DrawError>
  {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let cmap = font.cmap()?;
    let gid = cmap.map_codepoint(0x6868_u32).ok_or(
      console_core_font_reading::ReadError::MalformedData("missing glyph fixture data"),
    )?;
    let outlines_outline = outlines.outline(gid)?;
    let outline = outlines_outline.ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let mut memory = vec![
      0u8;
      {
        let Ok(length) = outline.required_buffer_size();
        let Ok(size) = console_core_number_conversion::index(length);
        size
      }
    ];
    let mut pen = Vec::<PathElement>::new();
    outlines.draw(
      &outline,
      &mut memory,
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      &[],
      PathStyle::FreeType,
      &mut pen,
    )?;

    let Ok(head) = path_head_signature(&pen, 8);
    assert_eq!(
      head,
      vec![
        "M454.56,574.77".to_string(),
        "Q477.58,585.56 499.80,598.25".to_string(),
        "Q522.02,610.95 543.36,625.16".to_string(),
        "Q564.71,639.37 584.54,655.19".to_string(),
        "Q604.38,671.02 623.03,688.41".to_string(),
        "Q641.67,705.80 658.41,724.46".to_string(),
        "Q675.14,743.12 689.79,763.21".to_string(),
        "Q704.43,783.31 717.03,804.56".to_string(),
      ]
    );
    Ok(())
  }
}
