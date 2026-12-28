//! Support for rendering variable composite glyphs from the VARC table.

use crate::explicit_answers::{Flag, Membership, Minimum, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_font_reading::types::Point;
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

pub(crate) struct VarcDraw<'a> {
  pub(crate) outline: &'a Outline,
  pub(crate) buf: &'a mut [u8],
  pub(crate) size: Size,
  pub(crate) coords: &'a [F2Dot14],
  pub(crate) path_style: PathStyle,
  pub(crate) pen: &'a mut dyn OutlinePen,
}

struct VarcDrawState<'a> {
  stack: &'a mut GlyphStack,
  scalar_cache: &'a mut ScalarCache,
  scratch: &'a mut Scratchpad,
}

struct BaseGlyphDraw<'a> {
  glyph_id: GlyphId,
  coords: &'a [F2Dot14],
  size: Size,
  path_style: PathStyle,
}

struct ComponentCoordWrite<'a> {
  current_coords: &'a [F2Dot14],
  coords: &'a mut CoordVec,
}

struct ComponentDraw<'a, 'b> {
  component: &'a VarcComponent<'b>,
  glyph_id: GlyphId,
  current_coords: &'a [F2Dot14],
  parent_matrix: Affine,
  coverage: &'a console_core_font_reading::tables::layout::CoverageTable<'b>,
  store_regions: Option<(
    &'a MultiItemVariationStore<'b>,
    &'a SparseVariationRegionList<'b>,
  )>,
}

struct ComponentBuffers<'a> {
  coords: &'a mut CoordVec,
  child_scalar_cache: &'a mut Option<ScalarCache>,
}

struct ComponentDrawEnv<'a, 'b, 'c> {
  ctx: &'a VarcSharedContext<'b, 'c>,
  target: DrawingTarget<'a>,
  state: VarcDrawState<'a>,
  buffers: ComponentBuffers<'a>,
}

struct TransformVariation<'a, 'b> {
  component: &'a VarcComponent<'b>,
  coords: &'a [F2Dot14],
  transform: &'a mut DecomposedTransform,
  store_regions: Option<(
    &'a MultiItemVariationStore<'b>,
    &'a SparseVariationRegionList<'b>,
  )>,
}

struct ConditionEval<'a> {
  scalar_cache: &'a mut ScalarCache,
  scratch: &'a mut Scratchpad,
}

struct TupleDeltas<'a, 'b> {
  store: &'a MultiItemVariationStore<'b>,
  regions: &'a SparseVariationRegionList<'b>,
  var_idx: u32,
  coords: &'a [F2Dot14],
  tuple_len: u64,
}

struct ResolvedComponent<'a> {
  component_gid: GlyphId,
  component_coords: &'a [F2Dot14],
  coords_the_same: Flag,
  matrix: Affine,
  child: Option<u16>,
}

struct ResolvedCoords<'a, 'b> {
  component: &'a VarcComponent<'b>,
  current_coords: &'a [F2Dot14],
  coords_the_same: Flag,
  coords: &'a mut CoordVec,
  eval: ConditionEval<'a>,
  ctx: &'a VarcSharedContext<'b, 'a>,
}

struct ComponentMatrix<'a, 'b> {
  component: &'a VarcComponent<'b>,
  current_coords: &'a [F2Dot14],
  parent_matrix: Affine,
  store_regions: Option<(
    &'a MultiItemVariationStore<'b>,
    &'a SparseVariationRegionList<'b>,
  )>,
  ctx: &'a VarcSharedContext<'b, 'a>,
  eval: ConditionEval<'a>,
}

fn coords_are_the_same(flags: VarcFlags) -> Result<Flag, Never> {
  use console_core_font_reading::Presence;
  let Ok(axes) = flags.contains(VarcFlags::HAVE_AXES);
  let Ok(reset) = flags.contains(VarcFlags::RESET_UNSPECIFIED_AXES);
  Ok(match (axes, reset) {
    (Presence::Absent, Presence::Absent) => Flag::Set,
    _ => Flag::Clear,
  })
}

struct ChildCoverage<'a> {
  coverage: &'a console_core_font_reading::tables::layout::CoverageTable<'a>,
  component_gid: GlyphId,
  glyph_id: GlyphId,
  stack: &'a GlyphStack,
}

fn child_coverage(request: ChildCoverage<'_>) -> Result<Option<u16>, Never> {
  Ok(
    match (
      request.component_gid == request.glyph_id,
      request.stack.contains(&request.component_gid),
    ) {
      (false, false) => request.coverage.get(request.component_gid),
      _ => None,
    },
  )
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

fn glyf_outline_kind<'a>(
  glyf: &glyf::Outlines<'a>,
  glyph_id: GlyphId,
) -> Result<Option<OutlineKind<'a>>, Never> {
  let outline = match glyf.outline(glyph_id) {
    Ok(value) => Some(value),
    Err(_missing_glyph_outline) => None,
  };
  let outline_2 = match outline {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Ok(Some(OutlineKind::Glyf(glyf.clone(), outline_2)))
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
    match self {
      Self::Glyf(glyf) => glyf_outline_kind(glyf, glyph_id),
      Self::Cff(cff) => Ok(Some(OutlineKind::Cff(cff.clone(), glyph_id, {
        let Ok(explicit_value) = cff.subfont_index(glyph_id);
        explicit_value
      }))),
    }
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

fn varc_table<'a>(font: &FontRef<'a>) -> Result<Option<Varc<'a>>, Never> {
  let varc = match font.varc() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  };

  Ok(varc)
}

fn cff_outlines_from_varc<'a>(
  font: &FontRef<'a>,
  varc: Varc<'a>,
) -> Result<Option<Outlines<'a>>, Never> {
  let Ok(explicit_value) = cff::Outlines::new(font);

  match explicit_value {
    Some(cff) => Outlines::from_base(font, varc, BaseOutlines::Cff(cff)),
    None => Ok(None),
  }
}

struct VarcAssembly<'a> {
  coverage: console_core_font_reading::tables::layout::CoverageTable<'a>,
  var_store: Option<MultiItemVariationStore<'a>>,
  regions: Option<SparseVariationRegionList<'a>>,
  glyph_metrics: GlyphHMetrics<'a>,
  units_per_em: u16,
  axis_count: u64,
}

fn assembled_varc<'a>(
  font: &FontRef<'a>,
  varc: &Varc<'a>,
) -> Result<Option<VarcAssembly<'a>>, Never> {
  let Ok(metrics) = GlyphHMetrics::new(font);

  match metrics {
    None => Ok(None),
    Some(glyph_metrics) => match read_varc_assembly(font, varc, glyph_metrics) {
      Ok(assembly) => Ok(Some(assembly)),
      Err(_unreadable_font_data) => Ok(None),
    },
  }
}

fn read_varc_assembly<'a>(
  font: &FontRef<'a>,
  varc: &Varc<'a>,
  glyph_metrics: GlyphHMetrics<'a>,
) -> Result<VarcAssembly<'a>, ReadError> {
  let head = font.head()?;
  let Ok(units_per_em) = head.units_per_em();
  let Ok(axis_count) = match font.axes().len() {
    Ok(count) => console_core_number_conversion::fixed_index(count),
  };
  let coverage = varc.coverage()?;
  let var_store = varc.multi_var_store()?;
  let regions = var_store
    .as_ref()
    .map(|store| store.region_list())
    .transpose()?;

  Ok(VarcAssembly {
    coverage,
    var_store,
    regions,
    glyph_metrics,
    units_per_em,
    axis_count,
  })
}

impl<'a> Outlines<'a> {
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> Result<Option<Self>, Never> {
    let Ok(varc) = varc_table(font);
    let varc_2 = match varc {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    {
      let Ok(explicit_value) = glyf::Outlines::new(font);

      match explicit_value {
        Some(glyf) => {
          return Self::from_base(font, varc_2, BaseOutlines::Glyf(glyf));
        }
        None => {}
      }
    }

    cff_outlines_from_varc(font, varc_2)
  }

  #[must_use]
  fn from_base(
    font: &FontRef<'a>,
    varc: Varc<'a>,
    base: BaseOutlines<'a>,
  ) -> Result<Option<Self>, Never> {
    let Ok(parts) = assembled_varc(font, &varc);

    match parts {
      Some(parts_2) => Ok(Some(Self {
        varc,
        coverage: parts_2.coverage,
        var_store: parts_2.var_store,
        regions: parts_2.regions,
        base,
        glyph_metrics: parts_2.glyph_metrics,
        units_per_em: parts_2.units_per_em,
        axis_count: parts_2.axis_count,
      })),
      None => Ok(None),
    }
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
    let max_memory = self.max_memory_from_components(glyph_id, coverage_index, stack)?;
    stack.pop();
    Ok(max_memory)
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Each nested component enters max_component_memory_for_glyph with the same cycle-checked stack capped at GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  fn max_memory_from_components(
    &self,
    glyph_id: GlyphId,
    coverage_index: u16,
    stack: &mut GlyphStack,
  ) -> Result<u64, ReadError> {
    let mut max_memory = 0u64;
    let glyph = self.varc.glyph({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(coverage_index);
      migrated_value
    })?;

    for component in glyph.components() {
      let component_2 = component?;
      let component_memory = self.memory_for_component(glyph_id, component_2.gid(), stack)?;
      max_memory = max_memory.max(component_memory);
    }

    Ok(max_memory)
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Each nested component enters max_component_memory_for_glyph with the same cycle-checked stack capped at GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  fn memory_for_component(
    &self,
    glyph_id: GlyphId,
    component_gid: GlyphId,
    stack: &mut GlyphStack,
  ) -> Result<u64, ReadError> {
    match Equality::from(component_gid == glyph_id) {
      Equality::Equal => {
        let Ok(explicit_value) = self.base.base_outline_memory(component_gid);
        Ok(explicit_value)
      }
      Equality::Unequal => self.memory_for_unrelated_component(component_gid, stack),
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "The component stack rejects cycles and stops at GLYF_COMPOSITE_RECURSION_LIMIT"
    )
  )]
  fn memory_for_unrelated_component(
    &self,
    component_gid: GlyphId,
    stack: &mut GlyphStack,
  ) -> Result<u64, ReadError> {
    let match_value = self.coverage_index(component_gid)?;

    match match_value {
      Some(coverage_index_2) => {
        self.max_component_memory_for_glyph(component_gid, coverage_index_2, stack)
      }
      None => {
        let Ok(explicit_value) = self.base.base_outline_memory(component_gid);
        Ok(explicit_value)
      }
    }
  }

  pub fn draw(&self, draw: VarcDraw<'_>) -> Result<(), DrawError> {
    let mut font_coords = CoordVec::new();
    let Ok(()) = expand_coords(&mut font_coords, self.axis_count, draw.coords);
    let mut stack = GlyphStack::new();
    let mut scalar_cache = ScalarCache::from_store(self.var_store.as_ref())?;
    let Ok(mut scratch) = Scratchpad::new();
    let ctx = VarcSharedContext {
      font_coords: &font_coords,
      size: draw.size,
      path_style: draw.path_style,
      coverage: &self.coverage,
      var_store: self.var_store.as_ref(),
      store_regions: self.var_store.as_ref().zip(self.regions.as_ref()),
    };
    self.draw_glyph(
      GlyphPlacement {
        glyph_id: draw.outline.glyph_id,
        coverage_index: draw.outline.coverage_index,
        current_coords: &font_coords,
        parent_matrix: Affine::IDENTITY,
      },
      &ctx,
      DrawingTarget {
        buf: draw.buf,
        pen: draw.pen,
      },
      VarcDrawState {
        stack: &mut stack,
        scalar_cache: &mut scalar_cache,
        scratch: &mut scratch,
      },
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
    self.draw(VarcDraw {
      outline,
      buf,
      size,
      coords,
      path_style: PathStyle::default(),
      pen,
    })?;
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
    VarcDrawState {
      stack,
      scalar_cache,
      scratch,
    }: VarcDrawState<'_>,
  ) -> Result<(), DrawError> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(stack.len());

    Self::check_composite_depth(glyph_id, fixed_index)?;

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
      self.draw_component(
        ComponentDraw {
          component: &component_2,
          glyph_id,
          current_coords,
          parent_matrix,
          coverage,
          store_regions,
        },
        ComponentDrawEnv {
          ctx,
          target: DrawingTarget { buf, pen },
          state: VarcDrawState {
            stack,
            scalar_cache,
            scratch,
          },
          buffers: ComponentBuffers {
            coords: &mut component_coords_buffer,
            child_scalar_cache: &mut child_scalar_cache,
          },
        },
      )?;
    }

    stack.pop();
    Ok(())
  }

  fn check_composite_depth(glyph_id: GlyphId, fixed_index: u64) -> Result<(), DrawError> {
    match Minimum::from(fixed_index >= GLYF_COMPOSITE_RECURSION_LIMIT) {
      Minimum::Reached => {
        return Err(DrawError::RecursionLimitExceeded(glyph_id));
      }
      Minimum::NotReached => {}
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Component glyphs reuse the ancestor stack whose depth draw_glyph checks against GLYF_COMPOSITE_RECURSION_LIMIT before pushing"
    )
  )]
  fn draw_component(
    &self,
    draw: ComponentDraw<'_, 'a>,
    env: ComponentDrawEnv<'_, 'a, '_>,
  ) -> Result<(), DrawError> {
    let component_condition_met = self.component_condition_met(
      draw.component,
      draw.current_coords,
      ConditionEval {
        scalar_cache: env.state.scalar_cache,
        scratch: env.state.scratch,
      },
      draw.store_regions,
    )?;

    match component_condition_met {
      PatternMatch::Mismatched => return Ok(()),
      PatternMatch::Matched => {}
    }

    self.draw_matched_component(draw, env)
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Component glyphs reuse the ancestor stack whose depth draw_glyph checks against GLYF_COMPOSITE_RECURSION_LIMIT before pushing"
    )
  )]
  fn draw_matched_component(
    &self,
    draw: ComponentDraw<'_, 'a>,
    env: ComponentDrawEnv<'_, 'a, '_>,
  ) -> Result<(), DrawError> {
    let component_gid = draw.component.gid();
    let flags = draw.component.flags();
    let Ok(coords_the_same) = coords_are_the_same(flags);
    let resolved_coords = self.resolved_component_coords(ResolvedCoords {
      component: draw.component,
      current_coords: draw.current_coords,
      coords_the_same,
      coords: env.buffers.coords,
      eval: ConditionEval {
        scalar_cache: env.state.scalar_cache,
        scratch: env.state.scratch,
      },
      ctx: env.ctx,
    });
    let component_coords_slice = resolved_coords?;
    let mut owned_coords = CoordVec::new();

    for value in component_coords_slice.iter().copied() {
      owned_coords.push(value);
    }

    let drawn_matrix = self.component_matrix(ComponentMatrix {
      component: draw.component,
      current_coords: draw.current_coords,
      parent_matrix: draw.parent_matrix,
      store_regions: draw.store_regions,
      ctx: env.ctx,
      eval: ConditionEval {
        scalar_cache: env.state.scalar_cache,
        scratch: env.state.scratch,
      },
    });
    let matrix = drawn_matrix?;
    let Ok(child) = child_coverage(ChildCoverage {
      coverage: draw.coverage,
      component_gid,
      glyph_id: draw.glyph_id,
      stack: env.state.stack,
    });

    self.draw_resolved_component(
      ResolvedComponent {
        component_gid,
        component_coords: owned_coords.as_slice(),
        coords_the_same,
        matrix,
        child,
      },
      env,
    )
  }

  fn resolved_component_coords<'coords>(
    &self,
    request: ResolvedCoords<'coords, 'a>,
  ) -> Result<&'coords [F2Dot14], DrawError> {
    match request.coords_the_same {
      Flag::Set => Ok(request.current_coords),
      Flag::Clear => {
        self.component_coords(
          request.component,
          ComponentCoordWrite {
            current_coords: request.current_coords,
            coords: request.coords,
          },
          request.eval,
          request.ctx,
        )?;
        Ok(request.coords.as_slice())
      }
    }
  }

  fn component_matrix(&self, request: ComponentMatrix<'_, 'a>) -> Result<Affine, DrawError> {
    let mut transform = *request.component.transform();
    self.apply_transform_variations(
      TransformVariation {
        component: request.component,
        coords: request.current_coords,
        transform: &mut transform,
        store_regions: request.store_regions,
      },
      request.eval,
    )?;
    let Ok(scale) = request.ctx.size.linear_scale(self.units_per_em);

    Ok(
      request.parent_matrix
        * ({
          let Ok(explicit_value) = scale_matrix(transform.matrix(), scale);
          explicit_value
        }),
    )
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Component glyphs reuse the ancestor stack whose depth draw_glyph checks against GLYF_COMPOSITE_RECURSION_LIMIT before pushing"
    )
  )]
  fn draw_resolved_component(
    &self,
    resolved: ResolvedComponent<'_>,
    env: ComponentDrawEnv<'_, 'a, '_>,
  ) -> Result<(), DrawError> {
    match (resolved.child, resolved.coords_the_same) {
      (Some(coverage_index_2), Flag::Set) => self.draw_glyph(
        GlyphPlacement {
          glyph_id: resolved.component_gid,
          coverage_index: coverage_index_2,
          current_coords: resolved.component_coords,
          parent_matrix: resolved.matrix,
        },
        env.ctx,
        env.target,
        env.state,
      ),
      (Some(coverage_index_2), Flag::Clear) => {
        self.draw_child_with_fresh_cache(resolved, coverage_index_2, env)
      }
      (None, _) => self.draw_base_component(resolved, env),
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Component glyphs reuse the ancestor stack whose depth draw_glyph checks against GLYF_COMPOSITE_RECURSION_LIMIT before pushing"
    )
  )]
  fn draw_child_with_fresh_cache(
    &self,
    resolved: ResolvedComponent<'_>,
    coverage_index_2: u16,
    env: ComponentDrawEnv<'_, 'a, '_>,
  ) -> Result<(), DrawError> {
    let child_cache = match env.buffers.child_scalar_cache {
      Some(cache) => {
        cache.values.fill(ScalarCache::INVALID);
        cache
      }
      None => {
        let fresh = ScalarCache::from_store(env.ctx.var_store)?;
        env.buffers.child_scalar_cache.insert(fresh)
      }
    };

    self.draw_glyph(
      GlyphPlacement {
        glyph_id: resolved.component_gid,
        coverage_index: coverage_index_2,
        current_coords: resolved.component_coords,
        parent_matrix: resolved.matrix,
      },
      env.ctx,
      env.target,
      VarcDrawState {
        stack: env.state.stack,
        scalar_cache: child_cache,
        scratch: env.state.scratch,
      },
    )
  }

  fn draw_base_component(
    &self,
    resolved: ResolvedComponent<'_>,
    env: ComponentDrawEnv<'_, 'a, '_>,
  ) -> Result<(), DrawError> {
    let Ok(mut transform_pen) = TransformPen::new(env.target.pen, resolved.matrix);
    self.draw_base_glyph(
      BaseGlyphDraw {
        glyph_id: resolved.component_gid,
        coords: resolved.component_coords,
        size: env.ctx.size,
        path_style: env.ctx.path_style,
      },
      env.target.buf,
      &mut transform_pen,
    )
  }

  fn draw_base_glyph(
    &self,
    draw: BaseGlyphDraw<'_>,
    buf: &mut [u8],
    pen: &mut impl OutlinePen,
  ) -> Result<(), DrawError> {
    let kind = {
      let Ok(explicit_value) = self.base.base_outline_kind(draw.glyph_id);

      match explicit_value {
        Some(kind) => kind,
        None => {
          return Err(DrawError::GlyphNotFound(draw.glyph_id));
        }
      }
    };
    let Ok(location) = crate::instance::LocationRef::new(draw.coords);
    let Ok(effective) = location.effective_coords();
    crate::outline::OutlineGlyph { kind }.draw_base(
      draw.size,
      effective,
      Some(buf),
      draw.path_style,
      pen,
    )?;
    Ok(())
  }

  fn component_coords(
    &self,
    component: &VarcComponent<'_>,
    ComponentCoordWrite {
      current_coords,
      coords,
    }: ComponentCoordWrite<'_>,
    ConditionEval {
      scalar_cache,
      scratch,
    }: ConditionEval<'_>,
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

    let filled = self.fill_component_axes(
      component,
      current_coords,
      store_regions,
      ConditionEval {
        scalar_cache,
        scratch,
      },
    );
    filled?;
    write_component_axis_coords(coords, scratch)
  }

  fn fill_component_axes(
    &self,
    component: &VarcComponent<'_>,
    current_coords: &[F2Dot14],
    store_regions: Option<(&MultiItemVariationStore<'a>, &SparseVariationRegionList<'a>)>,
    ConditionEval {
      scalar_cache,
      scratch,
    }: ConditionEval<'_>,
  ) -> Result<(), DrawError> {
    let axis_indices_index = component
      .axis_indices_index()
      .ok_or(ReadError::MalformedData("Missing axisIndicesIndex"))?;
    let loaded_indices = self.axis_indices(
      {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(axis_indices_index);
        migrated_value
      },
      &mut scratch.axis_indices,
    );
    let num_axes = loaded_indices?;
    let loaded_values = self.axis_values(component, num_axes, &mut scratch.axis_values);
    loaded_values?;

    apply_axis_value_deltas(
      component,
      current_coords,
      store_regions,
      ConditionEval {
        scalar_cache,
        scratch,
      },
    )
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
    TransformVariation {
      component,
      coords,
      transform,
      store_regions,
    }: TransformVariation<'_, 'a>,
    ConditionEval {
      scalar_cache,
      scratch,
    }: ConditionEval<'_>,
  ) -> Result<(), DrawError> {
    match component.transform_var_index() {
      Some(var_idx) => self.apply_present_transform_variations(
        TransformVariation {
          component,
          coords,
          transform,
          store_regions,
        },
        var_idx,
        ConditionEval {
          scalar_cache,
          scratch,
        },
      ),
      None => Ok(()),
    }
  }

  fn apply_present_transform_variations(
    &self,
    TransformVariation {
      component,
      coords,
      transform,
      store_regions,
    }: TransformVariation<'_, 'a>,
    var_idx: u32,
    ConditionEval {
      scalar_cache,
      scratch,
    }: ConditionEval<'_>,
  ) -> Result<(), DrawError> {
    let flags = component.flags();
    let Ok(field_count) = transform_field_count(flags);

    match Equality::from((field_count) == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let regions_pair = store_regions.ok_or(ReadError::NullOffset)?;
    let (store, regions) = regions_pair;
    let decoded = compute_tuple_deltas(
      TupleDeltas {
        store,
        regions,
        var_idx,
        coords,
        tuple_len: field_count,
      },
      scalar_cache,
      &mut scratch.deltas,
    );
    decoded?;
    let Ok(()) = apply_decoded_transform_deltas(transform, flags, &scratch.deltas);

    Ok(())
  }

  fn component_condition_met(
    &self,
    component: &VarcComponent<'_>,
    coords: &[F2Dot14],
    eval: ConditionEval<'_>,
    store_regions: Option<(&MultiItemVariationStore<'a>, &SparseVariationRegionList<'a>)>,
  ) -> Result<PatternMatch, DrawError> {
    let condition_index = match component.condition_index() {
      Some(condition_index) => condition_index,
      None => return Ok(PatternMatch::Matched),
    };
    self.finish_condition_index(coords, eval, store_regions, condition_index)
  }

  fn finish_condition_index(
    &self,
    coords: &[F2Dot14],
    eval: ConditionEval<'_>,
    store_regions: Option<(&MultiItemVariationStore<'a>, &SparseVariationRegionList<'a>)>,
    condition_index: u32,
  ) -> Result<PatternMatch, DrawError> {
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
    Self::eval_condition(condition, coords, store, regions, eval)
  }

  fn eval_condition(
    condition: Condition<'a>,
    coords: &[F2Dot14],
    var_store: &MultiItemVariationStore<'a>,
    regions: &SparseVariationRegionList<'a>,
    ConditionEval {
      scalar_cache,
      scratch,
    }: ConditionEval<'_>,
  ) -> Result<PatternMatch, DrawError> {
    const MAX_CONDITION_STEPS: u32 = 65_536;
    let mut pending = Vec::new();
    pending.push(ConditionStep::Evaluate(condition));
    let mut outcome = PatternMatch::Matched;

    for _step in 0..MAX_CONDITION_STEPS {
      let stepped = apply_condition_step(ConditionWalk {
        pending: &mut pending,
        outcome: &mut outcome,
        coords,
        var_store,
        regions,
        eval: ConditionEval {
          scalar_cache,
          scratch,
        },
      });
      let finished = stepped?;

      match finished {
        Some(done) => return Ok(done),
        None => {}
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

struct ConditionWalk<'a, 'b> {
  pending: &'a mut Vec<ConditionStep<'b>>,
  outcome: &'a mut PatternMatch,
  coords: &'a [F2Dot14],
  var_store: &'a MultiItemVariationStore<'b>,
  regions: &'a SparseVariationRegionList<'b>,
  eval: ConditionEval<'a>,
}

fn apply_condition_step<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  const MAX_PENDING: u64 = 64;
  let Ok(depth) = console_core_number_conversion::fixed_index(walk.pending.len());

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

  let step = match walk.pending.pop() {
    Some(next) => next,
    None => return Ok(Some(*walk.outcome)),
  };

  apply_popped_condition_step(walk, step)
}

fn apply_popped_condition_step<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  step: ConditionStep<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  match step {
    ConditionStep::Negate => {
      *walk.outcome = PatternMatch::from(*walk.outcome == PatternMatch::Mismatched);
      Ok(None)
    }
    ConditionStep::Next {
      children,
      index,
      proceed_on,
    } => apply_condition_next(walk, children, index, proceed_on),
    ConditionStep::Evaluate(test) => evaluate_condition_test(walk, test),
  }
}

fn apply_condition_next<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  children: ArrayOfOffsets<'b, Condition<'b>, Offset24>,
  index: u64,
  proceed_on: PatternMatch,
) -> Result<Option<PatternMatch>, DrawError> {
  match Equality::from(*walk.outcome == proceed_on) {
    Equality::Equal => {
      let pushed = ConditionStep::next_child(walk.pending, children, index, proceed_on);
      pushed?;
      Ok(None)
    }
    Equality::Unequal => Ok(None),
  }
}

fn evaluate_condition_test<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  test: Condition<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  match test {
    Condition::Format1AxisRange(range) => evaluate_axis_range(walk, range),
    Condition::Format2VariableValue(variable) => evaluate_variable_value(walk, variable),
    Condition::Format3And(all) => evaluate_and_condition(walk, all),
    Condition::Format4Or(any) => evaluate_or_condition(walk, any),
    Condition::Format5Negate(negation) => apply_negation(walk, negation),
  }
}

fn apply_negation<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  negation: console_core_font_reading::tables::layout::ConditionFormat5<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  let child = negation.condition()?;
  walk.pending.push(ConditionStep::Negate);
  walk.pending.push(ConditionStep::Evaluate(child));
  Ok(None)
}

fn evaluate_axis_range<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  range: console_core_font_reading::tables::layout::ConditionFormat1<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  let Ok(axis) = range.axis_index();
  let coord = match walk.coords.font_record(axis) {
    Ok(value) => *value,
    Err(_missing_axis) => F2Dot14::ZERO,
  };
  let Ok(min) = range.filter_range_min_value();
  let Ok(max) = range.filter_range_max_value();
  *walk.outcome = PatternMatch::from((min..=max).contains(&coord));
  Ok(None)
}

fn evaluate_variable_value<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  variable: console_core_font_reading::tables::layout::ConditionFormat2<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  let Ok(initial) = variable.default_value();
  let Ok(slot) = variable.var_index();
  let deltas = compute_tuple_deltas(
    TupleDeltas {
      store: walk.var_store,
      regions: walk.regions,
      var_idx: slot,
      coords: walk.coords,
      tuple_len: 1,
    },
    walk.eval.scalar_cache,
    &mut walk.eval.scratch.deltas,
  );
  deltas?;
  let delta = match walk.eval.scratch.deltas.first() {
    Some(value) => *value,
    None => 0.0,
  };
  *walk.outcome = PatternMatch::from(f32::from(initial) + delta > 0.0);
  Ok(None)
}

fn evaluate_and_condition<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  all: console_core_font_reading::tables::layout::ConditionFormat3<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  let Ok(children) = all.conditions();
  *walk.outcome = PatternMatch::Matched;
  let pushed = ConditionStep::next_child(walk.pending, children, 0, *walk.outcome);
  pushed?;
  Ok(None)
}

fn evaluate_or_condition<'a, 'b>(
  walk: ConditionWalk<'a, 'b>,
  any: console_core_font_reading::tables::layout::ConditionFormat4<'b>,
) -> Result<Option<PatternMatch>, DrawError> {
  let Ok(children) = any.conditions();
  *walk.outcome = PatternMatch::Mismatched;
  let pushed = ConditionStep::next_child(walk.pending, children, 0, *walk.outcome);
  pushed?;
  Ok(None)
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

fn apply_axis_value_deltas(
  component: &VarcComponent<'_>,
  current_coords: &[F2Dot14],
  store_regions: Option<(&MultiItemVariationStore<'_>, &SparseVariationRegionList<'_>)>,
  ConditionEval {
    scalar_cache,
    scratch,
  }: ConditionEval<'_>,
) -> Result<(), DrawError> {
  match component.axis_values_var_index() {
    Some(var_idx) => {
      let regions_pair = store_regions.ok_or(ReadError::NullOffset)?;
      let (store, regions) = regions_pair;
      let Ok(fixed_index) =
        console_core_number_conversion::fixed_index(scratch.axis_indices.len());
      let deltas = compute_tuple_deltas(
        TupleDeltas {
          store,
          regions,
          var_idx,
          coords: current_coords,
          tuple_len: fixed_index,
        },
        scalar_cache,
        &mut scratch.deltas,
      );
      deltas?;

      for (value, delta) in scratch.axis_values.iter_mut().zip(scratch.deltas.iter()) {
        *value += *delta;
      }

      Ok(())
    }
    None => Ok(()),
  }
}

fn write_component_axis_coords(
  coords: &mut CoordVec,
  scratch: &Scratchpad,
) -> Result<(), DrawError> {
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

fn expand_coords(out: &mut CoordVec, axis_count: u64, coords: &[F2Dot14]) -> Result<(), Never> {
  out.clear();
  let Ok(length) = console_core_number_conversion::index(axis_count);
  out.resize(length.min(65_535), F2Dot14::ZERO);

  for (slot, value) in out.iter_mut().zip(coords.iter().copied()) {
    *slot = value;
  }

  Ok(())
}

fn prepare_tuple_out(out: &mut DeltaVec, tuple_len: u64) -> Result<(), ReadError> {
  out.clear();

  match UpperBound::from(tuple_len > u64::from(u16::MAX)) {
    UpperBound::Above => return Err(ReadError::InvalidArrayLen),
    UpperBound::NotAbove => {}
  }

  let Ok(length) = console_core_number_conversion::index(tuple_len);
  out.resize(length.min(65_535), 0.0);

  Ok(())
}

fn tuple_is_empty(
  tuple_len: u64,
  var_idx: u32,
) -> Result<crate::explicit_answers::Alternatives, Never> {
  Ok(match (tuple_len, var_idx) {
    (0, _) | (_, NO_VARIATION_INDEX) => crate::explicit_answers::Alternatives::Any,
    _ => crate::explicit_answers::Alternatives::None,
  })
}

struct RegionDeltaApply<'a, 'b> {
  regions: &'a SparseVariationRegionList<'b>,
  coords: &'a [F2Dot14],
  cache: &'a mut ScalarCache,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "RegionScalar stores the dimensionless weight of one variation region at the selected coordinates"
  )
)]
struct RegionScalar(f32);

fn cached_region_scalar(
  RegionDeltaApply {
    regions,
    coords,
    cache,
  }: RegionDeltaApply<'_, '_>,
  region_idx: u64,
) -> Result<RegionScalar, ReadError> {
  let Ok(mut scalar) = cache.get(region_idx);

  match Minimum::from(scalar >= 2.0) {
    Minimum::Reached => {
      let Ok(regions_2) = regions.regions();
      let region = (regions_2.get(region_idx))?;
      scalar = region.compute_scalar_f32(coords);
      let Ok(()) = cache.set(region_idx, scalar);
    }
    Minimum::NotReached => {}
  }

  Ok(RegionScalar(scalar))
}

fn skip_zero_region(skip: &mut u64, amount: u64) -> Result<(), Never> {
  *skip = (::core::num::Wrapping(*skip) + ::core::num::Wrapping(amount)).0;

  Ok(())
}

fn apply_nonzero_region(
  deltas: &mut console_core_font_reading::tables::variations::PackedDeltaFetcher<'_>,
  skip: &mut u64,
  out_slice: &mut [f32],
  scalar: RegionScalar,
) -> Result<(), ReadError> {
  match *skip {
    0 => {}
    _ => {
      deltas.skip(*skip)?;
      *skip = 0;
    }
  }

  deltas.add_to_f32_scaled(out_slice, scalar.0)?;

  Ok(())
}

fn apply_region_scalar(
  deltas: &mut console_core_font_reading::tables::variations::PackedDeltaFetcher<'_>,
  skip: &mut u64,
  out_slice: &mut [f32],
  scalar: RegionScalar,
) -> Result<(), ReadError> {
  match crate::explicit_answers::PatternMatch::from(::core::matches!(
    f32::classify(scalar.0),
    ::core::num::FpCategory::Zero
  )) {
    crate::explicit_answers::PatternMatch::Matched => {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(out_slice.len());
      let Ok(()) = skip_zero_region(skip, fixed_index);
      Ok(())
    }
    crate::explicit_answers::PatternMatch::Mismatched => {
      apply_nonzero_region(deltas, skip, out_slice, scalar)
    }
  }
}

fn apply_one_tuple_region(
  region_index: &console_core_font_reading::types::BigEndian<u16>,
  deltas: &mut console_core_font_reading::tables::variations::PackedDeltaFetcher<'_>,
  skip: &mut u64,
  request: RegionDeltaApply<'_, '_>,
  out_slice: &mut [f32],
) -> Result<(), ReadError> {
  let Ok(region_idx) = console_core_number_conversion::wrapped::<_, u64>({
    let Ok(value) = region_index.get();
    value
  });
  let scalar = cached_region_scalar(request, region_idx)?;
  apply_region_scalar(deltas, skip, out_slice, scalar)
}

fn decode_tuple_deltas(
  TupleDeltas {
    store,
    regions,
    var_idx,
    coords,
    tuple_len: _,
  }: TupleDeltas<'_, '_>,
  cache: &mut ScalarCache,
  out: &mut DeltaVec,
) -> Result<(), ReadError> {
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
  let mut skip = 0;
  let out_slice = out.as_mut_slice();

  for region_index in region_indices.iter() {
    apply_one_tuple_region(
      region_index,
      &mut deltas,
      &mut skip,
      RegionDeltaApply {
        regions,
        coords,
        cache: &mut *cache,
      },
      out_slice,
    )?;
  }

  Ok(())
}

fn compute_tuple_deltas(
  request: TupleDeltas<'_, '_>,
  cache: &mut ScalarCache,
  out: &mut DeltaVec,
) -> Result<(), ReadError> {
  prepare_tuple_out(out, request.tuple_len)?;
  let Ok(empty) = tuple_is_empty(request.tuple_len, request.var_idx);

  match empty {
    crate::explicit_answers::Alternatives::Any => Ok(()),
    crate::explicit_answers::Alternatives::None => decode_tuple_deltas(request, cache, out),
  }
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

  console_core_font_reading::font_curve_coordinates!(curve_to_points, f32, Point);

  fn curve_to_points(
    &mut self,
    first: Point<f32>,
    second: Point<f32>,
    end: Point<f32>,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok((x0, y0)) = self.transform(first);
    let Ok((x1, y1)) = self.transform(second);
    let Ok((x, y)) = self.transform(end);
    self.pen.curve_to_points(
      Point { x: x0, y: y0 },
      Point { x: x1, y: y1 },
      Point { x, y },
    )
  }

  fn close(&mut self) {
    self.pen.close();
  }
}

fn next_transform_delta(delta_iter: &mut impl Iterator<Item = f32>) -> Result<f32, Never> {
  match delta_iter.next() {
    Some(present) => Ok(present),
    None => Ok(0.0),
  }
}

fn apply_translate_x_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_X);

  match contains {
    console_core_font_reading::Presence::Present => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_translate_x(transform.translate_x() + delta);
    }
    console_core_font_reading::Presence::Absent => {}
  }

  Ok(())
}

fn apply_translate_y_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_TRANSLATE_Y);

  match contains {
    console_core_font_reading::Presence::Present => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_translate_y(transform.translate_y() + delta);
    }
    console_core_font_reading::Presence::Absent => {}
  }

  Ok(())
}

fn apply_rotation_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_ROTATION);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_rotation(transform.rotation() + delta / 4096.0);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_scale_x_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_SCALE_X);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_scale_x(transform.scale_x() + delta / 1024.0);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_scale_y_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_SCALE_Y);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_scale_y(transform.scale_y() + delta / 1024.0);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn skew_or_center_flags() -> Result<VarcFlags, Never> {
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

  Ok(explicit_value)
}

fn apply_skew_x_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_SKEW_X);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_skew_x(transform.skew_x() + delta / 4096.0);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_skew_y_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_SKEW_Y);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_skew_y(transform.skew_y() + delta / 4096.0);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_center_x_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_TCENTER_X);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_center_x(transform.center_x() + delta);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_center_y_delta(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_TCENTER_Y);

  match Equality::from(contains == console_core_font_reading::Presence::Present) {
    Equality::Equal => {
      let Ok(delta) = next_transform_delta(delta_iter);
      transform.set_center_y(transform.center_y() + delta);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn apply_skew_and_center_deltas(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(()) = apply_skew_x_delta(transform, flags, delta_iter);
  let Ok(()) = apply_skew_y_delta(transform, flags, delta_iter);
  let Ok(()) = apply_center_x_delta(transform, flags, delta_iter);
  apply_center_y_delta(transform, flags, delta_iter)
}

fn apply_skew_or_center_if_present(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  delta_iter: &mut impl Iterator<Item = f32>,
) -> Result<(), Never> {
  let Ok(skew_or_center) = skew_or_center_flags();
  let Ok(intersects) = flags.intersects(skew_or_center);

  match Equality::from(intersects == console_core_font_reading::Overlap::Intersecting) {
    Equality::Equal => apply_skew_and_center_deltas(transform, flags, delta_iter),
    Equality::Unequal => Ok(()),
  }
}

fn copy_scale_x_when_scale_y_absent(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
) -> Result<(), Never> {
  let Ok(contains) = flags.contains(VarcFlags::HAVE_SCALE_Y);

  match Flag::from(contains == console_core_font_reading::Presence::Present) {
    Flag::Clear => {
      transform.set_scale_y(transform.scale_x());
    }
    Flag::Set => {}
  }

  Ok(())
}

fn apply_decoded_transform_deltas(
  transform: &mut DecomposedTransform,
  flags: VarcFlags,
  deltas: &[f32],
) -> Result<(), Never> {
  let mut delta_iter = deltas.iter().copied();
  let Ok(()) = apply_translate_x_delta(transform, flags, &mut delta_iter);
  let Ok(()) = apply_translate_y_delta(transform, flags, &mut delta_iter);
  let Ok(()) = apply_rotation_delta(transform, flags, &mut delta_iter);
  let Ok(()) = apply_scale_x_delta(transform, flags, &mut delta_iter);
  let Ok(()) = apply_scale_y_delta(transform, flags, &mut delta_iter);
  let Ok(()) = apply_skew_or_center_if_present(transform, flags, &mut delta_iter);
  copy_scale_x_when_scale_y_absent(transform, flags)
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

  #[derive(Clone, Copy)]
  struct DecodedTupleCheck<'a> {
    data: &'a console_core_font_reading::tables::varc::MultiItemVariationData<'a>,
    regions: &'a SparseVariationRegionList<'a>,
    coords: &'a [F2Dot14],
    decoded: &'a [i32],
    tuple_len: u64,
    actual: &'a [f32],
  }

  struct ReferenceVariation<'a, 'b> {
    component: &'a VarcComponent<'b>,
    coords: &'a [F2Dot14],
    transform: &'a mut DecomposedTransform,
    var_store: Option<&'a MultiItemVariationStore<'b>>,
    regions: Option<&'a SparseVariationRegionList<'b>>,
  }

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

  fn path_element_head(el: PathElement) -> Result<String, Never> {
    Ok(match el {
      PathElement::MoveTo { x, y } => format!("M{x:.2},{y:.2}"),
      PathElement::LineTo { x, y } => format!("L{x:.2},{y:.2}"),
      PathElement::QuadTo { cx0, cy0, x, y } => format!("Q{cx0:.2},{cy0:.2} {x:.2},{y:.2}"),
      PathElement::CurveTo {
        cx0,
        cy0,
        cx1,
        cy1,
        x,
        y,
      } => format!("C{cx0:.2},{cy0:.2} {cx1:.2},{cy1:.2} {x:.2},{y:.2}"),
      PathElement::Close => "Z".to_string(),
    })
  }

  fn path_head_signature(path: &[PathElement], n: u64) -> Result<Vec<String>, Never> {
    Ok(
      path
        .iter()
        .take({
          let Ok(position) = console_core_number_conversion::index(n);
          position
        })
        .map(|el| {
          let Ok(text) = path_element_head(*el);
          text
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
      ConditionEval {
        scalar_cache: &mut cache,
        scratch: &mut scratch,
      },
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

  fn cjk_store() -> Result<
    (
      console_core_font_reading::tables::varc::MultiItemVariationStore<'static>,
      SparseVariationRegionList<'static>,
    ),
    ReadError,
  > {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let varc = font.varc()?;
    let multi_var_store = varc.multi_var_store()?;
    let store = multi_var_store.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let regions = store.region_list()?;

    Ok((store, regions))
  }

  fn noop_tuple_after_resize(
    store: &console_core_font_reading::tables::varc::MultiItemVariationStore<'_>,
    regions: &SparseVariationRegionList<'_>,
    cache: &mut ScalarCache,
    out: &mut DeltaVec,
    tuple_len: u64,
  ) -> Result<(), ReadError> {
    compute_tuple_deltas(
      TupleDeltas {
        store,
        regions,
        var_idx: NO_VARIATION_INDEX,
        coords: &[({
          let Ok(explicit_value) = coord(0.0);
          explicit_value
        })],
        tuple_len,
      },
      cache,
      out,
    )
  }

  #[test]
  fn compute_tuple_deltas_no_variation_index_is_noop_after_resize()
  -> Result<(), console_core_font_reading::ReadError> {
    let (store, regions) = cjk_store()?;
    let Ok(mut cache) = ScalarCache::new({
      let Ok(region_count) = regions.region_count();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(region_count);
      migrated_value
    });
    let mut out = DeltaVec::new();
    out.push(42.0);
    noop_tuple_after_resize(&store, &regions, &mut cache, &mut out, 3)?;
    assert_eq!(out.as_slice(), &[0.0, 0.0, 0.0]);
    noop_tuple_after_resize(&store, &regions, &mut cache, &mut out, 0)?;
    assert!(out.is_empty());
    Ok(())
  }

  #[test]
  fn compute_tuple_deltas_invalid_outer_index_errors()
  -> Result<(), console_core_font_reading::ReadError> {
    let store = fixture_store()?;
    let regions = store.region_list()?;
    let Ok(mut cache) = ScalarCache::new({
      let Ok(region_count) = regions.region_count();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(region_count);
      migrated_value
    });
    let mut out = DeltaVec::new();

    let outcome = compute_tuple_deltas(
      TupleDeltas {
        store: &store,
        regions: &regions,
        var_idx: 0xFFFF_0000,
        coords: &[],
        tuple_len: 1,
      },
      &mut cache,
      &mut out,
    );

    match outcome {
      Err(err) => {
        assert!(matches!(err, ReadError::InvalidCollectionIndex(_)));
        Ok(())
      }
      Ok(()) => Err(ReadError::MalformedData("expected invalid outer index")),
    }
  }

  fn fixture_store() -> Result<MultiItemVariationStore<'static>, ReadError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    let varc = font.varc()?;
    let multi_var_store = varc.multi_var_store()?;
    multi_var_store.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))
  }

  fn tuple_len_from_decoded(
    TupleLenFromDecodedArguments {
      length,
      region_count,
    }: TupleLenFromDecodedArguments,
  ) -> Result<Option<u64>, Never> {
    Ok(
      match (
        length.checked_rem(region_count),
        length.checked_div(region_count),
      ) {
        (Some(0), Some(n @ 1..)) => Some(n),
        _ => None,
      },
    )
  }

  struct TupleLenFromDecodedArguments {
    length: u64,
    region_count: u64,
  }

  #[derive(Clone, Copy)]
  struct ManualDecodeEnv<'a> {
    store: &'a console_core_font_reading::tables::varc::MultiItemVariationStore<'a>,
    regions: &'a SparseVariationRegionList<'a>,
    coords: &'a [F2Dot14],
    total: u16,
  }

  fn exercise_manual_inner(
    env: ManualDecodeEnv<'_>,
    data_2: &console_core_font_reading::tables::varc::MultiItemVariationData<'_>,
    ExerciseManualInnerArguments {
      outer,
      inner,
      region_count,
    }: ExerciseManualInnerArguments,
  ) -> Result<Flag, ReadError> {
    let delta_set = data_2.delta_set(inner)?;
    let decoded = delta_set.iter().collect::<Vec<_>>();
    let Ok(length) = console_core_number_conversion::fixed_index(decoded.len());
    let Ok(tuple_len) = tuple_len_from_decoded(self::TupleLenFromDecodedArguments {
      length,
      region_count,
    });

    match tuple_len {
      Some(tuple_len_2) => compare_manual_tuple(
        env,
        data_2,
        ManualTupleIds {
          outer,
          inner,
          tuple_len: tuple_len_2,
        },
        &decoded,
      ),
      None => Ok(Flag::Clear),
    }
  }

  struct ExerciseManualInnerArguments {
    outer: u64,
    inner: u64,
    region_count: u64,
  }

  struct ManualTupleIds {
    outer: u64,
    inner: u64,
    tuple_len: u64,
  }

  fn compare_manual_tuple(
    env: ManualDecodeEnv<'_>,
    data_2: &console_core_font_reading::tables::varc::MultiItemVariationData<'_>,
    ManualTupleIds {
      outer,
      inner,
      tuple_len,
    }: ManualTupleIds,
    decoded: &[i32],
  ) -> Result<Flag, ReadError> {
    let Ok(outer_u32) = console_core_number_conversion::wrapped::<_, u32>(outer);
    let Ok(inner_u32) = console_core_number_conversion::wrapped::<_, u32>(inner);
    let var_idx = u32::wrapping_shl(outer_u32, 16_u32) | inner_u32;
    let Ok(mut cache) = ScalarCache::new(u64::from(env.total));
    let mut actual = DeltaVec::new();
    let first_run = compute_tuple_deltas(
      TupleDeltas {
        store: env.store,
        regions: env.regions,
        var_idx,
        coords: env.coords,
        tuple_len,
      },
      &mut cache,
      &mut actual,
    );
    first_run?;
    let first = actual.as_slice().to_vec();
    let second_run = compute_tuple_deltas(
      TupleDeltas {
        store: env.store,
        regions: env.regions,
        var_idx,
        coords: env.coords,
        tuple_len,
      },
      &mut cache,
      &mut actual,
    );
    second_run?;
    assert_eq!(actual.as_slice(), first.as_slice());
    check_decoded_tuple(DecodedTupleCheck {
      data: data_2,
      regions: env.regions,
      coords: env.coords,
      decoded,
      tuple_len,
      actual: &actual,
    })?;
    Ok(Flag::Set)
  }

  fn exercise_manual_outers(env: ManualDecodeEnv<'_>, tried: &mut u64) -> Result<(), ReadError> {
    let Ok(array) = env.store.variation_data();
    let Ok(items) = array.iter();

    for (outer, data) in items.enumerate() {
      let Ok(outer_u64) = console_core_number_conversion::wrapped::<_, u64>(outer);
      exercise_manual_outer(env, tried, outer_u64, data)?;
    }

    Ok(())
  }

  fn exercise_manual_outer(
    env: ManualDecodeEnv<'_>,
    tried: &mut u64,
    outer: u64,
    data: Result<console_core_font_reading::tables::varc::MultiItemVariationData<'_>, ReadError>,
  ) -> Result<(), ReadError> {
    let data_2 = data?;
    let Ok(region_indices) = data_2.region_indices();
    let Ok(region_count) = console_core_number_conversion::fixed_index(region_indices.len());

    match region_count {
      0 => Ok(()),
      _ => exercise_manual_inners(env, tried, outer, &data_2, RegionCount(region_count)),
    }
  }

  struct RegionCount(u64);

  fn exercise_manual_inners(
    env: ManualDecodeEnv<'_>,
    tried: &mut u64,
    outer: u64,
    data_2: &console_core_font_reading::tables::varc::MultiItemVariationData<'_>,
    RegionCount(region_count): RegionCount,
  ) -> Result<(), ReadError> {
    let delta_sets = data_2.delta_sets()?;
    let Ok(count) = delta_sets.count();
    let Ok(delta_set_count) = console_core_number_conversion::wrapped::<_, u64>(count);

    for inner in 0..delta_set_count.min(3) {
      let exercised = exercise_manual_inner(
        env,
        data_2,
        self::ExerciseManualInnerArguments {
          outer,
          inner,
          region_count,
        },
      )?;

      match exercised {
        Flag::Set => *tried = tried.wrapping_add(1),
        Flag::Clear => {}
      }
    }

    Ok(())
  }

  #[test]
  fn compute_tuple_deltas_matches_manual_decode()
  -> Result<(), console_core_font_reading::ReadError> {
    let (store, regions) = cjk_store()?;
    let Ok(coord_2) = coord(0.5);
    let coords = [(coord_2); 8];
    let mut tried = 0u64;
    let Ok(total) = regions.region_count();
    exercise_manual_outers(
      ManualDecodeEnv {
        store: &store,
        regions: &regions,
        coords: &coords,
        total,
      },
      &mut tried,
    )?;
    assert!(tried > 0, "expected at least one tuple to be exercised");
    Ok(())
  }

  fn counted_transform_fields(flags: VarcFlags) -> Result<u64, Never> {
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

    Ok(field_count)
  }

  fn apply_reference_transform_deltas(
    request: ReferenceVariation<'_, '_>,
    var_idx: u32,
    scalar_cache: &mut ScalarCache,
    deltas: &mut DeltaVec,
  ) -> Result<(), DrawError> {
    let flags = request.component.flags();
    let Ok(field_count) = counted_transform_fields(flags);

    match Equality::from((field_count) == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let store = request.var_store.ok_or(ReadError::NullOffset)?;
    let regions_2 = request.regions.ok_or(ReadError::NullOffset)?;
    let decoded = compute_tuple_deltas(
      TupleDeltas {
        store,
        regions: regions_2,
        var_idx,
        coords: request.coords,
        tuple_len: field_count,
      },
      scalar_cache,
      deltas,
    );
    decoded?;
    let Ok(()) = apply_decoded_transform_deltas(request.transform, flags, deltas);

    Ok(())
  }

  fn apply_transform_variations_reference(
    request: ReferenceVariation<'_, '_>,
    scalar_cache: &mut ScalarCache,
    deltas: &mut DeltaVec,
  ) -> Result<(), DrawError> {
    match request.component.transform_var_index() {
      Some(var_idx) => apply_reference_transform_deltas(request, var_idx, scalar_cache, deltas),
      None => Ok(()),
    }
  }

  fn add_region_values(
    expected: &mut [f32],
    values: &[i32],
    RegionScalar(scalar): RegionScalar,
  ) -> Result<(), Never> {
    for (slot, value) in expected.iter_mut().zip(values) {
      let Ok(delta) = console_core_number_conversion::nearest_f32_from_i64(i64::from(*value));
      *slot += delta * scalar;
    }

    Ok(())
  }

  fn apply_decoded_region(
    check: DecodedTupleCheck<'_>,
    remaining: &mut &[i32],
    expected: &mut [f32],
    region_idx: &console_core_font_reading::types::BigEndian<u16>,
  ) -> Result<(), ReadError> {
    let Ok(width) = console_core_number_conversion::index(check.tuple_len);
    let (values, rest) = remaining
      .split_at_checked(width)
      .ok_or(ReadError::OutOfBounds)?;
    *remaining = rest;
    let Ok(region_list) = check.regions.regions();
    let region = region_list.get({
      let Ok(region_idx_value) = region_idx.get();
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(region_idx_value);
      migrated_value
    })?;
    let scalar = region.compute_scalar_f32(check.coords);

    match crate::explicit_answers::PatternMatch::from(::core::matches!(
      f32::classify(scalar),
      ::core::num::FpCategory::Zero
    )) {
      crate::explicit_answers::PatternMatch::Matched => Ok(()),
      crate::explicit_answers::PatternMatch::Mismatched => {
        let Ok(()) = add_region_values(expected, values, RegionScalar(scalar));
        Ok(())
      }
    }
  }

  fn assert_decoded_close(actual: &[f32], expected: &[f32]) -> Result<(), Never> {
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

  fn check_decoded_tuple(check: DecodedTupleCheck<'_>) -> Result<(), ReadError> {
    let Ok(width) = console_core_number_conversion::fixed_index(check.actual.len());
    assert_eq!(width, check.tuple_len);
    let mut remaining = check.decoded;
    let mut expected = vec![0.0f32; check.actual.len()];
    let Ok(data_region_indices) = check.data.region_indices();

    for region_idx in data_region_indices {
      apply_decoded_region(check, &mut remaining, &mut expected, region_idx)?;
    }

    let Ok(()) = assert_decoded_close(check.actual, &expected);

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

  fn region_count_of(regions: &Option<SparseVariationRegionList<'_>>) -> Result<u64, Never> {
    Ok(match regions {
      Some(region_list) => {
        let Ok(count) = region_list.region_count();
        u64::from(count)
      }
      None => 0,
    })
  }

  #[derive(Clone, Copy)]
  struct ReferencePathEnv<'a> {
    outlines: &'a Outlines<'a>,
    coords: &'a [F2Dot14],
    var_store: &'a Option<MultiItemVariationStore<'a>>,
    regions: &'a Option<SparseVariationRegionList<'a>>,
    region_count: u64,
  }

  fn compare_one_transformed_component(
    env: ReferencePathEnv<'_>,
    component_2: &VarcComponent<'_>,
  ) -> Result<Flag, DrawError> {
    match crate::explicit_answers::Presence::from(component_2.transform_var_index().is_some()) {
      crate::explicit_answers::Presence::Absent => Ok(Flag::Clear),
      crate::explicit_answers::Presence::Present => {
        compare_present_transformed_component(env, component_2)
      }
    }
  }

  fn compare_present_transformed_component(
    env: ReferencePathEnv<'_>,
    component_2: &VarcComponent<'_>,
  ) -> Result<Flag, DrawError> {
    let mut transform_new = *component_2.transform();
    let mut transform_ref = *component_2.transform();
    let Ok(mut cache_new) = ScalarCache::new(env.region_count);
    let Ok(mut cache_ref) = ScalarCache::new(env.region_count);
    let mut deltas_ref = DeltaVec::new();
    let Ok(mut scratch) = Scratchpad::new();
    let store_regions = env.var_store.as_ref().zip(env.regions.as_ref());
    let applied = env.outlines.apply_transform_variations(
      TransformVariation {
        component: component_2,
        coords: env.coords,
        transform: &mut transform_new,
        store_regions,
      },
      ConditionEval {
        scalar_cache: &mut cache_new,
        scratch: &mut scratch,
      },
    );
    applied?;
    apply_transform_variations_reference(
      ReferenceVariation {
        component: component_2,
        coords: env.coords,
        transform: &mut transform_ref,
        var_store: env.var_store.as_ref(),
        regions: env.regions.as_ref(),
      },
      &mut cache_ref,
      &mut deltas_ref,
    )?;
    let Ok(()) = compare_transforms(&transform_new, &transform_ref);

    Ok(Flag::Set)
  }

  fn compare_glyph_components(
    env: ReferencePathEnv<'_>,
    glyph: &console_core_font_reading::tables::varc::VarcGlyph<'_>,
    tested: &mut u64,
  ) -> Result<(), DrawError> {
    for component in glyph.components() {
      let component_2 = component?;
      let compared = compare_one_transformed_component(env, &component_2)?;

      let Ok(()) = count_comparison(tested, compared);

      match Minimum::from(*tested >= 32) {
        Minimum::Reached => return Ok(()),
        Minimum::NotReached => {}
      }
    }

    Ok(())
  }

  fn count_comparison(tested: &mut u64, compared: Flag) -> Result<(), Never> {
    match compared {
      Flag::Set => *tested = tested.wrapping_add(1),
      Flag::Clear => {}
    }

    Ok(())
  }

  fn compare_coverage_glyphs(
    env: ReferencePathEnv<'_>,
    coverage: &console_core_font_reading::tables::layout::CoverageTable<'_>,
    tested: &mut u64,
  ) -> Result<(), DrawError> {
    for gid16 in coverage.iter() {
      let gid = GlyphId::from(gid16);
      compare_covered_glyph(env, coverage, gid, tested)?;

      match Minimum::from(*tested >= 32) {
        Minimum::Reached => return Ok(()),
        Minimum::NotReached => {}
      }
    }

    Ok(())
  }

  fn compare_covered_glyph(
    env: ReferencePathEnv<'_>,
    coverage: &console_core_font_reading::tables::layout::CoverageTable<'_>,
    gid: GlyphId,
    tested: &mut u64,
  ) -> Result<(), DrawError> {
    let coverage_index = covered_index(coverage, gid)?;
    let glyph = env.outlines.varc.glyph(coverage_index)?;
    compare_glyph_components(env, &glyph, tested)
  }

  fn covered_index(
    coverage: &console_core_font_reading::tables::layout::CoverageTable<'_>,
    gid: GlyphId,
  ) -> Result<u64, DrawError> {
    let index = coverage
      .get(gid)
      .ok_or(ReadError::MalformedData("missing fixture entry"))?;
    let Ok(coverage_index) = console_core_number_conversion::wrapped::<_, u64>(index);
    Ok(coverage_index)
  }

  #[test]
  fn apply_transform_variations_matches_reference_path()
  -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::varc::CJK_6868)?;
    apply_font(&font)
  }

  #[cfg(test)]
  fn apply_font(font: &FontRef<'_>) -> Result<(), crate::outline::error::DrawError> {
    let Ok(outlines_value) = Outlines::new(font);
    let outlines = outlines_value.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let coverage = outlines.varc.coverage()?;
    let var_store = outlines.varc.multi_var_store()?;
    let regions = var_store.as_ref().map(|s| s.region_list()).transpose()?;
    let Ok(region_count) = region_count_of(&regions);
    let Ok(coords) = sample_coords(outlines.axis_count);
    let mut tested = 0u64;
    compare_coverage_glyphs(
      ReferencePathEnv {
        outlines: &outlines,
        coords: &coords,
        var_store: &var_store,
        regions: &regions,
        region_count,
      },
      &coverage,
      &mut tested,
    )?;
    assert!(tested > 0, "expected at least one transformed component");
    Ok(())
  }

  #[test]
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
    let pen = draw_cjk_6868_path(&font, &outlines)?;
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

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The path snapshot uses the exact scratch requirement for one glyph in the embedded VARC fixture"
    )
  )]
  fn draw_cjk_6868_path(
    font: &FontRef<'_>,
    outlines: &Outlines<'_>,
  ) -> Result<Vec<PathElement>, DrawError> {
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
    outlines.draw(VarcDraw {
      outline: &outline,
      buf: &mut memory,
      size: {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      coords: &[],
      path_style: PathStyle::FreeType,
      pen: &mut pen,
    })?;

    Ok(pen)
  }
}
