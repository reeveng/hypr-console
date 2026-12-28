use alloc::vec::Vec;
use core::num::FpCategory;

use console_core_never::Never;
use console_core_paths::{IsFiniteAnswer, Scalar, ScalarProximity, ScaleFactors, StrictNum};
use console_core_single_instruction_multiple_data::Float32x4;

use crate::pipeline::RasterPipelineBuilder;
use crate::{Color, ColorSpace, GradientStop, Point, Shader, SpreadMode, Transform};

use super::gradient::{DEGENERATE_THRESHOLD, Gradient, GradientTransform, SingularTransform};

type GradientLanes = Float32x4<{ cfg!(feature = "simd") }>;

#[derive(Clone, PartialEq, Debug)]
pub struct LinearGradient {
  pub(crate) base: Gradient,
}

impl LinearGradient {
  #[expect(
    clippy::new_ret_no_self,
    reason = "a degenerate gradient can be represented by a solid-color shader"
  )]
  pub fn new(
    start: Point,
    end: Point,
    stops: Vec<GradientStop>,
    mode: SpreadMode,
    transform: Transform,
  ) -> Result<Option<Shader<'static>>, Never> {
    let last = match stops.as_slice() {
      [] => return Ok(None),
      [stop] => return Ok(Some(Shader::SolidColor(stop.color))),
      [_, .., stop] => stop,
    };
    let mut direction = end - start;
    let Ok(length) = direction.length();

    match IsFiniteAnswer::from(length.is_finite()) {
      IsFiniteAnswer::Yes => {}
      IsFiniteAnswer::No => return Ok(None),
    }

    match length.is_nearly_zero_within_tolerance(DEGENERATE_THRESHOLD) {
      ScalarProximity::WithinTolerance => {
        let Ok(color) = Self::from_within_tolerance(&stops, mode, last);

        return Ok(color.map(Shader::SolidColor));
      }
      ScalarProximity::OutsideTolerance => {}
    }

    let valid_transform = match GradientTransform::checked(transform) {
      Ok(invertible) => invertible,
      Err(SingularTransform) => return Ok(None),
    };

    let reciprocal = match length.classify() {
      FpCategory::Zero => 0.0,
      FpCategory::Nan | FpCategory::Infinite | FpCategory::Subnormal | FpCategory::Normal => {
        length.invert()
      }
    };
    let Ok(()) = direction.scale(reciprocal);
    let sin = -direction.y;
    let cos = direction.x;
    let inverse_cos = 1.0 - cos;
    let Ok(rotation) = Transform::from_row(
      cos,
      sin,
      -sin,
      cos,
      sin * start.y + inverse_cos * start.x,
      -sin * start.x + inverse_cos * start.y,
    );
    let Ok(translated) = rotation.post_translate_by(Point {
      x: -start.x,
      y: -start.y,
    });
    let Ok(unit) = translated.post_scale_by(ScaleFactors {
      x: reciprocal,
      y: reciprocal,
    });
    let Ok(gradient) = Gradient::new(stops, mode, valid_transform, unit);

    Ok(gradient.map(|base| Shader::LinearGradient(Self { base })))
  }

  fn from_within_tolerance(
    stops: &[GradientStop],
    mode: SpreadMode,
    last: &GradientStop,
  ) -> Result<Option<Color>, Never> {
    match mode {
      SpreadMode::Pad => Ok(Some(last.color)),
      SpreadMode::Reflect | SpreadMode::Repeat => average_gradient_color(stops),
    }
  }

  pub(crate) fn is_opaque(&self) -> Result<crate::IsOpaqueAnswer, Never> {
    Ok(self.base.opacity)
  }

  pub(crate) fn push_stages(
    &self,
    cs: ColorSpace,
    pipeline: &mut RasterPipelineBuilder,
  ) -> Result<crate::PushStagesAnswer, Never> {
    self.base.push_stages(pipeline, cs, &|_| {}, &|_| {})
  }
}

fn load_color(color: Color) -> Result<GradientLanes, Never> {
  let Ok(red) = color.red();
  let Ok(green) = color.green();
  let Ok(blue) = color.blue();
  let Ok(alpha) = color.alpha();

  Ok(GradientLanes::from([red, green, blue, alpha]))
}

fn average_gradient_color(points: &[GradientStop]) -> Result<Option<Color>, Never> {
  let (first, last) = match points {
    [] => return Ok(None),
    [stop] => return Ok(Some(stop.color)),
    [start, .., end] => (start, end),
  };
  average_gradient_color_from_rgba(points, first, last)
}

fn average_gradient_color_from_rgba(
  points: &[GradientStop],
  first: &GradientStop,
  last: &GradientStop,
) -> Result<Option<Color>, Never> {
  let Ok(mut blend) = GradientLanes::splat(0.0);
  let Ok(half) = GradientLanes::splat(0.5);

  for [start, end] in points.array_windows::<2>() {
    let Ok(start_color) = load_color(start.color);
    let Ok(end_color) = load_color(end.color);
    let Ok(width) = GradientLanes::splat(end.position.get() - start.position.get());
    blend += half * width * (end_color + start_color);
  }

  match ::core::cmp::PartialOrd::partial_cmp(&(first.position.get()), &(0.0)) {
    Some(::core::cmp::Ordering::Greater) => {
      let Ok(color) = load_color(first.color);
      let Ok(coverage) = GradientLanes::splat(first.position.get());
      blend += coverage * color;
    }
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  match ::core::cmp::PartialOrd::partial_cmp(&(last.position.get()), &(1.0)) {
    Some(::core::cmp::Ordering::Less) => {
      let Ok(color) = load_color(last.color);
      let Ok(one) = GradientLanes::splat(1.0);
      let Ok(coverage) = GradientLanes::splat(last.position.get());
      blend += (one - coverage) * color;
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  let [red, green, blue, alpha]: [f32; 4] =
    <_ as ::core::convert::Into<[::core::primitive::f32; 4]>>::into(blend);

  Color::from_rgba(red, green, blue, alpha)
}
