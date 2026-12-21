//! Entry point to hinting algorithm.

mod edges;
mod outline;

use super::{
  QuirksMode, ScaleFlags,
  metrics::{Scale, UnscaledStyleMetrics, scale_style_metrics},
  outline::Outline,
  recorder::HintsRecorder,
  style::{GlyphStyle, ScriptGroup},
  topo::{self, Axis, Dimension},
};
use crate::explicit_answers::{Alternatives, Presence, Requirements};

#[doc = " Captures adjusted horizontal scale and outer edge positions to be used"]
#[doc = " for horizontal metrics adjustments."]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
pub(crate) struct EdgeMetrics {
  pub left_opos: i32,
  pub left_pos: i32,
  pub right_opos: i32,
  pub right_pos: i32,
}

#[derive(Copy, Clone, PartialEq, Default, Debug)]
pub(crate) struct HintedMetrics {
  pub x_scale: i32,
  #[doc = " This will be `None` when we've identified fewer than two horizontal"]
  #[doc = " edges in the outline. This will occur for empty outlines and outlines"]
  #[doc = " that are degenerate (all x coordinates have the same value, within"]
  #[doc = " a threshold). In these cases, horizontal metrics will not be adjusted."]
  pub edge_metrics: Option<EdgeMetrics>,
}

#[doc = " Applies the complete hinting process to a latin outline."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L3554>"]
pub(crate) fn hint_outline(
  outline: &mut Outline,
  metrics: &UnscaledStyleMetrics,
  scale: &Scale,
  glyph_style: Option<GlyphStyle>,
) -> Result<HintedMetrics, console_core_never::Never> {
  Ok(
    ({
      let Ok(explicit_value) = hint_outline_impl(outline, metrics, scale, glyph_style, None);
      explicit_value
    })
    .hinted_metrics,
  )
}

pub(crate) struct HintedPlan {
  pub hinted_metrics: HintedMetrics,
  pub axes: [Option<Axis>; 2],
}

pub(crate) fn hint_outline_with_recorder(
  outline: &mut Outline,
  metrics: &UnscaledStyleMetrics,
  scale: &Scale,
  glyph_style: Option<GlyphStyle>,
  recorder: &mut HintsRecorder,
) -> Result<HintedPlan, console_core_never::Never> {
  let Ok(explicit_value) =
    hint_outline_impl(outline, metrics, scale, glyph_style, Some(recorder));

  Ok(explicit_value)
}

fn hint_outline_impl(
  outline: &mut Outline,
  metrics: &UnscaledStyleMetrics,
  scale: &Scale,
  glyph_style: Option<GlyphStyle>,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<HintedPlan, console_core_never::Never> {
  let quirks = match Presence::from(recorder.is_some()) {
    Presence::Present => QuirksMode::Aot,
    Presence::Absent => QuirksMode::Jit,
  };
  let Ok(scaled_metrics) = scale_style_metrics(metrics, *scale, quirks);
  let scale_2 = &scaled_metrics.scale;
  let mut axis = Axis::default();
  let Ok(metrics_style_class) = metrics.style_class();
  let hint_top_to_bottom = metrics_style_class.script.hint_top_to_bottom;
  let Ok(()) = outline.scale(&scaled_metrics.scale);
  let mut hinted_metrics = HintedMetrics {
    x_scale: scale_2.x_scale,
    ..Default::default()
  };
  let group = metrics_style_class.script.group;
  let mut axes = [const { None }; 2];

  let [_, vertical] = &scaled_metrics.axes;

  match Requirements::from(group == ScriptGroup::Default && vertical.blues.is_empty()) {
    Requirements::Met => {
      return Ok(HintedPlan {
        hinted_metrics,
        axes,
      });
    }
    Requirements::Unmet => {}
  }

  for (((dim, scaled), unscaled), recorded_axis) in [Dimension::Horizontal, Dimension::Vertical]
    .into_iter()
    .zip(&scaled_metrics.axes)
    .zip(&metrics.axes)
    .zip(&mut axes)
  {
    let disabled = match dim {
      Dimension::Horizontal => ScaleFlags::NO_HORIZONTAL,
      Dimension::Vertical => ScaleFlags::NO_VERTICAL,
    };
    let Ok(disabled_axis) = scale_2.flags.contains(disabled);

    match disabled_axis {
      crate::explicit_answers::Membership::Included => continue,
      crate::explicit_answers::Membership::Excluded => {}
    }

    let Ok(()) = axis.reset(dim, outline.orientation);
    let Ok(()) = link_outline_segments(outline, &mut axis, scaled, unscaled, group);
    let Ok(()) = topo::compute_edges(
      &mut axis,
      scaled,
      crate::explicit_answers::HintDirection::from(hint_top_to_bottom),
      scaled_metrics.scale.y_scale,
      group,
    );

    match console_core_computer_concepts::Equality::from(dim == Dimension::Vertical) {
      console_core_computer_concepts::Equality::Equal => {
        match Alternatives::from(
          group != ScriptGroup::Default
            || match glyph_style.map(|style| {
              let Ok(is_non_base) = style.is_non_base();

              !matches!(is_non_base, crate::explicit_answers::GlyphRole::Other)
            }) {
              Some(present) => present,
              None => true,
            },
        ) {
          Alternatives::Any => {
            let Ok(()) =
              topo::compute_blue_edges(&mut axis, scale_2, &unscaled.blues, &scaled.blues, group);
          }
          Alternatives::None => {}
        }
      }
      console_core_computer_concepts::Equality::Unequal => {
        hinted_metrics.x_scale = match &scaled_metrics.axes {
          [element, ..] => element,
        }
        .scale;
      }
    }

    let Ok(()) = apply_outline_hints(
      outline,
      &mut axis,
      scaled,
      scale_2,
      group,
      crate::explicit_answers::HintDirection::from(hint_top_to_bottom),
      recorder.as_deref_mut(),
    );

    match console_core_computer_concepts::Equality::from(dim == Dimension::Horizontal) {
      console_core_computer_concepts::Equality::Equal => {
        let Ok(outer) = outer_edge_metrics(&axis);
        hinted_metrics.edge_metrics = outer;
      }
      console_core_computer_concepts::Equality::Unequal => {}
    }

    match Presence::from(recorder.is_some()) {
      Presence::Present => {
        *recorded_axis = Some(axis.clone());
      }
      Presence::Absent => {}
    }
  }

  Ok(HintedPlan {
    hinted_metrics,
    axes,
  })
}

fn link_outline_segments(
  outline: &mut Outline,
  axis: &mut Axis,
  scaled: &super::metrics::ScaledAxisMetrics,
  unscaled: &super::metrics::UnscaledAxisMetrics,
  group: ScriptGroup,
) -> Result<(), console_core_never::Never> {
  let Ok(build) = topo::compute_segments(outline, axis, group);

  match build {
    crate::explicit_answers::SegmentBuild::Incomplete => return Ok(()),
    crate::explicit_answers::SegmentBuild::Complete => {}
  }

  let Ok(max_width) = unscaled.max_width();
  topo::link_segments(outline, axis, scaled.scale, group, max_width)
}

fn outer_edge_metrics(axis: &Axis) -> Result<Option<EdgeMetrics>, console_core_never::Never> {
  Ok(match axis.edges.as_slice() {
    [left, .., right] => Some(EdgeMetrics {
      left_pos: left.pos,
      left_opos: left.opos,
      right_pos: right.pos,
      right_opos: right.opos,
    }),
    [] | [_] => None,
  })
}

fn apply_outline_hints(
  outline: &mut Outline,
  axis: &mut Axis,
  scaled: &super::ScaledAxisMetrics,
  scale_2: &Scale,
  group: ScriptGroup,
  hint_direction: crate::explicit_answers::HintDirection,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = edges::hint_edges(
    axis,
    scaled,
    group,
    scale_2,
    hint_direction,
    recorder.as_deref_mut(),
  );
  let Ok(_edge_alignment) = outline::align_edge_points(outline, axis, group, scale_2);
  let Ok(_strong_alignment) = outline::align_strong_points(outline, axis, recorder);
  let Ok(_weak_alignment) = outline::align_weak_points(outline, axis.dim);
  Ok(())
}
