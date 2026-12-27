//! A collection of SVG filters.

use console_core_paths::StrictNum;
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;

use console_core_finite_numbers::PositiveF32;
use console_core_never::Never;
use console_core_scalable_vector_graphics_values::{AspectRatio, Length, LengthUnit};

use crate::{
  ApproxZeroUlps, Color, Group, Node, NonEmptyString, NonZeroF32, NonZeroRect, Opacity, Size,
  Units,
  filter::{self, *},
};

use super::OptionLog;
use super::converter::{self, SvgColorExt};
use super::paint_server::{convert_units, resolve_number};
use super::svgtree::{AId, EId, FromValue, SvgNode};

impl<'a, 'input: 'a> FromValue<'a, 'input> for filter::ColorInterpolation {
  fn parse(_: SvgNode, _: AId, value: &str) -> Option<Self> {
    match value {
      "sRGB" => Some(filter::ColorInterpolation::SRGB),
      "linearRGB" => Some(filter::ColorInterpolation::LinearRGB),
      _ => None,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter references are resolved under the element guard, and feImage targets enter it again"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
pub(crate) fn convert(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<Vec<Arc<Filter>>, FilterReferenceFault> {

  let Ok(attribute) = node.attribute::<&str>(AId::Filter);

  match attribute {
    Some(source) => convert_filter_source(node, source, state, object_bbox, cache),
    None => Ok(Vec::new()),
  }
}

#[derive(Clone, Copy)]
struct FilterBuild<'a, 'input, 'state> {
  node: SvgNode<'a, 'input>,
  source: &'a str,
  state: &'state converter::State<'state>,
  object_bbox: Option<NonZeroRect>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter references are resolved under the element guard, and feImage targets enter it again"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
fn convert_filter_source(
  node: SvgNode,
  source: &str,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<Vec<Arc<Filter>>, FilterReferenceFault> {
  use console_core_scalable_vector_graphics_values::FilterValueListParser;

  let mut invalid_reference = None;
  let mut filters = Vec::new();
  let build = FilterBuild {
    node,
    source,
    state,
    object_bbox,
  };

  for parsed in FilterValueListParser::from(source) {
    let Ok(keep_going) = apply_parsed_filter(build, parsed, &mut filters, &mut invalid_reference, cache);

    match keep_going {
      crate::Presence::Present => {}
      crate::Presence::Absent => return Ok(Vec::new()),
    }
  }

  match (crate::Presence::from(filters.is_empty()), invalid_reference) {
    (crate::Presence::Present, Some(fault)) => Err(fault),
    (crate::Presence::Present, None) | (crate::Presence::Absent, _) => Ok(filters),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter references are resolved under the element guard, and feImage targets enter it again"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
fn apply_parsed_filter(
  build: FilterBuild<'_, '_, '_>,
  parsed: Result<
    console_core_scalable_vector_graphics_values::FilterValue<'_>,
    console_core_scalable_vector_graphics_values::FilterValueListParserError,
  >,
  filters: &mut Vec<Arc<Filter>>,
  invalid_reference: &mut Option<FilterReferenceFault>,
  cache: &mut converter::Cache,
) -> Result<crate::Presence, Never> {
  match parsed {
    Ok(value) => apply_filter_value(build, value, filters, invalid_reference, cache),
    Err(problem) => {
      console_core_logging::warn!("Ignoring malformed SVG filter {:?}: {problem}", build.source);

      Ok(crate::Presence::Absent)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter references are resolved under the element guard, and feImage targets enter it again"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
fn apply_filter_value(
  build: FilterBuild<'_, '_, '_>,
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
  filters: &mut Vec<Arc<Filter>>,
  invalid_reference: &mut Option<FilterReferenceFault>,
  cache: &mut converter::Cache,
) -> Result<crate::Presence, Never> {
  let Ok(operation) = filter_operation(value, build.node, build.state);

  match operation {
    FilterOperation::Reference(id) => {
      apply_filter_reference(build, id, filters, invalid_reference, cache)
    }
    FilterOperation::Primitive(kind) => apply_filter_primitive(build, kind, filters, cache),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter references are resolved under the element guard, and feImage targets enter it again"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
fn apply_filter_reference(
  build: FilterBuild<'_, '_, '_>,
  id: &str,
  filters: &mut Vec<Arc<Filter>>,
  invalid_reference: &mut Option<FilterReferenceFault>,
  cache: &mut converter::Cache,
) -> Result<crate::Presence, Never> {
  match resolve_filter_reference(build.node, id, build.state, build.object_bbox, cache) {
    Ok(filter) => filters.push(filter),
    Err(fault) => {
      let _first_fault = invalid_reference.get_or_insert(fault);
    }
  }

  Ok(crate::Presence::Present)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the definition table reuse immutable compiled filter primitives"
  )
)]
fn apply_filter_primitive(
  build: FilterBuild<'_, '_, '_>,
  kind: Kind,
  filters: &mut Vec<Arc<Filter>>,
  cache: &mut converter::Cache,
) -> Result<crate::Presence, Never> {
  let Ok(filter) = filter_for_function(build.node, kind, build.object_bbox, cache);
  filters.extend(filter);

  Ok(crate::Presence::Present)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FilterReferenceFault {
  UnknownId,
  EmptyDefinition,
  InvalidRegion,
  MissingId,
}

#[expect(
  clippy::large_enum_variant,
  reason = "A single temporary primitive moves directly into its filter without a separate allocation"
)]
enum FilterOperation<'a> {
  Reference(&'a str),
  Primitive(Kind),
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "CSS filter amounts are dimensionless factors after percentage normalization"
  )
)]
struct FilterAmount(f64);

fn filter_operation<'a>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'a>,
  node: SvgNode,
  state: &converter::State,
) -> Result<FilterOperation<'a>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Blur(std_dev) => {
      primitive_operation(convert_blur_function(node, std_dev, state))
    }
    FilterValue::DropShadow {
      color,
      dx,
      dy,
      std_dev,
    } => primitive_operation(convert_drop_shadow_function(
      DropShadowFunction {
        node,
        color,
        dx,
        dy,
        std_dev,
      },
      state,
    )),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_) => filter_operation_from_contrast(value, node, state),
  }
}

fn primitive_operation(kind: Result<Kind, Never>) -> Result<FilterOperation<'static>, Never> {
  let Ok(kind_2) = kind;

  Ok(FilterOperation::Primitive(kind_2))
}

fn filter_operation_from_contrast<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_) => filter_operation_from_opacity(value, node, state),
  }
}

fn filter_operation_from_opacity<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_) => recovered_filter_operation(value, node, state),
  }
}

fn recovered_filter_operation<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Blur(std_dev) => {
      primitive_operation(convert_blur_function(node, std_dev, state))
    }
    FilterValue::DropShadow {
      color,
      dx,
      dy,
      std_dev,
    } => primitive_operation(convert_drop_shadow_function(
      DropShadowFunction {
        node,
        color,
        dx,
        dy,
        std_dev,
      },
      state,
    )),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_) => recovered_filter_operation_rest(value, node, state),
  }
}

fn recovered_filter_operation_rest<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_) => recovered_filter_operation_end(value, node, state),
  }
}

fn recovered_filter_operation_end<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_) => recovered_filter_operation_tail(value, node, state),
  }
}

fn recovered_filter_operation_tail<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_) => recovered_filter_operation_last(value, node, state),
  }
}

fn recovered_filter_operation_last<'value>(
  value: console_core_scalable_vector_graphics_values::FilterValue<'value>,
  node: SvgNode<'_, '_>,
  state: &converter::State<'_>,
) -> Result<FilterOperation<'value>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Blur(std_dev) => {
      primitive_operation(convert_blur_function(node, std_dev, state))
    }
    FilterValue::DropShadow {
      color,
      dx,
      dy,
      std_dev,
    } => primitive_operation(convert_drop_shadow_function(
      DropShadowFunction {
        node,
        color,
        dx,
        dy,
        std_dev,
      },
      state,
    )),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_) => recovered_filter_operation_close(value),
  }
}

fn recovered_filter_operation_close(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_) => recovered_filter_operation_done(value),
  }
}

fn recovered_filter_operation_done(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_) => recovered_filter_operation_final(value),
  }
}

fn recovered_filter_operation_final(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_filter_operation_remain(value),
  }
}

fn recovered_filter_operation_remain(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_) => recovered_filter_operation_sepia(value),
  }
}

fn recovered_filter_operation_sepia(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_contrast_only(value),
  }
}

fn recovered_contrast_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_) => recovered_opacity_only(value),
  }
}

fn recovered_opacity_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match crate::Presence::from(matches!(value, FilterValue::Opacity(_))) {
    crate::Presence::Present => match value {
      FilterValue::Opacity(amount) => {
        primitive_operation(convert_opacity_function(FilterAmount(amount)))
      }
      FilterValue::Blur(_)
      | FilterValue::DropShadow { .. }
      | FilterValue::Brightness(_)
      | FilterValue::Contrast(_)
      | FilterValue::Grayscale(_)
      | FilterValue::HueRotate(_)
      | FilterValue::Invert(_)
      | FilterValue::Sepia(_)
      | FilterValue::Saturate(_)
      | FilterValue::Url(_) => primitive_operation(convert_opacity_function(FilterAmount(1.0))),
    },
    crate::Presence::Absent => recovered_non_opacity(value),
  }
}

fn recovered_non_opacity(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_) => recovered_blur_only(value),
  }
}

fn recovered_blur_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_) => recovered_named_amount(value),
  }
}

fn recovered_named_amount(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_) => recovered_brightness_only(value),
  }
}

fn recovered_brightness_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_invert_only(value),
  }
}

fn recovered_invert_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_) => recovered_url_only(value),
  }
}

fn recovered_url_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_hue_only(value),
  }
}

fn recovered_hue_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_) => recovered_sat_only(value),
  }
}

fn recovered_sat_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_gray_only(value),
  }
}

fn recovered_gray_only(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_) => recovered_sat_url(value),
  }
}

fn recovered_sat_url(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(_)
    | FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_hue_invert(value),
  }
}

fn recovered_hue_invert(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_) => recovered_url_brightness(value),
  }
}

fn recovered_url_brightness(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_invert_opacity(value),
  }
}

fn recovered_invert_opacity(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_) => recovered_amount_rest(value),
  }
}

fn recovered_amount_rest(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_plain_amounts(value),
  }
}

fn recovered_plain_amounts(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_)
    | FilterValue::Invert(_) => recovered_unreachable_amounts(value),
  }
}

fn recovered_unreachable_amounts(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Brightness(amount) => {
      primitive_operation(convert_brightness_function(FilterAmount(amount)))
    }
    FilterValue::Contrast(amount) => {
      primitive_operation(convert_contrast_function(FilterAmount(amount)))
    }
    FilterValue::Grayscale(amount) => {
      primitive_operation(convert_grayscale_function(FilterAmount(amount)))
    }
    FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
    FilterValue::Invert(_)
    | FilterValue::Opacity(_)
    | FilterValue::Sepia(_)
    | FilterValue::Saturate(_)
    | FilterValue::Url(_)
    | FilterValue::Blur(_)
    | FilterValue::DropShadow { .. } => recovered_invert_amount(value),
  }
}

fn recovered_invert_amount(
  value: console_core_scalable_vector_graphics_values::FilterValue<'_>,
) -> Result<FilterOperation<'_>, Never> {
  use console_core_scalable_vector_graphics_values::FilterValue;

  match value {
    FilterValue::Invert(amount) => {
      primitive_operation(convert_invert_function(FilterAmount(amount)))
    }
    FilterValue::Opacity(amount) => {
      primitive_operation(convert_opacity_function(FilterAmount(amount)))
    }
    FilterValue::Sepia(amount) => {
      primitive_operation(convert_sepia_function(FilterAmount(amount)))
    }
    FilterValue::Saturate(amount) => {
      primitive_operation(convert_saturate_function(FilterAmount(amount)))
    }
    FilterValue::Url(id) => Ok(FilterOperation::Reference(id)),
    FilterValue::Blur(_)
    | FilterValue::DropShadow { .. }
    | FilterValue::Brightness(_)
    | FilterValue::Contrast(_)
    | FilterValue::Grayscale(_)
    | FilterValue::HueRotate(_) => match value {
      FilterValue::Brightness(amount) => {
        primitive_operation(convert_brightness_function(FilterAmount(amount)))
      }
      FilterValue::Contrast(amount) => {
        primitive_operation(convert_contrast_function(FilterAmount(amount)))
      }
      FilterValue::Grayscale(amount) => {
        primitive_operation(convert_grayscale_function(FilterAmount(amount)))
      }
      FilterValue::HueRotate(angle) => primitive_operation(convert_hue_rotate_function(angle)),
      FilterValue::Invert(_)
      | FilterValue::Opacity(_)
      | FilterValue::Sepia(_)
      | FilterValue::Saturate(_)
      | FilterValue::Url(_)
      | FilterValue::Blur(_)
      | FilterValue::DropShadow { .. } => {
        primitive_operation(convert_invert_function(FilterAmount(1.0)))
      }
    },
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The assembled filter definition is immutable once published to groups and writer tables"
  )
)]
fn filter_for_function(
  node: SvgNode,
  kind: Kind,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<Option<Arc<Filter>>, Never> {
  match object_bbox {
    Some(bounds) => function_filter_in_bounds(kind, bounds, cache),
    None => {
      let Ok(id) = node.element_id();
      console_core_logging::warn!("Skipping SVG filter with invalid region for {id:?}");

      Ok(None)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The assembled filter definition is immutable once published to groups and writer tables"
  )
)]
fn function_filter_in_bounds(
  kind: Kind,
  bounds: NonZeroRect,
  cache: &mut converter::Cache,
) -> Result<Option<Arc<Filter>>, Never> {
  let Ok(rect) = function_filter_region(&kind);

  match rect {
    Some(region) => mapped_function_filter(kind, region, bounds, cache),
    None => Ok(None),
  }
}

fn function_filter_region(kind: &Kind) -> Result<Option<NonZeroRect>, Never> {
  match kind {
    Kind::DropShadow(_) | Kind::GaussianBlur(_) => NonZeroRect::from_xywh(-0.5, -0.5, 2.0, 2.0),
    Kind::Blend(_)
    | Kind::ColorMatrix(_)
    | Kind::ComponentTransfer(_)
    | Kind::Composite(_)
    | Kind::ConvolveMatrix(_)
    | Kind::DiffuseLighting(_)
    | Kind::DisplacementMap(_)
    | Kind::Flood(_)
    | Kind::Image(_)
    | Kind::Merge(_)
    | Kind::Morphology(_)
    | Kind::Offset(_)
    | Kind::SpecularLighting(_)
    | Kind::Tile(_)
    | Kind::Turbulence(_) => NonZeroRect::from_xywh(-0.1, -0.1, 1.2, 1.2),
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The assembled filter definition is immutable once published to groups and writer tables"
  )
)]
fn mapped_function_filter(
  kind: Kind,
  region: NonZeroRect,
  bounds: NonZeroRect,
  cache: &mut converter::Cache,
) -> Result<Option<Arc<Filter>>, Never> {
  let Ok(mapped) = region.bbox_transform(bounds);

  match mapped {
    Some(rect) => published_function_filter(kind, rect, cache),
    None => Ok(None),
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The assembled filter definition is immutable once published to groups and writer tables"
  )
)]
fn published_function_filter(
  kind: Kind,
  rect: NonZeroRect,
  cache: &mut converter::Cache,
) -> Result<Option<Arc<Filter>>, Never> {
  let Ok(id) = cache.gen_filter_id();

  Ok(Some(Arc::new(Filter {
    id,
    rect,
    primitives: vec![Primitive {
      rect,
      color_interpolation: ColorInterpolation::SRGB,
      result: "result".to_owned(),
      kind,
    }],
  })))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target goes through the same guard as other SVG drawing nodes"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The same immutable filter definition can belong to more than one drawing group"
  )
)]
fn resolve_filter_reference(
  node: SvgNode,
  id: &str,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let Ok(document) = node.document();
  let Ok(reference) = document.element_by_id(id);
  let definition = reference.ok_or(FilterReferenceFault::UnknownId)?;

  convert_url(definition, state, object_bbox, cache)
}

fn filter_definition_region(
  node: SvgNode,
  units: Units,
  state: &converter::State,
  bbox: Option<NonZeroRect>,
) -> Result<NonZeroRect, FilterReferenceFault> {
  let Ok(offset) = Length::new(-10.0, LengthUnit::Percent);
  let Ok(extent) = Length::new(120.0, LengthUnit::Percent);
  let Ok(x) = resolve_number(node, AId::X, units, state, offset);
  let Ok(y) = resolve_number(node, AId::Y, units, state, offset);
  let Ok(width) = resolve_number(node, AId::Width, units, state, extent);
  let Ok(height) = resolve_number(node, AId::Height, units, state, extent);
  let Ok(candidate) = NonZeroRect::from_xywh(x, y, width, height);
  let region = match candidate {
    Some(region) => region,
    None => {
      let Ok(id) = node.element_id();
      console_core_logging::warn!("SVG filter {id:?} has an invalid region");

      return Err(FilterReferenceFault::InvalidRegion);
    }
  };

  match (units, bbox) {
    (Units::UserSpaceOnUse, _) => Ok(region),
    (Units::ObjectBoundingBox, Some(bounds)) => {
      let Ok(mapped) = region.bbox_transform(bounds);

      mapped.ok_or(FilterReferenceFault::InvalidRegion)
    }
    (Units::ObjectBoundingBox, None) => {
      console_core_logging::warn!("SVG filter on a shape with empty bounds");

      Err(FilterReferenceFault::InvalidRegion)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter child references can reenter the converter only through a guarded feImage target"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The resolved filter cache preserves the identity of each immutable filter definition"
  )
)]
fn convert_url(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let Ok(units) = convert_units(node, AId::FilterUnits, Units::ObjectBoundingBox);
  let Ok(primitive_units) = convert_units(node, AId::PrimitiveUnits, Units::UserSpaceOnUse);
  let reuse = converter::DefinitionReuse::from(
    units == Units::UserSpaceOnUse && primitive_units == Units::UserSpaceOnUse,
  );

  match reuse {
    converter::DefinitionReuse::Shared => shared_filter_url(
      FilterUrl {
        node,
        state,
        object_bbox,
        units,
        primitive_units,
        reuse,
      },
      cache,
    ),
    converter::DefinitionReuse::PerObject => compiled_filter_url(
      FilterUrl {
        node,
        state,
        object_bbox,
        units,
        primitive_units,
        reuse,
      },
      cache,
    ),
  }
}

struct FilterUrl<'a, 'input, 'state> {
  node: SvgNode<'a, 'input>,
  state: &'state converter::State<'state>,
  object_bbox: Option<NonZeroRect>,
  units: Units,
  primitive_units: Units,
  reuse: converter::DefinitionReuse,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The resolved filter cache preserves the identity of each immutable filter definition"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The feImage target that can reference this filter enters the conversion depth guard in convert_element"
  )
)]
fn shared_filter_url(
  query: FilterUrl<'_, '_, '_>,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let Ok(element_id) = query.node.element_id();

  match cache.filters.get(element_id) {
    Some(filter) => Ok(Arc::clone(filter)),
    None => compiled_filter_url(query, cache),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter child references can reenter the converter only through a guarded feImage target"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The resolved filter cache preserves the identity of each immutable filter definition"
  )
)]
fn compiled_filter_url(
  query: FilterUrl<'_, '_, '_>,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let rect = filter_definition_region(query.node, query.units, query.state, query.object_bbox)?;
  let Ok(found) = find_filter_with_primitives(query.node);

  match found {
    Some(node_with_primitives) => collected_filter_url(query, node_with_primitives, rect, cache),
    None => Err(FilterReferenceFault::EmptyDefinition),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter child references can reenter the converter only through a guarded feImage target"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The published filter is shared by the definition cache and every group referencing its URL"
  )
)]
fn collected_filter_url(
  query: FilterUrl<'_, '_, '_>,
  node_with_primitives: SvgNode,
  rect: NonZeroRect,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let Ok(primitives) = collect_children(
    FilterCollect {
      filter: node_with_primitives,
      units: query.primitive_units,
      state: query.state,
      object_bbox: query.object_bbox,
      filter_region: rect,
    },
    cache,
  );

  match crate::Presence::from(primitives.is_empty()) {
    crate::Presence::Present => Err(FilterReferenceFault::EmptyDefinition),
    crate::Presence::Absent => stored_filter_url(query, rect, primitives, cache),
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The resolved filter cache preserves the identity of each immutable filter definition"
  )
)]
fn stored_filter_url(
  query: FilterUrl<'_, '_, '_>,
  rect: NonZeroRect,
  primitives: Vec<Primitive>,
  cache: &mut converter::Cache,
) -> Result<Arc<Filter>, FilterReferenceFault> {
  let Ok(element_id) = query.node.element_id();
  let Ok(non_empty_string) = NonEmptyString::new(element_id.to_string());
  let id = non_empty_string.ok_or(FilterReferenceFault::MissingId)?;
  let Ok(id_2) = reused_filter_id(id, query.reuse, cache);
  let Ok(name) = id_2.get();
  let id_copy = name.to_string();
  let filter = Arc::new(Filter {
    id: id_2,
    rect,
    primitives,
  });

  cache.filters.insert(id_copy, Arc::clone(&filter));

  Ok(filter)
}

fn reused_filter_id(
  id: NonEmptyString,
  reuse: converter::DefinitionReuse,
  cache: &mut converter::Cache,
) -> Result<NonEmptyString, Never> {
  match reuse {
    converter::DefinitionReuse::PerObject => renamed_filter_id(id, cache),
    converter::DefinitionReuse::Shared => Ok(id),
  }
}

fn renamed_filter_id(
  id: NonEmptyString,
  cache: &mut converter::Cache,
) -> Result<NonEmptyString, Never> {
  let Ok(name) = id.get();

  match crate::Presence::from(cache.filters.contains_key(name)) {
    crate::Presence::Present => cache.gen_filter_id(),
    crate::Presence::Absent => Ok(id),
  }
}

fn find_filter_with_primitives<'a>(
  node: SvgNode<'a, 'a>,
) -> Result<Option<SvgNode<'a, 'a>>, Never> {
  let Ok(links) = node.href_iter();

  for link in links {
    let Ok(tag) = link.tag_name();

    match tag {
      Some(EId::Filter) => {}
      Some(_) | None => {
        let Ok(id) = node.element_id();
        console_core_logging::warn!("Filter {id:?} cannot inherit primitives from {tag:?}");
        return Ok(None);
      }
    }

    match link.has_children() {
      Ok(crate::Presence::Present) => return Ok(Some(link)),
      Ok(crate::Presence::Absent) => {}
    }
  }

  Ok(None)
}

struct FilterResults {
  names: HashSet<String>,
  idx: u64,
}

#[derive(Clone, Copy)]
struct FilterCollect<'a, 'input, 'state> {
  filter: SvgNode<'a, 'input>,
  units: Units,
  state: &'state converter::State<'state>,
  object_bbox: Option<NonZeroRect>,
  filter_region: NonZeroRect,
}

enum ChildStep {
  Added(Primitive),
  Skipped,
  Stopped,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target enters the depth guard in convert_element"
  )
)]
fn collect_children(
  walk: FilterCollect<'_, '_, '_>,
  cache: &mut converter::Cache,
) -> core::result::Result<Vec<Primitive>, console_core_never::Never> {
  let Ok(scale) = filter_scale(walk.units, walk.object_bbox);

  match scale {
    Some(scale_2) => collect_scaled_children(walk, scale_2, cache),
    None => Ok(Vec::new()),
  }
}

fn filter_scale(units: Units, object_bbox: Option<NonZeroRect>) -> Result<Option<Size>, Never> {
  match units {
    Units::ObjectBoundingBox => bounding_box_scale(object_bbox),
    Units::UserSpaceOnUse => unit_scale(),
  }
}

fn bounding_box_scale(object_bbox: Option<NonZeroRect>) -> Result<Option<Size>, Never> {
  match object_bbox {
    Some(object_bbox_2) => {
      let Ok(size) = object_bbox_2.size();

      Ok(Some(size))
    }
    None => Ok(None),
  }
}

fn unit_scale() -> Result<Option<Size>, Never> {
  let Ok(size) = Size::from_wh(1.0, 1.0);

  Ok(size)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target enters the depth guard in convert_element"
  )
)]
fn collect_scaled_children(
  walk: FilterCollect<'_, '_, '_>,
  scale: Size,
  cache: &mut converter::Cache,
) -> Result<Vec<Primitive>, Never> {
  let mut primitives = Vec::new();
  let mut results = FilterResults {
    names: HashSet::new(),
    idx: 1,
  };
  let Ok(children) = walk.filter.children();

  for child in children {
    let Ok(step) = collect_one_child(
      ChildWalk {
        walk,
        scale,
        child,
        primitives: &primitives,
        results: &mut results,
      },
      cache,
    );

    match step {
      ChildStep::Added(primitive) => primitives.push(primitive),
      ChildStep::Skipped => {}
      ChildStep::Stopped => break,
    }
  }

  Ok(primitives)
}

struct ChildWalk<'a, 'input, 'state, 'walk> {
  walk: FilterCollect<'a, 'input, 'state>,
  scale: Size,
  child: SvgNode<'a, 'input>,
  primitives: &'walk [Primitive],
  results: &'walk mut FilterResults,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The feImage target that can reference this filter enters the conversion depth guard in convert_element"
  )
)]
fn collect_one_child(
  child_walk: ChildWalk<'_, '_, '_, '_>,
  cache: &mut converter::Cache,
) -> Result<ChildStep, Never> {
  let Ok(child_tag_name) = child_walk.child.tag_name();

  match child_tag_name {
    Some(tag_name) => tagged_filter_child(child_walk, tag_name, cache),
    None => Ok(ChildStep::Skipped),
  }
}

struct PrimitiveDraw<'a, 'input, 'state, 'cache, 'data> {
  child: SvgNode<'a, 'input>,
  scale: Size,
  primitives: &'a [Primitive],
  filter_subregion: NonZeroRect,
  state: &'state converter::State<'state>,
  cache: &'cache mut converter::Cache<'data>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target enters the depth guard in convert_element"
  )
)]
fn tagged_filter_child(
  child_walk: ChildWalk<'_, '_, '_, '_>,
  tag_name: EId,
  cache: &mut converter::Cache,
) -> Result<ChildStep, Never> {
  let Ok(region) = resolve_primitive_region(PrimitiveRegion {
    fe: child_walk.child,
    kind: tag_name,
    units: child_walk.walk.units,
    state: child_walk.walk.state,
    bbox: child_walk.walk.object_bbox,
    region: child_walk.walk.filter_region,
  });

  match region {
    Some(filter_subregion) => drawn_filter_child(
      PrimitiveDraw {
        child: child_walk.child,
        scale: child_walk.scale,
        primitives: child_walk.primitives,
        filter_subregion,
        state: child_walk.walk.state,
        cache,
      },
      tag_name,
      child_walk.results,
    ),
    None => Ok(ChildStep::Stopped),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target enters the depth guard in convert_element"
  )
)]
fn drawn_filter_child(
  draw: PrimitiveDraw<'_, '_, '_, '_, '_>,
  tag_name: EId,
  results: &mut FilterResults,
) -> Result<ChildStep, Never> {
  let child = draw.child;
  let filter_subregion = draw.filter_subregion;
  let Ok(kind) = primitive_kind(draw, tag_name);

  match kind {
    Some(kind_2) => stored_filter_child(child, filter_subregion, kind_2, results),
    None => Ok(ChildStep::Skipped),
  }
}

fn stored_filter_child(
  child: SvgNode,
  filter_subregion: NonZeroRect,
  kind: Kind,
  results: &mut FilterResults,
) -> Result<ChildStep, Never> {
  let Ok(find_attribute) = child.find_attribute(AId::ColorInterpolationFilters);
  let color_interpolation = match find_attribute {
    Some(color_space) => color_space,
    None => ColorInterpolation::default(),
  };
  let Ok(result) = gen_result(child, results);

  Ok(ChildStep::Added(Primitive {
    rect: filter_subregion,
    color_interpolation,
    result,
    kind,
  }))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A filter image target enters the depth guard in convert_element"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "All tags outside the supported SVG filter primitive subset follow the same diagnostic path"
  )
)]
fn primitive_kind(
  draw: PrimitiveDraw<'_, '_, '_, '_, '_>,
  tag_name: EId,
) -> Result<Option<Kind>, Never> {
  match tag_name {
    EId::FeDropShadow => {
      let Ok(kind) = convert_drop_shadow(draw.child, draw.scale, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeGaussianBlur => {
      let Ok(kind) = convert_gaussian_blur(draw.child, draw.scale, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeOffset => {
      let Ok(kind) = convert_offset(draw.child, draw.scale, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeBlend => {
      let Ok(kind) = convert_blend(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeFlood => {
      let Ok(kind) = convert_flood(draw.child);

      Ok(Some(kind))
    }
    EId::FeComposite => {
      let Ok(kind) = convert_composite(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeMerge => {
      let Ok(kind) = convert_merge(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeTile => {
      let Ok(kind) = convert_tile(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeImage => {
      let Ok(kind) = convert_image(draw.child, draw.filter_subregion, draw.state, draw.cache);

      Ok(Some(kind))
    }
    EId::FeComponentTransfer => {
      let Ok(kind) = convert_component_transfer(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeColorMatrix => {
      let Ok(kind) = convert_color_matrix(draw.child, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeConvolveMatrix => dummy_or_kind(convert_convolve_matrix(draw.child, draw.primitives)),
    EId::FeMorphology => {
      let Ok(kind) = convert_morphology(draw.child, draw.scale, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeDisplacementMap => {
      let Ok(kind) = convert_displacement_map(draw.child, draw.scale, draw.primitives);

      Ok(Some(kind))
    }
    EId::FeTurbulence => {
      let Ok(kind) = convert_turbulence(draw.child);

      Ok(Some(kind))
    }
    EId::FeDiffuseLighting => {
      dummy_or_kind(convert_diffuse_lighting(draw.child, draw.primitives))
    }
    EId::FeSpecularLighting => {
      dummy_or_kind(convert_specular_lighting(draw.child, draw.primitives))
    }
    unsupported => {
      console_core_logging::warn!("'{unsupported}' is not a valid filter primitive. Skipped.");

      Ok(None)
    }
  }
}

fn dummy_or_kind(kind: Result<Option<Kind>, Never>) -> Result<Option<Kind>, Never> {
  let Ok(kind_2) = kind;

  match kind_2 {
    Some(kind_3) => Ok(Some(kind_3)),
    None => {
      let Ok(dummy) = create_dummy_primitive();

      Ok(Some(dummy))
    }
  }
}

struct PrimitiveRegion<'a, 'input, 'state> {
  fe: SvgNode<'a, 'input>,
  kind: EId,
  units: Units,
  state: &'state converter::State<'state>,
  bbox: Option<NonZeroRect>,
  region: NonZeroRect,
}

struct PrimitiveSides {
  x: Option<f32>,
  y: Option<f32>,
  width: Option<f32>,
  height: Option<f32>,
}

fn resolve_primitive_region(
  query: PrimitiveRegion<'_, '_, '_>,
) -> Result<Option<NonZeroRect>, Never> {
  let Ok(sides) = primitive_sides(query.fe, query.units, query.state);

  match query.units {
    Units::UserSpaceOnUse => user_space_region(sides, query.region),
    Units::ObjectBoundingBox => object_box_region(sides, query),
  }
}

fn primitive_sides(
  fe: SvgNode,
  units: Units,
  state: &converter::State,
) -> Result<PrimitiveSides, Never> {
  let Ok(x) = fe.try_convert_length(AId::X, units, state);
  let Ok(y) = fe.try_convert_length(AId::Y, units, state);
  let Ok(width) = fe.try_convert_length(AId::Width, units, state);
  let Ok(height) = fe.try_convert_length(AId::Height, units, state);

  Ok(PrimitiveSides {
    x,
    y,
    width,
    height,
  })
}

fn authored_or<T>(authored: Option<T>, fallback: T) -> Result<T, Never> {
  Ok(match authored {
    Some(value) => value,
    None => fallback,
  })
}

fn user_space_region(
  sides: PrimitiveSides,
  region: NonZeroRect,
) -> Result<Option<NonZeroRect>, Never> {
  let Ok(left) = region.x();
  let Ok(top) = region.y();
  let Ok(region_width) = region.width();
  let Ok(region_height) = region.height();
  let Ok(x) = authored_or(sides.x, left);
  let Ok(y) = authored_or(sides.y, top);
  let Ok(width) = authored_or(sides.width, region_width);
  let Ok(height) = authored_or(sides.height, region_height);

  NonZeroRect::from_xywh(x, y, width, height)
}

fn object_box_region(
  sides: PrimitiveSides,
  query: PrimitiveRegion<'_, '_, '_>,
) -> Result<Option<NonZeroRect>, Never> {
  let Ok(x) = authored_or(sides.x, 0.0);
  let Ok(y) = authored_or(sides.y, 0.0);
  let Ok(width) = authored_or(sides.width, 1.0);
  let Ok(height) = authored_or(sides.height, 1.0);
  let Ok(subregion) = NonZeroRect::from_xywh(x, y, width, height);

  match subregion {
    Some(rect) => mapped_object_box(rect, query),
    None => Ok(None),
  }
}

fn mapped_object_box(
  rect: NonZeroRect,
  query: PrimitiveRegion<'_, '_, '_>,
) -> Result<Option<NonZeroRect>, Never> {
  match (query.kind, query.bbox) {
    (EId::FeFlood | EId::FeImage, Some(bounds)) => rect.bbox_transform(bounds),
    (EId::FeFlood | EId::FeImage, None) => Ok(None),
    (_, _) => query.region.bbox_transform(rect),
  }
}

#[inline(never)]
pub(crate) fn create_dummy_primitive() -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(color) = Color::black();

  Ok(Kind::Flood(Flood {
    color,
    opacity: Opacity::ZERO,
  }))
}

#[inline(never)]
fn resolve_input(
  node: SvgNode,
  aid: AId,
  primitives: &[Primitive],
) -> core::result::Result<Input, console_core_never::Never> {
  let Ok(attribute) = node.attribute(aid);
  let input = match attribute {
    Some(value) => {
      let Ok(parsed) = parse_in(value);
      parsed
    }
    None => return previous_input(primitives),
  };

  match &input {
    Input::SourceGraphic | Input::SourceAlpha => Ok(input),
    Input::Reference(name) => primitives
      .iter()
      .find(|primitive| primitive.result == *name)
      .map_or_else(|| previous_input(primitives), |_| Ok(input)),
  }
}

fn previous_input(primitives: &[Primitive]) -> Result<Input, Never> {
  match primitives.last() {
    Some(previous) => Ok(Input::Reference(previous.result.clone())),
    None => Ok(Input::SourceGraphic),
  }
}

fn parse_in(s: &str) -> core::result::Result<Input, console_core_never::Never> {
  Ok(match s {
    "SourceGraphic" => Input::SourceGraphic,
    "SourceAlpha" => Input::SourceAlpha,
    "BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint" => {
      console_core_logging::warn!("{} filter input isn't supported and not planed.", s);
      Input::SourceGraphic
    }
    _ => Input::Reference(s.to_string()),
  })
}

#[cfg_attr(
  dylint_lib = "explicit053_no_while",
  expect(
    explicit053_no_while,
    reason = "The result counter advances through a finite set of names already authored by filter primitives"
  )
)]
fn gen_result(
  node: SvgNode,
  results: &mut FilterResults,
) -> core::result::Result<String, console_core_never::Never> {
  let Ok(attribute) = node.attribute::<&str>(AId::Result);

  match attribute {
    Some(name) => {
      results.names.insert(name.to_owned());
      results.idx = results.idx.wrapping_add(1);

      return Ok(name.to_owned());
    }
    None => {}
  }

  let mut name = format!("result{}", results.idx);

  while results.names.contains(&name) {
    results.idx = results.idx.wrapping_add(1);
    name = format!("result{}", results.idx);
  }

  results.idx = results.idx.wrapping_add(1);

  Ok(name)
}

fn convert_blend(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(attribute) = fe.attribute(AId::Mode);
  let mode = match attribute {
    Some(mode) => mode,
    None => crate::BlendMode::default(),
  };
  let Ok(input1) = resolve_input(fe, AId::In, primitives);
  let Ok(input2) = resolve_input(fe, AId::In2, primitives);

  Ok(Kind::Blend(Blend {
    mode,
    input1,
    input2,
  }))
}

fn convert_color_matrix(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(authored) = convert_color_matrix_kind(fe);
  let kind = match authored {
    Some(matrix) => matrix,
    None => ColorMatrixKind::default(),
  };

  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Kind::ColorMatrix(ColorMatrix { input, kind }))
}

fn convert_color_matrix_kind(fe: SvgNode) -> Result<Option<ColorMatrixKind>, Never> {
  let Ok(kind) = fe.attribute::<&str>(AId::Type);
  let Ok(values) = fe.attribute::<Vec<f32>>(AId::Values);

  color_matrix_from_kind(kind, values)
}

fn color_matrix_from_kind(
  kind: Option<&str>,
  values: Option<Vec<f32>>,
) -> Result<Option<ColorMatrixKind>, Never> {
  match (kind, values) {
    (Some("saturate"), Some(values_2)) => saturate_matrix(values_2),
    (Some("hueRotate"), Some(values_3)) => hue_matrix(values_3),
    (Some("saturate" | "hueRotate"), None) => Ok(None),
    (Some("luminanceToAlpha"), _) => Ok(Some(ColorMatrixKind::LuminanceToAlpha)),
    (_, values_4) => remaining_color_matrix(values_4),
  }
}

fn saturate_matrix(values: Vec<f32>) -> Result<Option<ColorMatrixKind>, Never> {
  let value = match values.first() {
    Some(value) => *value,
    None => 1.0,
  };
  let Ok(factor) = crate::f32_bound(crate::UnitClamp {
    lower: 0.0,
    value,
    upper: 1.0,
  });

  Ok(PositiveF32::new(factor).map(ColorMatrixKind::Saturate))
}

fn hue_matrix(values: Vec<f32>) -> Result<Option<ColorMatrixKind>, Never> {
  let angle = match values.first() {
    Some(value) => *value,
    None => 0.0,
  };

  Ok(Some(ColorMatrixKind::HueRotate(angle)))
}

fn remaining_color_matrix(values: Option<Vec<f32>>) -> Result<Option<ColorMatrixKind>, Never> {
  match values {
    Some(matrix) => matrix_kind(matrix),
    None => Ok(None),
  }
}

fn matrix_kind(matrix: Vec<f32>) -> Result<Option<ColorMatrixKind>, Never> {
  match matrix.len().cmp(&20) {
    core::cmp::Ordering::Equal => Ok(Some(ColorMatrixKind::Matrix(matrix))),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Ok(None),
  }
}

fn convert_component_transfer(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(input) = resolve_input(fe, AId::In, primitives);
  let mut kind = ComponentTransfer {
    input,
    func_r: TransferFunction::Identity,
    func_g: TransferFunction::Identity,
    func_b: TransferFunction::Identity,
    func_a: TransferFunction::Identity,
  };

  let Ok(children) = fe.children();

  for child in children {
    let Ok(()) = apply_transfer_child(child, &mut kind);
  }

  Ok(Kind::ComponentTransfer(kind))
}

fn apply_transfer_child(child: SvgNode, kind: &mut ComponentTransfer) -> Result<(), Never> {
  let Ok(is_element) = child.is_element();

  match is_element {
    crate::NodeMatch::Matches => apply_element_transfer(child, kind),
    crate::NodeMatch::Different => Ok(()),
  }
}

fn apply_element_transfer(child: SvgNode, kind: &mut ComponentTransfer) -> Result<(), Never> {
  let Ok(function) = convert_transfer_function(child);

  match function {
    Some(function_2) => store_transfer_function(child, kind, function_2),
    None => Ok(()),
  }
}

fn store_transfer_function(
  child: SvgNode,
  kind: &mut ComponentTransfer,
  function: TransferFunction,
) -> Result<(), Never> {
  let Ok(tag_name) = child.tag_name();

  match tag_name {
    Some(EId::FeFuncR) => kind.func_r = function,
    Some(EId::FeFuncG) => kind.func_g = function,
    Some(EId::FeFuncB) => kind.func_b = function,
    Some(EId::FeFuncA) => kind.func_a = function,
    Some(_) | None => {}
  }

  Ok(())
}

fn convert_transfer_function(
  node: SvgNode,
) -> core::result::Result<Option<TransferFunction>, console_core_never::Never> {
  let Ok(attribute) = node.attribute(AId::Type);

  match attribute {
    Some(kind) => transfer_function_for(node, kind),
    None => Ok(None),
  }
}

fn transfer_function_for(node: SvgNode, kind: &str) -> Result<Option<TransferFunction>, Never> {
  match kind {
    "identity" => Ok(Some(TransferFunction::Identity)),
    "table" => table_transfer(node),
    "discrete" => discrete_transfer(node),
    "linear" => linear_transfer(node),
    _ => remaining_transfer(node, kind),
  }
}

fn remaining_transfer(node: SvgNode, kind: &str) -> Result<Option<TransferFunction>, Never> {
  match kind {
    "gamma" => gamma_transfer(node),
    _ => Ok(None),
  }
}

fn table_transfer(node: SvgNode) -> Result<Option<TransferFunction>, Never> {
  let Ok(values) = node.attribute::<Vec<f32>>(AId::TableValues);

  Ok(Some(TransferFunction::Table(match values {
    Some(values_2) => values_2,
    None => Vec::new(),
  })))
}

fn discrete_transfer(node: SvgNode) -> Result<Option<TransferFunction>, Never> {
  let Ok(values) = node.attribute::<Vec<f32>>(AId::TableValues);

  Ok(Some(TransferFunction::Discrete(match values {
    Some(values_2) => values_2,
    None => Vec::new(),
  })))
}

fn linear_transfer(node: SvgNode) -> Result<Option<TransferFunction>, Never> {
  let Ok(slope) = filter_attribute(node, AId::Slope, NumberDefault::One);
  let Ok(intercept) = filter_attribute(node, AId::Intercept, NumberDefault::Zero);

  Ok(Some(TransferFunction::Linear { slope, intercept }))
}

fn gamma_transfer(node: SvgNode) -> Result<Option<TransferFunction>, Never> {
  let Ok(amplitude) = filter_attribute(node, AId::Amplitude, NumberDefault::One);
  let Ok(exponent) = filter_attribute(node, AId::Exponent, NumberDefault::One);
  let Ok(offset) = filter_attribute(node, AId::Offset, NumberDefault::Zero);

  Ok(Some(TransferFunction::Gamma {
    amplitude,
    exponent,
    offset,
  }))
}

fn convert_composite(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(attribute) = fe.attribute(AId::Operator);
  let operator_name = match attribute {
    Some(name) => name,
    None => "over",
  };
  let Ok(operator) = composite_operator(fe, operator_name);
  let Ok(input1) = resolve_input(fe, AId::In, primitives);
  let Ok(input2) = resolve_input(fe, AId::In2, primitives);

  Ok(Kind::Composite(Composite {
    operator,
    input1,
    input2,
  }))
}

fn composite_operator(fe: SvgNode, name: &str) -> Result<CompositeOperator, Never> {
  match name {
    "in" => Ok(CompositeOperator::In),
    "out" => Ok(CompositeOperator::Out),
    "atop" => Ok(CompositeOperator::Atop),
    "xor" => Ok(CompositeOperator::Xor),
    _ => remaining_composite_operator(fe, name),
  }
}

fn remaining_composite_operator(fe: SvgNode, name: &str) -> Result<CompositeOperator, Never> {
  match name {
    "arithmetic" => arithmetic_operator(fe),
    _ => Ok(CompositeOperator::Over),
  }
}

fn arithmetic_operator(fe: SvgNode) -> Result<CompositeOperator, Never> {
  let Ok(k1) = filter_attribute(fe, AId::K1, NumberDefault::Zero);
  let Ok(k2) = filter_attribute(fe, AId::K2, NumberDefault::Zero);
  let Ok(k3) = filter_attribute(fe, AId::K3, NumberDefault::Zero);
  let Ok(k4) = filter_attribute(fe, AId::K4, NumberDefault::Zero);

  Ok(CompositeOperator::Arithmetic { k1, k2, k3, k4 })
}

fn kernel_order(
  parser: &mut console_core_scalable_vector_graphics_values::NumberListParser<'_>,
  default: i32,
) -> Result<i32, Never> {
  match parser.next() {
    Some(Ok(value)) => console_core_number_conversion::toward_zero_i32(value),
    Some(Err(problem)) => {
      console_core_logging::debug!("Invalid SVG convolution order: {problem}");
      Ok(default)
    }
    None => Ok(default),
  }
}

fn kernel_dimensions(fe: SvgNode) -> Result<crate::filter::KernelDimensions, Never> {
  let default = crate::filter::KernelDimensions {
    columns: 3,
    rows: 3,
  };
  let Ok(attribute) = fe.attribute::<&str>(AId::Order);
  let value = match attribute {
    Some(value) => value,
    None => return Ok(default),
  };
  let mut parser = console_core_scalable_vector_graphics_values::NumberListParser::from(value);
  let Ok(columns) = kernel_order(&mut parser, 3);
  let Ok(rows) = kernel_order(&mut parser, columns);

  match (columns.cmp(&0), rows.cmp(&0)) {
    (core::cmp::Ordering::Greater, core::cmp::Ordering::Greater) => {
      Ok(crate::filter::KernelDimensions {
        columns: columns.cast_unsigned(),
        rows: rows.cast_unsigned(),
      })
    }
    (_, _) => Ok(default),
  }
}

fn kernel_target(attribute: Option<f32>, order: u32) -> Result<Option<u32>, Never> {
  let value = match attribute {
    Some(position) => position,
    None => {
      let Ok(width) = console_core_number_conversion::nearest_f32_from_u64(u64::from(order));
      (width / 2.0).floor()
    }
  };
  let Ok(position) = console_core_number_conversion::toward_zero_i32(f64::from(value));

  match (position.cmp(&0), position.cmp(&order.cast_signed())) {
    (core::cmp::Ordering::Equal | core::cmp::Ordering::Greater, core::cmp::Ordering::Less) => {
      Ok(Some(position.cast_unsigned()))
    }
    (_, _) => Ok(None),
  }
}

fn convolve_kernel(fe: SvgNode) -> Result<Option<(ConvolveMatrixData, f32)>, Never> {
  let Ok(dimensions) = kernel_dimensions(fe);
  let Ok(target_x) = fe.attribute(AId::TargetX);
  let Ok(target_y) = fe.attribute(AId::TargetY);
  let Ok(column) = kernel_target(target_x, dimensions.columns);
  let Ok(row) = kernel_target(target_y, dimensions.rows);
  let location = match (column, row) {
    (Some(x), Some(y)) => crate::filter::KernelLocation { x, y },
    (_, _) => return Ok(None),
  };
  let Ok(authored_matrix) = fe.attribute::<Vec<f32>>(AId::KernelMatrix);
  let matrix = match authored_matrix {
    Some(values) => values,
    None => return Ok(None),
  };
  let sum: f32 = matrix.iter().sum();
  let rounded_sum = (sum * 1_000_000.0).round() / 1_000_000.0;
  let Ok(kernel) = ConvolveMatrixData::new(location, dimensions, matrix);

  Ok(kernel.map(|data| (data, rounded_sum)))
}

fn convert_convolve_matrix(fe: SvgNode, primitives: &[Primitive]) -> Result<Option<Kind>, Never> {
  let Ok(kernel) = convolve_kernel(fe);

  match kernel {
    Some(values) => convolve_with_kernel(fe, primitives, values),
    None => Ok(None),
  }
}

fn convolve_with_kernel(
  fe: SvgNode,
  primitives: &[Primitive],
  (matrix, sum): (ConvolveMatrixData, f32),
) -> Result<Option<Kind>, Never> {
  let Ok(authored) = fe.attribute(AId::Divisor);
  let fallback = match sum.zero_proximity(4) {
    crate::ZeroProximity::NearZero => 1.0,
    crate::ZeroProximity::Nonzero => sum,
  };
  let Ok(factor) = authored_or(authored, fallback);
  let Ok(divisor) = match factor.zero_proximity(4) {
    crate::ZeroProximity::NearZero => return Ok(None),
    crate::ZeroProximity::Nonzero => NonZeroF32::new(factor),
  };

  match divisor {
    Some(nonzero) => finished_convolve(fe, primitives, matrix, nonzero),
    None => Ok(None),
  }
}

fn finished_convolve(
  fe: SvgNode,
  primitives: &[Primitive],
  matrix: ConvolveMatrixData,
  divisor: NonZeroF32,
) -> Result<Option<Kind>, Never> {
  let Ok(authored_bias) = fe.attribute(AId::Bias);
  let bias = match authored_bias {
    Some(value) => value,
    None => 0.0,
  };
  let Ok(edge_mode) = convolve_edge(fe);
  let Ok(authored_alpha) = fe.attribute(AId::PreserveAlpha);
  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Some(Kind::ConvolveMatrix(ConvolveMatrix {
    input,
    matrix,
    divisor,
    bias,
    edge_mode,
    preserve_alpha: matches!(authored_alpha, Some("true")),
  })))
}

fn convolve_edge(fe: SvgNode) -> Result<EdgeMode, Never> {
  let Ok(authored_edge) = fe.attribute(AId::EdgeMode);

  Ok(match authored_edge {
    Some("none") => EdgeMode::None,
    Some("wrap") => EdgeMode::Wrap,
    Some(_) | None => EdgeMode::Duplicate,
  })
}

fn convert_displacement_map(
  fe: SvgNode,
  scale: Size,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(width) = scale.width();
  let Ok(height) = scale.height();
  let scale_2 = (width + height) / 2.0;
  let Ok(input1) = resolve_input(fe, AId::In, primitives);
  let Ok(input2) = resolve_input(fe, AId::In2, primitives);
  let Ok(attribute) = fe.attribute(AId::Scale);
  let authored_scale = match attribute {
    Some(present) => present,
    None => 0.0,
  };
  let Ok(x_channel_selector) = displacement_channel(fe, AId::XChannelSelector);
  let Ok(y_channel_selector) = displacement_channel(fe, AId::YChannelSelector);

  Ok(Kind::DisplacementMap(DisplacementMap {
    input1,
    input2,
    scale: authored_scale * scale_2,
    x_channel_selector,
    y_channel_selector,
  }))
}

fn displacement_channel(fe: SvgNode, attribute: AId) -> Result<ColorChannel, Never> {
  let Ok(value) = fe.attribute(attribute);
  let channel = match value {
    Some(present) => present,
    None => "A",
  };

  named_displacement_channel(channel)
}

fn named_displacement_channel(channel: &str) -> Result<ColorChannel, Never> {
  match channel {
    "R" => Ok(ColorChannel::R),
    "G" => Ok(ColorChannel::G),
    "B" => Ok(ColorChannel::B),
    _ => Ok(ColorChannel::A),
  }
}

fn convert_drop_shadow(
  fe: SvgNode,
  scale: Size,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok((std_dev_x, std_dev_y)) = convert_std_dev_attr(fe, scale, "2 2");

  let Ok(attribute) = fe.attribute(AId::FloodColor);
  let (color, opacity) = match attribute {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => {
      let Ok(black) = console_core_scalable_vector_graphics_values::Color::black();

      black
    }
  }
  .split_alpha();

  let Ok(fe_attribute) = fe.attribute::<Opacity>(AId::FloodOpacity);
  let flood_opacity = match fe_attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Opacity::ONE,
  };

  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Kind::DropShadow(DropShadow {
    input,
    offset: match resolve_filter_offset(fe, scale, console_core_paths::Point { x: 2.0, y: 2.0 }) {
      Ok(offset) => offset,
    },
    std_dev_x,
    std_dev_y,
    color,
    opacity: opacity * flood_opacity,
  }))
}

fn convert_flood(fe: SvgNode) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(attribute) = fe.attribute(AId::FloodColor);
  let (color, opacity) = match attribute {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => {
      let Ok(black) = console_core_scalable_vector_graphics_values::Color::black();

      black
    }
  }
  .split_alpha();

  let Ok(fe_attribute) = fe.attribute::<Opacity>(AId::FloodOpacity);
  let flood_opacity = match fe_attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Opacity::ONE,
  };

  Ok(Kind::Flood(Flood {
    color,
    opacity: opacity * flood_opacity,
  }))
}

fn convert_gaussian_blur(
  fe: SvgNode,
  scale: Size,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok((std_dev_x, std_dev_y)) = convert_std_dev_attr(fe, scale, "0 0");

  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Kind::GaussianBlur(GaussianBlur {
    input,
    std_dev_x,
    std_dev_y,
  }))
}

fn convert_std_dev_attr(
  fe: SvgNode,
  scale: Size,
  default: &str,
) -> core::result::Result<(PositiveF32, PositiveF32), console_core_never::Never> {
  let Ok((x, y)) = parsed_std_dev(fe, default);
  let Ok(width) = scale.width();
  let Ok(height) = scale.height();
  let Ok(horizontal) = console_core_number_conversion::nearest_f32_from_f64(x);
  let Ok(vertical) = console_core_number_conversion::nearest_f32_from_f64(y);
  let Ok(radius_x) = positive_or_zero(PositiveF32::new(horizontal * width));
  let Ok(radius_y) = positive_or_zero(PositiveF32::new(vertical * height));

  Ok((radius_x, radius_y))
}

fn parsed_std_dev(fe: SvgNode, default: &str) -> Result<(f64, f64), Never> {
  let Ok(attribute) = fe.attribute(AId::StdDeviation);
  let text = match attribute {
    Some(present) => present,
    None => default,
  };
  let mut parser = console_core_scalable_vector_graphics_values::NumberListParser::from(text);
  let Ok(n1) = filter_number(&mut parser);
  let Ok(n2) = filter_number(&mut parser);
  let Ok(n3) = filter_number(&mut parser);

  Ok(match (n1, n2, n3) {
    (Some(n1_2), Some(n2_2), None) => (n1_2, n2_2),
    (Some(n1_3), None, None) => (n1_3, n1_3),
    (_, _, _) => (0.0, 0.0),
  })
}

fn filter_number(
  parser: &mut console_core_scalable_vector_graphics_values::NumberListParser<'_>,
) -> Result<Option<f64>, Never> {
  Ok(match parser.next() {
    Some(Ok(number)) => Some(number),
    Some(Err(problem)) => {
      console_core_logging::debug!("Ignoring malformed SVG filter number: {problem}");

      None
    }
    None => None,
  })
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked image targets enter the depth guard in convert_element"
  )
)]
fn convert_image(
  fe: SvgNode,
  filter_subregion: NonZeroRect,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Kind, console_core_never::Never> {
  Ok({
    let Ok(explicit_value) = convert_image_inner(fe, filter_subregion, state, cache);

    match explicit_value {
      Some(kind) => kind,
      None => {
        let Ok(explicit_value_2) = create_dummy_primitive();
        explicit_value_2
      }
    }
  })
}

fn reuse_image_id(root: &mut Group) -> Result<(), Never> {
  match root.children.first_mut() {
    Some(Node::Group(group)) => reuse_group_image_id(group),
    Some(Node::Path(_) | Node::Image(_) | Node::Text(_)) | None => Ok(()),
  }
}

fn reuse_group_image_id(group: &mut Group) -> Result<(), Never> {
  let taken = match group.children.first() {
    Some(child) => {
      let Ok(id) = child.id();

      Some(id.to_owned())
    }
    None => None,
  };

  match taken {
    Some(id) => {
      group.id = id;

      match group.children.first_mut() {
        Some(child) => clear_node_id(child),
        None => Ok(()),
      }
    }
    None => Ok(()),
  }
}

fn clear_node_id(child: &mut Node) -> Result<(), Never> {
  match child {
    Node::Group(group) => group.id.clear(),
    Node::Path(path) => path.id.clear(),
    Node::Image(image) => image.id.clear(),
    Node::Text(text) => text.id.clear(),
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every referenced image element starts another guarded conversion step"
  )
)]
fn convert_image_inner(
  fe: SvgNode,
  filter_subregion: NonZeroRect,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(rendering_mode) = image_rendering_mode(fe, state);
  let Ok(attribute) = fe.try_attribute::<SvgNode>(AId::Href);

  match attribute {
    Some(node) => linked_filter_image(node, state, cache),
    None => href_filter_image(fe, filter_subregion, rendering_mode, state, cache),
  }
}

fn image_rendering_mode(
  fe: SvgNode,
  state: &converter::State,
) -> core::result::Result<crate::ImageRendering, console_core_never::Never> {
  let Ok(find_attribute) = fe.find_attribute(AId::ImageRendering);

  Ok(match find_attribute {
    Some(mode) => mode,
    None => state.opt.image_rendering,
  })
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every referenced image element starts another guarded conversion step"
  )
)]
fn linked_filter_image(
  node: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(mut root) = Group::empty();
  let Ok(()) = super::converter::convert_element(node, state, cache, &mut root);
  let Ok(has_children) = root.has_children();

  match has_children {
    crate::Presence::Present => finished_filter_image(root),
    crate::Presence::Absent => Ok(None),
  }
}

fn finished_filter_image(
  mut root: Group,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(_) = root.calculate_bounding_boxes();
  let Ok(()) = reuse_image_id(&mut root);

  Ok(Some(Kind::Image(Image { root })))
}

fn href_filter_image(
  fe: SvgNode,
  filter_subregion: NonZeroRect,
  rendering_mode: crate::ImageRendering,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(fe_attribute) = fe.try_attribute(AId::Href);
  let href = match fe_attribute.log_none(|| {
    console_core_logging::warn!(
      "The 'feImage' element lacks the 'xlink:href' attribute. Skipped."
    );
  }) {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(href_data) = super::image::get_href_data(href, state);

  match href_data {
    Some(img_data) => sized_filter_image(
      FilterImage {
        fe,
        filter_subregion,
        rendering_mode,
        img_data,
      },
      cache,
    ),
    None => Ok(None),
  }
}

struct FilterImage<'a, 'input> {
  fe: SvgNode<'a, 'input>,
  filter_subregion: NonZeroRect,
  rendering_mode: crate::ImageRendering,
  img_data: crate::ImageKind,
}

fn sized_filter_image(
  image: FilterImage<'_, '_>,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(img_data_actual_size) = image.img_data.actual_size();

  match img_data_actual_size {
    Some(actual_size) => placed_filter_image(image, actual_size, cache),
    None => Ok(None),
  }
}

fn placed_filter_image(
  image: FilterImage<'_, '_>,
  actual_size: Size,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(authored) = image.fe.attribute(AId::PreserveAspectRatio);
  let aspect = match authored {
    Some(ratio) => ratio,
    None => AspectRatio::default(),
  };
  let Ok(translate_to) = image.filter_subregion.translate_to(0.0, 0.0);

  match translate_to {
    Some(rect) => painted_filter_image(image, actual_size, aspect, rect, cache),
    None => Ok(None),
  }
}

fn painted_filter_image(
  image: FilterImage<'_, '_>,
  actual_size: Size,
  aspect: AspectRatio,
  rect: NonZeroRect,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(mut root) = Group::empty();
  let Ok(gen_image_id) = cache.gen_image_id();
  let Ok(take) = gen_image_id.take();
  let Ok(_converted) = super::image::convert_inner(
    super::image::ImagePlan {
      kind: image.img_data,
      id: take,
      visibility: crate::Visibility::Visible,
      rendering_mode: image.rendering_mode,
      aspect,
      actual_size,
      rect,
    },
    cache,
    &mut root,
  );
  let Ok(_) = root.calculate_bounding_boxes();

  Ok(Some(Kind::Image(Image { root })))
}

fn convert_diffuse_lighting(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(light_source) = convert_light_source(fe);

  match light_source {
    Some(light_source_2) => diffuse_lighting_kind(fe, primitives, light_source_2),
    None => Ok(None),
  }
}

fn diffuse_lighting_kind(
  fe: SvgNode,
  primitives: &[Primitive],
  light_source: LightSource,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(input) = resolve_input(fe, AId::In, primitives);
  let Ok(surface_scale) = filter_attribute(fe, AId::SurfaceScale, NumberDefault::One);
  let Ok(diffuse_constant) = filter_attribute(fe, AId::DiffuseConstant, NumberDefault::One);
  let Ok(lighting_color) = convert_lighting_color(fe);

  Ok(Some(Kind::DiffuseLighting(DiffuseLighting {
    input,
    surface_scale,
    diffuse_constant,
    lighting_color,
    light_source,
  })))
}

fn convert_specular_lighting(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(light_source) = convert_light_source(fe);

  match light_source {
    Some(light_source_2) => specular_with_light(fe, primitives, light_source_2),
    None => Ok(None),
  }
}

fn specular_with_light(
  fe: SvgNode,
  primitives: &[Primitive],
  light_source: LightSource,
) -> core::result::Result<Option<Kind>, console_core_never::Never> {
  let Ok(specular_exponent) = filter_attribute(fe, AId::SpecularExponent, NumberDefault::One);

  match console_core_arithmetic::checked_in(specular_exponent, 1.0..=128.0) {
    Err(_) => return Ok(None),
    Ok(_) => {}
  }

  let Ok(input) = resolve_input(fe, AId::In, primitives);
  let Ok(surface_scale) = filter_attribute(fe, AId::SurfaceScale, NumberDefault::One);
  let Ok(specular_constant) = filter_attribute(fe, AId::SpecularConstant, NumberDefault::One);
  let Ok(lighting_color) = convert_lighting_color(fe);

  Ok(Some(Kind::SpecularLighting(SpecularLighting {
    input,
    surface_scale,
    specular_constant,
    specular_exponent,
    lighting_color,
    light_source,
  })))
}

#[inline(never)]
fn convert_lighting_color(
  node: SvgNode,
) -> core::result::Result<Color, console_core_never::Never> {
  let Ok(attribute) = node.attribute(AId::LightingColor);

  match attribute {
    Some("currentColor") => current_lighting_color(node),
    Some(value) => parsed_lighting_color(value),
    None => Color::white(),
  }
}

fn current_lighting_color(
  node: SvgNode,
) -> core::result::Result<Color, console_core_never::Never> {
  let Ok(find_attribute) = node.find_attribute(AId::Color);
  let color = match find_attribute {
    Some(color) => color,
    None => {
      let Ok(black) = console_core_scalable_vector_graphics_values::Color::black();

      black
    }
  };
  let (color_2, _) = color.split_alpha();

  Ok(color_2)
}

fn parsed_lighting_color(value: &str) -> core::result::Result<Color, console_core_never::Never> {
  match console_core_scalable_vector_graphics_values::Color::from_str(value) {
    Ok(color) => {
      let (color_2, _) = color.split_alpha();

      Ok(color_2)
    }
    Err(problem) => {
      console_core_logging::warn!("Invalid SVG lighting color {value:?}: {problem}");

      Color::white()
    }
  }
}

#[inline(never)]
fn convert_light_source(
  parent: SvgNode,
) -> core::result::Result<Option<LightSource>, console_core_never::Never> {
  let Ok(child) = light_source_child(parent);

  match child {
    Some(child_2) => light_source_from_child(child_2),
    None => Ok(None),
  }
}

fn light_source_child<'a, 'input>(
  parent: SvgNode<'a, 'input>,
) -> core::result::Result<Option<SvgNode<'a, 'input>>, console_core_never::Never> {
  let Ok(children) = parent.children();

  for child in children {
    let Ok(found) = is_light_source(child);

    match found {
      crate::Presence::Present => return Ok(Some(child)),
      crate::Presence::Absent => {}
    }
  }

  Ok(None)
}

fn is_light_source(
  node: SvgNode,
) -> core::result::Result<crate::Presence, console_core_never::Never> {
  let Ok(tag_name) = node.tag_name();

  Ok(crate::Presence::from(matches!(
    tag_name,
    Some(EId::FeDistantLight) | Some(EId::FePointLight) | Some(EId::FeSpotLight)
  )))
}

fn light_source_from_child(
  child: SvgNode,
) -> core::result::Result<Option<LightSource>, console_core_never::Never> {
  let Ok(tag_name) = child.tag_name();

  match tag_name {
    Some(EId::FeDistantLight) => distant_light(child),
    Some(EId::FePointLight) => point_light(child),
    Some(EId::FeSpotLight) => spot_light(child),
    Some(_) | None => Ok(None),
  }
}

enum NumberDefault {
  Zero,
  One,
}

fn filter_attribute(node: SvgNode, attribute: AId, default: NumberDefault) -> Result<f32, Never> {
  let Ok(value) = node.attribute(attribute);
  let fallback = match default {
    NumberDefault::Zero => 0.0,
    NumberDefault::One => 1.0,
  };

  authored_or(value, fallback)
}

fn distant_light(
  child: SvgNode,
) -> core::result::Result<Option<LightSource>, console_core_never::Never> {
  let Ok(azimuth) = filter_attribute(child, AId::Azimuth, NumberDefault::Zero);
  let Ok(elevation) = filter_attribute(child, AId::Elevation, NumberDefault::Zero);

  Ok(Some(LightSource::DistantLight(DistantLight {
    azimuth,
    elevation,
  })))
}

fn point_light(
  child: SvgNode,
) -> core::result::Result<Option<LightSource>, console_core_never::Never> {
  let Ok(x) = filter_attribute(child, AId::X, NumberDefault::Zero);
  let Ok(y) = filter_attribute(child, AId::Y, NumberDefault::Zero);
  let Ok(z) = filter_attribute(child, AId::Z, NumberDefault::Zero);

  Ok(Some(LightSource::PointLight(PointLight { x, y, z })))
}

fn spot_light(
  child: SvgNode,
) -> core::result::Result<Option<LightSource>, console_core_never::Never> {
  let Ok(specular_exponent) = spot_exponent(child);
  let Ok(x) = filter_attribute(child, AId::X, NumberDefault::Zero);
  let Ok(y) = filter_attribute(child, AId::Y, NumberDefault::Zero);
  let Ok(z) = filter_attribute(child, AId::Z, NumberDefault::Zero);
  let Ok(points_at_x) = filter_attribute(child, AId::PointsAtX, NumberDefault::Zero);
  let Ok(points_at_y) = filter_attribute(child, AId::PointsAtY, NumberDefault::Zero);
  let Ok(points_at_z) = filter_attribute(child, AId::PointsAtZ, NumberDefault::Zero);
  let Ok(limiting_cone_angle) = child.attribute(AId::LimitingConeAngle);

  Ok(Some(LightSource::SpotLight(SpotLight {
    x,
    y,
    z,
    points_at_x,
    points_at_y,
    points_at_z,
    specular_exponent,
    limiting_cone_angle,
  })))
}

fn spot_exponent(child: SvgNode) -> core::result::Result<PositiveF32, console_core_never::Never> {
  let Ok(specular_exponent) = filter_attribute(child, AId::SpecularExponent, NumberDefault::One);

  match PositiveF32::new(specular_exponent) {
    Some(exponent) => Ok(exponent),
    None => default_spot_exponent(),
  }
}

fn default_spot_exponent() -> core::result::Result<PositiveF32, console_core_never::Never> {
  Ok(match PositiveF32::new(1.0) {
    Some(default_exponent) => default_exponent,
    None => PositiveF32::ZERO,
  })
}

fn convert_merge(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let mut inputs = Vec::new();

  let Ok(children) = fe.children();

  for child in children {
    inputs.push({
      let Ok(explicit_value) = resolve_input(child, AId::In, primitives);
      explicit_value
    });
  }

  Ok(Kind::Merge(Merge { inputs }))
}

fn convert_morphology(fe: SvgNode, scale: Size, primitives: &[Primitive]) -> Result<Kind, Never> {
  let Ok(operator) = morphology_operator(fe);
  let Ok((radius_x, radius_y)) = morphology_radii(fe, scale);
  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Kind::Morphology(Morphology {
    input,
    operator,
    radius_x,
    radius_y,
  }))
}

fn morphology_operator(fe: SvgNode) -> Result<MorphologyOperator, Never> {
  let Ok(attribute) = fe.attribute::<&str>(AId::Operator);

  Ok(match attribute {
    Some("dilate") => MorphologyOperator::Dilate,
    Some(_) | None => MorphologyOperator::Erode,
  })
}

fn morphology_radii(fe: SvgNode, scale: Size) -> Result<(PositiveF32, PositiveF32), Never> {
  let Ok(width) = scale.width();
  let Ok(height) = scale.height();
  let Ok(radii) = filter_xy_pair(fe, AId::Radius);
  let Ok((radius_x, radius_y)) = match radii {
    Some(point) => scaled_morphology_radii(point, scale),
    None => Ok((PositiveF32::new(width), PositiveF32::new(height))),
  };

  let Ok(radius_x_2) = positive_or_zero(radius_x);
  let Ok(radius_y_2) = positive_or_zero(radius_y);

  Ok((radius_x_2, radius_y_2))
}

fn scaled_morphology_radii(
  radii: console_core_paths::Point,
  scale: Size,
) -> Result<(Option<PositiveF32>, Option<PositiveF32>), Never> {
  let Ok(width) = scale.width();
  let Ok(height) = scale.height();
  let x = match radii.x.zero_proximity(4) {
    crate::ZeroProximity::NearZero => 1.0,
    crate::ZeroProximity::Nonzero => radii.x,
  };
  let y = match radii.y.zero_proximity(4) {
    crate::ZeroProximity::NearZero => 1.0,
    crate::ZeroProximity::Nonzero => radii.y,
  };

  Ok(
    match (PositiveF32::new(x * width), PositiveF32::new(y * height)) {
      (Some(horizontal), Some(vertical)) => (Some(horizontal), Some(vertical)),
      (_, _) => (PositiveF32::new(width), PositiveF32::new(height)),
    },
  )
}

fn positive_or_zero(radius: Option<PositiveF32>) -> Result<PositiveF32, Never> {
  Ok(match radius {
    Some(radius_2) => radius_2,
    None => PositiveF32::ZERO,
  })
}

fn filter_xy_pair(fe: SvgNode, name: AId) -> Result<Option<console_core_paths::Point>, Never> {
  let Ok(attribute) = fe.attribute::<Vec<f32>>(name);

  Ok(attribute.as_deref().map(|values| match values {
    [x, y] => console_core_paths::Point { x: *x, y: *y },
    [value] => console_core_paths::Point {
      x: *value,
      y: *value,
    },
    _ => console_core_paths::Point { x: 0.0, y: 0.0 },
  }))
}

fn convert_offset(
  fe: SvgNode,
  scale: Size,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(input) = resolve_input(fe, AId::In, primitives);
  let Ok(offset) = resolve_filter_offset(fe, scale, console_core_paths::Point { x: 0.0, y: 0.0 });

  Ok(Kind::Offset(Offset { input, offset }))
}

fn resolve_filter_offset(
  fe: SvgNode,
  scale: Size,
  default: console_core_paths::Point,
) -> Result<console_core_paths::Point, console_core_never::Never> {
  let Ok(dx) = fe.attribute::<f32>(AId::Dx);
  let Ok(dy) = fe.attribute::<f32>(AId::Dy);
  let Ok(width) = scale.width();
  let Ok(height) = scale.height();
  let x = match dx {
    Some(offset) => offset,
    None => default.x,
  };
  let y = match dy {
    Some(offset) => offset,
    None => default.y,
  };

  Ok(console_core_paths::Point {
    x: x * width,
    y: y * height,
  })
}

fn convert_tile(
  fe: SvgNode,
  primitives: &[Primitive],
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(input) = resolve_input(fe, AId::In, primitives);

  Ok(Kind::Tile(Tile { input }))
}

fn convert_turbulence(fe: SvgNode) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok((base_frequency_x, base_frequency_y)) = turbulence_frequency(fe);
  let Ok(num_octaves) = turbulence_octaves(fe);
  let Ok(kind) = turbulence_kind(fe);
  let Ok(seed) = turbulence_seed(fe);
  let Ok(stitch) = fe.attribute(AId::StitchTiles);

  Ok(Kind::Turbulence(Turbulence {
    base_frequency_x,
    base_frequency_y,
    num_octaves,
    seed,
    stitch_tiles: stitch == Some("stitch"),
    kind,
  }))
}

fn turbulence_frequency(
  fe: SvgNode,
) -> core::result::Result<(PositiveF32, PositiveF32), console_core_never::Never> {
  let Ok(frequencies) = filter_xy_pair(fe, AId::BaseFrequency);

  match frequencies {
    Some(pair) => positive_frequency(pair),
    None => Ok((PositiveF32::ZERO, PositiveF32::ZERO)),
  }
}

fn positive_frequency(
  console_core_paths::Point { x, y }: console_core_paths::Point,
) -> Result<(PositiveF32, PositiveF32), Never> {
  Ok(match (x.is_sign_positive(), y.is_sign_positive()) {
    (true, true) => match (PositiveF32::new(x), PositiveF32::new(y)) {
      (Some(horizontal), Some(vertical)) => (horizontal, vertical),
      (_, _) => (PositiveF32::ZERO, PositiveF32::ZERO),
    },
    (false, _) | (_, false) => (PositiveF32::ZERO, PositiveF32::ZERO),
  })
}

fn turbulence_octaves(fe: SvgNode) -> core::result::Result<u32, console_core_never::Never> {
  let Ok(octaves) = fe.attribute::<f32>(AId::NumOctaves);
  let num_octaves = match octaves {
    Some(authored) => authored,
    None => 1.0,
  };
  let Ok(converted) = ::console_core_number_conversion::toward_zero_u32(f64::from(num_octaves.round()));

  Ok(converted)
}

fn turbulence_kind(
  fe: SvgNode,
) -> core::result::Result<TurbulenceKind, console_core_never::Never> {
  let Ok(attribute) = fe.attribute(AId::Type);
  let kind = match attribute {
    Some(value) => value,
    None => "turbulence",
  };

  Ok(match kind {
    "fractalNoise" => TurbulenceKind::FractalNoise,
    _ => TurbulenceKind::Turbulence,
  })
}

fn turbulence_seed(fe: SvgNode) -> core::result::Result<i32, console_core_never::Never> {
  let Ok(attribute) = fe.attribute::<f32>(AId::Seed);
  let seed = match attribute {
    Some(value) => value,
    None => 0.0,
  };
  let Ok(converted) = ::console_core_number_conversion::toward_zero_i32(f64::from(seed.trunc()));

  Ok(converted)
}

#[inline(never)]
fn convert_grayscale_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount.min(1.0));

  Ok(Kind::ColorMatrix(ColorMatrix {
    input: Input::SourceGraphic,
    kind: ColorMatrixKind::Matrix(vec![
      (0.2126 + 0.7874 * (1.0 - amount_2)),
      (0.7152 - 0.7152 * (1.0 - amount_2)),
      (0.0722 - 0.0722 * (1.0 - amount_2)),
      0.0,
      0.0,
      (0.2126 - 0.2126 * (1.0 - amount_2)),
      (0.7152 + 0.2848 * (1.0 - amount_2)),
      (0.0722 - 0.0722 * (1.0 - amount_2)),
      0.0,
      0.0,
      (0.2126 - 0.2126 * (1.0 - amount_2)),
      (0.7152 - 0.7152 * (1.0 - amount_2)),
      (0.0722 + 0.9278 * (1.0 - amount_2)),
      0.0,
      0.0,
      0.0,
      0.0,
      0.0,
      1.0,
      0.0,
    ]),
  }))
}

#[inline(never)]
fn convert_sepia_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount.min(1.0));

  Ok(Kind::ColorMatrix(ColorMatrix {
    input: Input::SourceGraphic,
    kind: ColorMatrixKind::Matrix(vec![
      (0.393 + 0.607 * (1.0 - amount_2)),
      (0.769 - 0.769 * (1.0 - amount_2)),
      (0.189 - 0.189 * (1.0 - amount_2)),
      0.0,
      0.0,
      (0.349 - 0.349 * (1.0 - amount_2)),
      (0.686 + 0.314 * (1.0 - amount_2)),
      (0.168 - 0.168 * (1.0 - amount_2)),
      0.0,
      0.0,
      (0.272 - 0.272 * (1.0 - amount_2)),
      (0.534 - 0.534 * (1.0 - amount_2)),
      (0.131 + 0.869 * (1.0 - amount_2)),
      0.0,
      0.0,
      0.0,
      0.0,
      0.0,
      1.0,
      0.0,
    ]),
  }))
}

#[inline(never)]
fn convert_saturate_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let amount_2 = match PositiveF32::new(
    match ::console_core_number_conversion::nearest_f32_from_f64(amount) {
      ::core::result::Result::Ok(_converted_number) => _converted_number,
    },
  ) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => PositiveF32::ZERO,
  };

  Ok(Kind::ColorMatrix(ColorMatrix {
    input: Input::SourceGraphic,
    kind: ColorMatrixKind::Saturate(amount_2),
  }))
}

#[inline(never)]
fn convert_hue_rotate_function(
  amount: console_core_scalable_vector_graphics_values::Angle,
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(degrees) = amount.to_degrees();

  Ok(Kind::ColorMatrix(ColorMatrix {
    input: Input::SourceGraphic,
    kind: ColorMatrixKind::HueRotate(
      match ::console_core_number_conversion::nearest_f32_from_f64(degrees) {
        ::core::result::Result::Ok(_converted_number) => _converted_number,
      },
    ),
  }))
}

#[inline(never)]
fn convert_invert_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount.min(1.0));

  Ok(Kind::ComponentTransfer(ComponentTransfer {
    input: Input::SourceGraphic,
    func_r: TransferFunction::Table(vec![amount_2, 1.0 - amount_2]),
    func_g: TransferFunction::Table(vec![amount_2, 1.0 - amount_2]),
    func_b: TransferFunction::Table(vec![amount_2, 1.0 - amount_2]),
    func_a: TransferFunction::Identity,
  }))
}

#[inline(never)]
fn convert_opacity_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount.min(1.0));

  Ok(Kind::ComponentTransfer(ComponentTransfer {
    input: Input::SourceGraphic,
    func_r: TransferFunction::Identity,
    func_g: TransferFunction::Identity,
    func_b: TransferFunction::Identity,
    func_a: TransferFunction::Table(vec![0.0, amount_2]),
  }))
}

#[inline(never)]
fn convert_brightness_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount);

  Ok(Kind::ComponentTransfer(ComponentTransfer {
    input: Input::SourceGraphic,
    func_r: TransferFunction::Linear {
      slope: amount_2,
      intercept: 0.0,
    },
    func_g: TransferFunction::Linear {
      slope: amount_2,
      intercept: 0.0,
    },
    func_b: TransferFunction::Linear {
      slope: amount_2,
      intercept: 0.0,
    },
    func_a: TransferFunction::Identity,
  }))
}

#[inline(never)]
fn convert_contrast_function(
  FilterAmount(amount): FilterAmount,
) -> core::result::Result<Kind, console_core_never::Never> {
  let ::core::result::Result::Ok(amount_2) =
    ::console_core_number_conversion::nearest_f32_from_f64(amount);

  Ok(Kind::ComponentTransfer(ComponentTransfer {
    input: Input::SourceGraphic,
    func_r: TransferFunction::Linear {
      slope: amount_2,
      intercept: -(0.5 * amount_2) + 0.5,
    },
    func_g: TransferFunction::Linear {
      slope: amount_2,
      intercept: -(0.5 * amount_2) + 0.5,
    },
    func_b: TransferFunction::Linear {
      slope: amount_2,
      intercept: -(0.5 * amount_2) + 0.5,
    },
    func_a: TransferFunction::Identity,
  }))
}

#[inline(never)]
fn convert_blur_function(
  node: SvgNode,
  std_dev: Length,
  state: &converter::State,
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(convert_user_length) = super::units::convert_user_length(std_dev, node, AId::Dx, state);
  let std_dev_2 = match PositiveF32::new(convert_user_length) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => PositiveF32::ZERO,
  };

  Ok(Kind::GaussianBlur(GaussianBlur {
    input: Input::SourceGraphic,
    std_dev_x: std_dev_2,
    std_dev_y: std_dev_2,
  }))
}

struct DropShadowFunction<'a, 'input> {
  node: SvgNode<'a, 'input>,
  color: Option<console_core_scalable_vector_graphics_values::Color>,
  dx: Length,
  dy: Length,
  std_dev: Length,
}

fn convert_drop_shadow_function(
  shadow: DropShadowFunction<'_, '_>,
  state: &converter::State,
) -> core::result::Result<Kind, console_core_never::Never> {
  let Ok(convert_user_length) =
    super::units::convert_user_length(shadow.std_dev, shadow.node, AId::Dx, state);
  let std_dev_2 = match PositiveF32::new(convert_user_length) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => PositiveF32::ZERO,
  };
  let Ok(color_value) = drop_shadow_color(shadow.node, shadow.color);
  let (color_2, opacity) = color_value.split_alpha();
  let Ok(x) = super::units::convert_user_length(shadow.dx, shadow.node, AId::Dx, state);
  let Ok(y) = super::units::convert_user_length(shadow.dy, shadow.node, AId::Dy, state);

  Ok(Kind::DropShadow(DropShadow {
    input: Input::SourceGraphic,
    offset: console_core_paths::Point { x, y },
    std_dev_x: std_dev_2,
    std_dev_y: std_dev_2,
    color: color_2,
    opacity,
  }))
}

fn drop_shadow_color(
  node: SvgNode,
  color: Option<console_core_scalable_vector_graphics_values::Color>,
) -> core::result::Result<
  console_core_scalable_vector_graphics_values::Color,
  console_core_never::Never,
> {
  match color {
    Some(color_2) => Ok(color_2),
    None => inherited_drop_shadow_color(node),
  }
}

fn inherited_drop_shadow_color(
  node: SvgNode,
) -> core::result::Result<
  console_core_scalable_vector_graphics_values::Color,
  console_core_never::Never,
> {
  let Ok(inherited) = node.find_attribute(AId::Color);

  match inherited {
    Some(color) => Ok(color),
    None => console_core_scalable_vector_graphics_values::Color::black(),
  }
}
