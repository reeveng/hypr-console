use console_core_bytes::{base64, hex};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_paths::StrictNum;
use std::fmt::Display;
use std::io::Write;

use console_core_extensible_markup_writer::XmlWriter;
use console_core_scalable_vector_graphics_values::{FontFamily, parse_font_families};

use crate::parser::{AId, EId};
use crate::tree::{TreeNodes, TreeWalk};
use crate::*;

impl Tree {
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Parsed scene trees have bounded nested groups and documents before serialization"
    )
  )]
  pub fn to_string(
    &self,
    opt: &WriteOptions,
  ) -> Result<String, console_core_extensible_markup_writer::Error> {
    convert(self, opt)
  }
}

enum DefaultValue {
  Default,
  Custom,
}

impl From<bool> for DefaultValue {
  fn from(is_default: bool) -> Self {
    match is_default {
      true => Self::Default,
      false => Self::Custom,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOutput {
  Paths,
  Text,
}

#[derive(Clone, Copy)]
enum ElementDestination {
  Drawing,
  ClipPath,
}

#[derive(Clone, Copy)]
enum ElementScope<'a> {
  Drawing,
  ClipRoot,
  ClipGroup(&'a Group),
}

impl<'a> ElementScope<'a> {
  fn destination(self) -> Result<ElementDestination, Never> {
    Ok(match self {
      Self::Drawing => ElementDestination::Drawing,
      Self::ClipRoot | Self::ClipGroup(_) => ElementDestination::ClipPath,
    })
  }

  fn path_geometry(self) -> Result<(Transform, Option<&'a str>), Never> {
    Ok(match self {
      Self::Drawing | Self::ClipRoot => (Transform::default(), None),
      Self::ClipGroup(group) => {
        let clip_id = group.clip_path.as_ref().map(|clip| {
          let Ok(id) = clip.id();
          id
        });
        (group.transform, clip_id)
      }
    })
  }
}

enum ImageSource<'a> {
  Raster(&'static str, &'a [u8]),
  Vector(&'a Tree),
}

impl<'a> ImageSource<'a> {
  fn from_kind(kind: &'a ImageKind) -> Result<Self, Never> {
    Ok(match kind {
      ImageKind::JPEG(data) => Self::Raster("jpeg", data.as_slice()),
      ImageKind::PNG(data) => Self::Raster("png", data.as_slice()),
      ImageKind::GIF(data) => Self::Raster("gif", data.as_slice()),
      ImageKind::WEBP(data) => Self::Raster("webp", data.as_slice()),
      ImageKind::SVG(tree) => Self::Vector(tree),
    })
  }
}

#[derive(Clone, Debug)]
pub struct WriteOptions {
  pub id_prefix: Option<String>,

  pub text_output: TextOutput,

  pub coordinates_precision: u8,

  pub transforms_precision: u8,

  pub attribute_quote: AttributeQuote,

  pub indent: Indent,

  pub attributes_indent: Indent,
}

impl Default for WriteOptions {
  fn default() -> Self {
    Self {
      id_prefix: Default::default(),
      text_output: TextOutput::Paths,
      coordinates_precision: 8,
      transforms_precision: 8,
      attribute_quote: AttributeQuote::Double,
      indent: Indent::Spaces(4),
      attributes_indent: Indent::None,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Only bounded input groups and independent embedded SVG trees reenter serialization"
  )
)]
pub(crate) fn convert(
  tree: &Tree,
  opt: &WriteOptions,
) -> Result<String, console_core_extensible_markup_writer::Error> {
  let Ok(mut xml) = XmlWriter::new(console_core_extensible_markup_writer::Options {
    attribute_quote: opt.attribute_quote,
    indent: opt.indent,
    attributes_indent: opt.attributes_indent,
  });

  xml.start_svg_element(EId::Svg)?;
  let Ok(width) = tree.size.width();
  xml.write_svg_attribute(AId::Width, &width)?;
  let Ok(height) = tree.size.height();
  xml.write_svg_attribute(AId::Height, &height)?;
  xml.write_attribute("xmlns", "http://www.w3.org/2000/svg")?;

  {
    let Ok(explicit_value) = has_xlink(&tree.root);

    match explicit_value {
      crate::HasXlinkAnswer::Yes => {
        xml.write_attribute("xmlns:xlink", "http://www.w3.org/1999/xlink")?;
      }
      crate::HasXlinkAnswer::No => {}
    }
  }

  let Ok(definitions) = text_path_definitions(&tree.root);
  let mut text_paths = definitions.peekable();
  let Ok(has_defs_nodes) = tree.has_defs_nodes();

  match (has_defs_nodes, text_paths.peek().is_some()) {
    (crate::HasDefsNodesAnswer::Yes, _) | (crate::HasDefsNodesAnswer::No, true) => {
      write_defs(tree, opt, &mut xml, text_paths)?;
    }
    (crate::HasDefsNodesAnswer::No, false) => {}
  }

  write_elements(&tree.root, ElementScope::Drawing, opt, &mut xml)?;

  xml.end_document()
}

fn write_color_matrix_values(
  kind: &filter::ColorMatrixKind,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match kind {
    filter::ColorMatrixKind::Matrix(values) => {
      xml.write_svg_attribute(AId::Type, "matrix")?;
      xml.write_numbers(AId::Values, values)?;
    }
    filter::ColorMatrixKind::Saturate(value) => {
      xml.write_svg_attribute(AId::Type, "saturate")?;
      xml.write_svg_attribute(AId::Values, &value.get())?;
    }
    filter::ColorMatrixKind::HueRotate(angle) => {
      xml.write_svg_attribute(AId::Type, "hueRotate")?;
      xml.write_svg_attribute(AId::Values, angle)?;
    }
    filter::ColorMatrixKind::LuminanceToAlpha => {
      xml.write_svg_attribute(AId::Type, "luminanceToAlpha")?;
    }
  }

  Ok(())
}

fn write_composite_coefficients(
  operator: filter::CompositeOperator,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match operator {
    filter::CompositeOperator::Arithmetic { k1, k2, k3, k4 } => {
      xml.write_svg_attribute(AId::K1, &k1)?;
      xml.write_svg_attribute(AId::K2, &k2)?;
      xml.write_svg_attribute(AId::K3, &k3)?;
      xml.write_svg_attribute(AId::K4, &k4)?;
    }
    filter::CompositeOperator::Over
    | filter::CompositeOperator::In
    | filter::CompositeOperator::Out
    | filter::CompositeOperator::Atop
    | filter::CompositeOperator::Xor => {}
  }

  Ok(())
}

fn write_filter_image_reference(
  image: &filter::Image,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let child = match image.root.children.first() {
    Some(child) => child,
    None => return Ok(()),
  };
  let prefix = match opt.id_prefix.as_deref() {
    Some(prefix) => prefix,
    None => "",
  };
  let Ok(id) = child.id();

  xml.write_attribute_fmt("xlink:href", format_args!("#{prefix}{id}"))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter image definitions are nested only within the parser conversion limit"
  )
)]
fn write_filter_image_target<'a>(
  image: &'a filter::Image,
  written: &mut std::collections::HashSet<&'a str>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(root) = image.root();
  let child = match root.children.first() {
    Some(child) => child,
    None => return Ok(()),
  };
  let Ok(id) = child.id();

  match SetInsertion::from(written.insert(id)) {
    SetInsertion::Inserted => write_element(child, ElementScope::Drawing, opt, xml),
    SetInsertion::AlreadyPresent => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Filter-image roots were resolved under the same conversion depth budget as drawing nodes"
  )
)]
fn write_filters(
  tree: &Tree,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let mut written_fe_image_nodes = std::collections::HashSet::new();

  let Ok(filters) = tree.filters();

  for filter in filters {
    for fe in &filter.primitives {
      match fe.kind {
        filter::Kind::Image(ref img) => {
          write_filter_image_target(img, &mut written_fe_image_nodes, opt, xml)?;
        }
        filter::Kind::Blend(_)
        | filter::Kind::ColorMatrix(_)
        | filter::Kind::ComponentTransfer(_)
        | filter::Kind::Composite(_)
        | filter::Kind::ConvolveMatrix(_)
        | filter::Kind::DiffuseLighting(_)
        | filter::Kind::DisplacementMap(_)
        | filter::Kind::DropShadow(_)
        | filter::Kind::Flood(_)
        | filter::Kind::GaussianBlur(_)
        | filter::Kind::Merge(_)
        | filter::Kind::Morphology(_)
        | filter::Kind::Offset(_)
        | filter::Kind::SpecularLighting(_)
        | filter::Kind::Tile(_)
        | filter::Kind::Turbulence(_) => {}
      }
    }

    xml.start_svg_element(EId::Filter)?;
    let Ok(filter_id) = filter.id();
    xml.write_id_attribute(filter_id, opt)?;
    xml.write_rect_attrs(filter.rect)?;
    xml.write_units(
      AId::FilterUnits,
      Units::UserSpaceOnUse,
      Units::ObjectBoundingBox,
    )?;

    for fe in &filter.primitives {
      match fe.kind {
        filter::Kind::DropShadow(ref shadow) => {
          xml.start_svg_element(EId::FeDropShadow)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          write_drop_shadow(xml, shadow)?;
          xml.write_svg_attribute(AId::FloodOpacity, &shadow.opacity.get())?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::GaussianBlur(ref blur) => {
          xml.start_svg_element(EId::FeGaussianBlur)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &blur.input)?;
          xml.write_attribute_fmt(
            {
              let Ok(explicit_value) = AId::StdDeviation.to_str();
              explicit_value
            },
            format_args!("{} {}", blur.std_dev_x.get(), blur.std_dev_y.get()),
          )?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::Offset(ref offset) => {
          xml.start_svg_element(EId::FeOffset)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          write_offset(xml, fe, offset)?;
        }
        filter::Kind::Blend(ref blend) => {
          xml.start_svg_element(EId::FeBlend)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          write_blend(xml, fe, blend)?;
        }
        filter::Kind::Flood(ref flood) => {
          xml.start_svg_element(EId::FeFlood)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_color(AId::FloodColor, flood.color)?;
          xml.write_svg_attribute(AId::FloodOpacity, &flood.opacity.get())?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::Composite(ref composite) => {
          xml.start_svg_element(EId::FeComposite)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &composite.input1)?;
          xml.write_filter_input(AId::In2, &composite.input2)?;
          xml.write_svg_attribute(
            AId::Operator,
            match composite.operator {
              filter::CompositeOperator::Over => "over",
              filter::CompositeOperator::In => "in",
              filter::CompositeOperator::Out => "out",
              filter::CompositeOperator::Atop => "atop",
              filter::CompositeOperator::Xor => "xor",
              filter::CompositeOperator::Arithmetic { .. } => "arithmetic",
            },
          )?;

          write_composite_coefficients(composite.operator, xml)?;

          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::Merge(ref merge) => {
          xml.start_svg_element(EId::FeMerge)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          write_merge(xml, merge)?;
        }
        filter::Kind::Tile(ref tile) => {
          xml.start_svg_element(EId::FeTile)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &tile.input)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::Image(ref img) => {
          xml.start_svg_element(EId::FeImage)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;

          write_filter_image_reference(img, opt, xml)?;

          xml.write_svg_attribute(AId::Result, &fe.result)?;
          xml.end_element()?;
        }
        filter::Kind::ComponentTransfer(ref transfer) => {
          xml.start_svg_element(EId::FeComponentTransfer)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &transfer.input)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          write_component_transfer(xml, transfer)?;
        }
        filter::Kind::ColorMatrix(ref matrix) => {
          xml.start_svg_element(EId::FeColorMatrix)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &matrix.input)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          write_color_matrix_values(&matrix.kind, xml)?;

          xml.end_element()?;
        }
        filter::Kind::ConvolveMatrix(ref matrix) => {
          xml.start_svg_element(EId::FeConvolveMatrix)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &matrix.input)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          xml.write_attribute_fmt(
            {
              let Ok(explicit_value) = AId::Order.to_str();
              explicit_value
            },
            format_args!("{} {}", matrix.matrix.columns, matrix.matrix.rows),
          )?;
          xml.write_numbers(AId::KernelMatrix, &matrix.matrix.data)?;
          let Ok(divisor) = matrix.divisor.get();
          xml.write_svg_attribute(AId::Divisor, &divisor)?;
          xml.write_svg_attribute(AId::Bias, &matrix.bias)?;
          xml.write_svg_attribute(AId::TargetX, &matrix.matrix.target_x)?;
          write_filters_on_convolve_matrix(xml, matrix)?;
        }
        filter::Kind::Morphology(ref morphology) => {
          xml.start_svg_element(EId::FeMorphology)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &morphology.input)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          xml.write_svg_attribute(
            AId::Operator,
            match morphology.operator {
              filter::MorphologyOperator::Erode => "erode",
              filter::MorphologyOperator::Dilate => "dilate",
            },
          )?;
          xml.write_attribute_fmt(
            {
              let Ok(explicit_value) = AId::Radius.to_str();
              explicit_value
            },
            format_args!(
              "{} {}",
              morphology.radius_x.get(),
              morphology.radius_y.get()
            ),
          )?;

          xml.end_element()?;
        }
        filter::Kind::DisplacementMap(ref map) => {
          xml.start_svg_element(EId::FeDisplacementMap)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_filter_input(AId::In, &map.input1)?;
          xml.write_filter_input(AId::In2, &map.input2)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          xml.write_svg_attribute(AId::Scale, &map.scale)?;

          write_channel(xml, AId::XChannelSelector, map.x_channel_selector)?;
          write_channel(xml, AId::YChannelSelector, map.y_channel_selector)?;

          xml.end_element()?;
        }
        filter::Kind::Turbulence(ref turbulence) => {
          xml.start_svg_element(EId::FeTurbulence)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          xml.write_attribute_fmt(
            {
              let Ok(explicit_value) = AId::BaseFrequency.to_str();
              explicit_value
            },
            format_args!(
              "{} {}",
              turbulence.base_frequency_x.get(),
              turbulence.base_frequency_y.get()
            ),
          )?;
          write_turbulence(xml, turbulence)?;
          xml.write_svg_attribute(
            AId::Type,
            match turbulence.kind {
              filter::TurbulenceKind::FractalNoise => "fractalNoise",
              filter::TurbulenceKind::Turbulence => "turbulence",
            },
          )?;

          xml.end_element()?;
        }
        filter::Kind::DiffuseLighting(ref light) => {
          xml.start_svg_element(EId::FeDiffuseLighting)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          write_diffuse_lighting(xml, light)?;
        }
        filter::Kind::SpecularLighting(ref light) => {
          xml.start_svg_element(EId::FeSpecularLighting)?;
          let Ok(rect) = filter.rect();
          xml.write_filter_primitive_attrs(rect, fe)?;
          xml.write_svg_attribute(AId::Result, &fe.result)?;

          xml.write_svg_attribute(AId::SurfaceScale, &light.surface_scale)?;
          write_specular_lighting(xml, light)?;
        }
      };
    }

    xml.end_element()?;
  }

  Ok(())
}

fn write_drop_shadow(
  xml: &mut XmlWriter,
  shadow: &crate::tree::filter::DropShadow,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_filter_input(AId::In, &shadow.input)?;
  xml.write_attribute_fmt(
    {
      let Ok(explicit_value) = AId::StdDeviation.to_str();
      explicit_value
    },
    format_args!("{} {}", shadow.std_dev_x.get(), shadow.std_dev_y.get()),
  )?;
  xml.write_svg_attribute(AId::Dx, &shadow.offset.x)?;
  xml.write_svg_attribute(AId::Dy, &shadow.offset.y)?;
  xml.write_color(AId::FloodColor, shadow.color)?;
  Ok(())
}

fn write_offset(
  xml: &mut XmlWriter,
  fe: &crate::tree::filter::Primitive,
  offset: &crate::tree::filter::Offset,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_filter_input(AId::In, &offset.input)?;
  xml.write_svg_attribute(AId::Dx, &offset.offset.x)?;
  xml.write_svg_attribute(AId::Dy, &offset.offset.y)?;
  xml.write_svg_attribute(AId::Result, &fe.result)?;
  xml.end_element()?;
  Ok(())
}

fn write_blend(
  xml: &mut XmlWriter,
  fe: &crate::tree::filter::Primitive,
  blend: &crate::tree::filter::Blend,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_filter_input(AId::In, &blend.input1)?;
  xml.write_filter_input(AId::In2, &blend.input2)?;
  xml.write_svg_attribute(AId::Mode, &blend.mode.to_string())?;
  xml.write_svg_attribute(AId::Result, &fe.result)?;
  xml.end_element()?;
  Ok(())
}

fn write_filters_on_convolve_matrix(
  xml: &mut XmlWriter,
  matrix: &crate::tree::filter::ConvolveMatrix,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_convolve_matrix(xml, matrix)?;
  xml.write_svg_attribute(
    AId::PreserveAlpha,
    match PreserveAlphaAnswer::from(matrix.preserve_alpha) {
      PreserveAlphaAnswer::Yes => "true",
      PreserveAlphaAnswer::No => "false",
    },
  )?;

  xml.end_element()?;
  Ok(())
}

fn write_turbulence(
  xml: &mut XmlWriter,
  turbulence: &crate::tree::filter::Turbulence,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::NumOctaves, &turbulence.num_octaves)?;
  xml.write_svg_attribute(AId::Seed, &turbulence.seed)?;
  xml.write_svg_attribute(
    AId::StitchTiles,
    match StitchTilesAnswer::from(turbulence.stitch_tiles) {
      StitchTilesAnswer::Yes => "stitch",
      StitchTilesAnswer::No => "noStitch",
    },
  )?;
  Ok(())
}

fn write_merge(
  xml: &mut XmlWriter,
  merge: &crate::tree::filter::Merge,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  for input in &merge.inputs {
    xml.start_svg_element(EId::FeMergeNode)?;
    xml.write_filter_input(AId::In, input)?;
    xml.end_element()?;
  }

  xml.end_element()?;
  Ok(())
}

fn write_component_transfer(
  xml: &mut XmlWriter,
  transfer: &crate::tree::filter::ComponentTransfer,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_filter_transfer_function(EId::FeFuncR, &transfer.func_r)?;
  xml.write_filter_transfer_function(EId::FeFuncG, &transfer.func_g)?;
  xml.write_filter_transfer_function(EId::FeFuncB, &transfer.func_b)?;
  xml.write_filter_transfer_function(EId::FeFuncA, &transfer.func_a)?;

  xml.end_element()?;
  Ok(())
}

fn write_convolve_matrix(
  xml: &mut XmlWriter,
  matrix: &crate::tree::filter::ConvolveMatrix,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::TargetY, &matrix.matrix.target_y)?;
  xml.write_svg_attribute(
    AId::EdgeMode,
    match matrix.edge_mode {
      filter::EdgeMode::None => "none",
      filter::EdgeMode::Duplicate => "duplicate",
      filter::EdgeMode::Wrap => "wrap",
    },
  )?;
  Ok(())
}

fn write_diffuse_lighting(
  xml: &mut XmlWriter,
  light: &crate::tree::filter::DiffuseLighting,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::SurfaceScale, &light.surface_scale)?;
  xml.write_svg_attribute(AId::DiffuseConstant, &light.diffuse_constant)?;
  xml.write_color(AId::LightingColor, light.lighting_color)?;
  write_light_source(&light.light_source, xml)?;

  xml.end_element()?;
  Ok(())
}

fn write_specular_lighting(
  xml: &mut XmlWriter,
  light: &crate::tree::filter::SpecularLighting,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::SpecularConstant, &light.specular_constant)?;
  xml.write_svg_attribute(AId::SpecularExponent, &light.specular_exponent)?;
  xml.write_color(AId::LightingColor, light.lighting_color)?;
  write_light_source(&light.light_source, xml)?;

  xml.end_element()?;
  Ok(())
}

fn write_text_chunk(
  chunk: &TextChunk,
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match &chunk.text_flow {
    TextFlow::Path(text_path) => write_text_path_start(text_path, opt, xml)?,
    TextFlow::Linear => {}
  }

  xml.start_svg_element(EId::Tspan)?;

  match chunk.x {
    Some(x) => {
      xml.write_svg_attribute(AId::X, &x)?;
    }
    None => {}
  }

  match chunk.y {
    Some(y) => {
      xml.write_svg_attribute(AId::Y, &y)?;
    }
    None => {}
  }

  match chunk.anchor {
    TextAnchor::Start => {}
    TextAnchor::Middle => xml.write_svg_attribute(AId::TextAnchor, "middle")?,
    TextAnchor::End => xml.write_svg_attribute(AId::TextAnchor, "end")?,
  }

  for span in &chunk.spans {
    let decorations: Vec<_> = [
      ("underline", &span.decoration.underline),
      ("line-through", &span.decoration.line_through),
      ("overline", &span.decoration.overline),
    ]
    .iter()
    .flat_map(|&(key, option_value)| option_value.as_ref().map(|value| (key, value)))
    .collect();

    for (deco_name, deco) in &decorations {
      xml.start_svg_element(EId::Tspan)?;
      xml.write_svg_attribute(AId::TextDecoration, deco_name)?;
      write_fill(&deco.fill, ElementDestination::Drawing, opt, xml)?;
      write_stroke(&deco.stroke, opt, xml)?;
    }

    write_span(destination, opt, xml, chunk, span)?;

    for _ in &decorations {
      xml.end_element()?;
    }
  }

  xml.end_element()?;

  match &chunk.text_flow {
    TextFlow::Path(_) => {
      xml.end_element()?;
    }
    TextFlow::Linear => {}
  }

  Ok(())
}

fn write_text_path_start(
  path: &TextPath,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::TextPath)?;
  let Ok(prefix) = write_prefix(opt);
  let Ok(id) = path.id();
  xml.write_attribute_fmt("xlink:href", format_args!("#{prefix}{id}"))?;

  match path.start_offset.0.classify() {
    core::num::FpCategory::Zero => Ok(()),
    core::num::FpCategory::Nan
    | core::num::FpCategory::Infinite
    | core::num::FpCategory::Subnormal
    | core::num::FpCategory::Normal => {
      xml.write_svg_attribute(AId::StartOffset, &path.start_offset.0)
    }
  }
}

fn write_prefix(opt: &WriteOptions) -> core::result::Result<&str, Never> {
  Ok(match opt.id_prefix.as_deref() {
    Some(prefix) => prefix,
    None => "",
  })
}

fn write_channel(
  xml: &mut XmlWriter,
  attribute: AId,
  channel: filter::ColorChannel,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let value = match channel {
    filter::ColorChannel::R => "R",
    filter::ColorChannel::G => "G",
    filter::ColorChannel::B => "B",
    filter::ColorChannel::A => "A",
  };

  xml.write_svg_attribute(attribute, value)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The definition trees are constructed within the SVG conversion depth budget"
  )
)]
fn write_defs(
  tree: &Tree,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  text_paths: impl Iterator<Item = Path>,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Defs)?;

  write_gradients(tree, opt, xml)?;

  let Ok(patterns) = tree.patterns();

  for pattern in patterns {
    xml.start_svg_element(EId::Pattern)?;
    let Ok(id) = pattern.id();
    xml.write_id_attribute(id, opt)?;
    xml.write_rect_attrs(pattern.rect)?;
    xml.write_units(AId::PatternUnits, pattern.units, Units::ObjectBoundingBox)?;
    xml.write_units(
      AId::PatternContentUnits,
      pattern.content_units,
      Units::UserSpaceOnUse,
    )?;
    xml.write_transform(AId::PatternTransform, pattern.transform, opt)?;

    write_elements(&pattern.root, ElementScope::Drawing, opt, xml)?;

    xml.end_element()?;
  }

  for path in text_paths {
    write_path(&path, ElementScope::Drawing, opt, xml)?;
  }

  write_filters(tree, opt, xml)?;

  let Ok(clip_paths) = tree.clip_paths();

  for clip in clip_paths {
    xml.start_svg_element(EId::ClipPath)?;
    let Ok(id) = clip.id();
    xml.write_id_attribute(id, opt)?;
    xml.write_transform(AId::Transform, clip.transform, opt)?;

    match clip.clip_path {
      Some(ref clip_2) => {
        let Ok(clip_2_id) = clip_2.id();
        xml.write_func_iri(AId::ClipPath, clip_2_id, opt)?;
      }
      None => {}
    }

    write_elements(&clip.root, ElementScope::ClipRoot, opt, xml)?;

    xml.end_element()?;
  }

  let Ok(masks) = tree.masks();

  for mask in masks {
    xml.start_svg_element(EId::Mask)?;
    let Ok(id) = mask.id();
    xml.write_id_attribute(id, opt)?;

    match Equality::from(mask.kind == MaskType::Alpha) {
      Equality::Equal => {
        xml.write_svg_attribute(AId::MaskType, "alpha")?;
      }
      Equality::Unequal => {}
    }

    xml.write_units(
      AId::MaskUnits,
      Units::UserSpaceOnUse,
      Units::ObjectBoundingBox,
    )?;
    xml.write_rect_attrs(mask.rect)?;

    match mask.mask {
      Some(ref mask_2) => {
        let Ok(mask_2_id) = mask_2.id();
        xml.write_func_iri(AId::Mask, mask_2_id, opt)?;
      }
      None => {}
    }

    write_elements(&mask.root, ElementScope::Drawing, opt, xml)?;

    xml.end_element()?;
  }

  xml.end_element()?;

  Ok(())
}

fn write_gradients(
  tree: &Tree,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(linear_gradients) = tree.linear_gradients();

  for lg in linear_gradients {
    xml.start_svg_element(EId::LinearGradient)?;
    let Ok(id) = lg.id();
    xml.write_id_attribute(id, opt)?;
    xml.write_svg_attribute(AId::X1, &lg.start.x)?;
    xml.write_svg_attribute(AId::Y1, &lg.start.y)?;
    xml.write_svg_attribute(AId::X2, &lg.end.x)?;
    xml.write_svg_attribute(AId::Y2, &lg.end.y)?;
    write_base_grad(&lg.base, opt, xml)?;
    xml.end_element()?;
  }

  let Ok(radial_gradients) = tree.radial_gradients();

  for rg in radial_gradients {
    xml.start_svg_element(EId::RadialGradient)?;
    let Ok(id) = rg.id();
    xml.write_id_attribute(id, opt)?;
    xml.write_svg_attribute(AId::Cx, &rg.center.x)?;
    xml.write_svg_attribute(AId::Cy, &rg.center.y)?;
    xml.write_svg_attribute(AId::R, &rg.r.get())?;
    xml.write_svg_attribute(AId::Fx, &rg.focal.x)?;
    xml.write_svg_attribute(AId::Fy, &rg.focal.y)?;
    write_base_grad(&rg.base, opt, xml)?;
    xml.end_element()?;
  }

  Ok(())
}

fn text_path_definitions(
  root: &Group,
) -> Result<impl Iterator<Item = Path> + '_, console_core_never::Never> {
  let Ok(nodes) = TreeNodes::new(root, TreeWalk::TextPathDefinitions);

  Ok(
    nodes
      .flat_map(|node| match node {
        Node::Text(text) => Some(text.chunks.iter()),
        Node::Group(_) | Node::Image(_) | Node::Path(_) => None,
      })
      .flatten()
      .flat_map(|chunk| match &chunk.text_flow {
        TextFlow::Path(path) => {
          let Ok(definition) = text_path_definition(path);

          definition
        }
        TextFlow::Linear => None,
      }),
  )
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The serialized definition borrows the same immutable outline as the parsed text path"
  )
)]
fn text_path_definition(text_path: &TextPath) -> Result<Option<Path>, console_core_never::Never> {
  let Ok(id) = text_path.id();

  Path::new(crate::tree::PathParts {
    id: id.to_owned(),
    visible: Visibility::Visible,
    fill: None,
    stroke: None,
    paint_order: PaintOrder::default(),
    rendering_mode: ShapeRendering::default(),
    data: std::sync::Arc::clone(&text_path.path),
    abs_transform: Transform::default(),
  })
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The element sequence writes children of groups whose depth was bounded during conversion"
  )
)]
fn write_elements(
  parent: &Group,
  scope: ElementScope<'_>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  for node in &parent.children {
    match (scope, node) {
      (ElementScope::ClipGroup(_), Node::Image(_) | Node::Text(_)) => {}
      (ElementScope::Drawing | ElementScope::ClipRoot, _)
      | (_, Node::Path(_) | Node::Group(_)) => {
        write_element(node, scope, opt, xml)?;
      }
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A nested group, glyph or SVG image came from a bounded conversion path"
  )
)]
fn write_element(
  node: &Node,
  scope: ElementScope<'_>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(destination) = scope.destination();

  match (node, opt.text_output) {
    (Node::Path(path), _) => write_path(path, scope, opt, xml),
    (Node::Image(image), _) => xml.write_image_element(image, opt),
    (Node::Group(group), _) => write_group_element(group, destination, opt, xml),
    (Node::Text(text), TextOutput::Text) => write_text_element(text, destination, opt, xml),
    (Node::Text(text), TextOutput::Paths) => {
      let Ok(flattened) = text.flattened();
      write_group_element(flattened, destination, opt, xml)
    }
  }
}

fn write_text_element(
  text: &Text,
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  start_text(opt, xml, text)?;
  write_writing_mode(xml, text)?;
  write_text_rendering(xml, text)?;
  write_text_attributes(destination, opt, xml, text)?;
  let Ok(()) =
    xml.set_preserve_whitespaces(console_core_extensible_markup_writer::Whitespace::Indent);
  Ok(())
}

fn write_image_rendering(
  mode: ImageRendering,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let style = match mode {
    ImageRendering::Smooth => "image-rendering:smooth",
    ImageRendering::HighQuality => "image-rendering:high-quality",
    ImageRendering::CrispEdges => "image-rendering:crisp-edges",
    ImageRendering::Pixelated => "image-rendering:pixelated",
    ImageRendering::OptimizeQuality | ImageRendering::OptimizeSpeed => {
      return write_image_hint(mode, xml);
    }
  };
  let Ok(name) = AId::Style.to_str();
  xml.write_attribute(name, style)
}

fn write_image_hint(
  mode: ImageRendering,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match Equality::from(mode == ImageRendering::OptimizeSpeed) {
    Equality::Equal => xml.write_svg_attribute(AId::ImageRendering, "optimizeSpeed"),
    Equality::Unequal => Ok(()),
  }
}

fn start_image(
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  img: &Image,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Image)?;

  match img.id.len() {
    1.. => {
      xml.write_id_attribute(&img.id, opt)?;
    }
    0 => {}
  }

  let Ok(size) = img.size();
  let Ok(width) = size.width();
  let Ok(height) = size.height();
  xml.write_svg_attribute(AId::Width, &width)?;
  xml.write_svg_attribute(AId::Height, &height)
}

fn start_text(
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  text: &Text,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Text)?;

  match text.id.len() {
    1.. => {
      xml.write_id_attribute(&text.id, opt)?;
    }
    0 => {}
  }

  xml.write_attribute("xml:space", "preserve")?;
  Ok(())
}

fn write_writing_mode(
  xml: &mut XmlWriter,
  text: &Text,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match text.writing_mode {
    WritingMode::LeftToRight => {}
    WritingMode::TopToBottom => xml.write_svg_attribute(AId::WritingMode, "tb")?,
  }

  Ok(())
}

fn write_text_rendering(
  xml: &mut XmlWriter,
  text: &Text,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match text.rendering_mode {
    TextRendering::OptimizeSpeed => {
      xml.write_svg_attribute(AId::TextRendering, "optimizeSpeed")?;
    }
    TextRendering::GeometricPrecision => {
      xml.write_svg_attribute(AId::TextRendering, "geometricPrecision")?;
    }
    TextRendering::OptimizeLegibility => {}
  }

  Ok(())
}

fn write_text_attributes(
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  text: &Text,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_text_positioning(text, xml)?;

  xml.set_preserve_whitespaces(console_core_extensible_markup_writer::Whitespace::Preserve)?;

  for chunk in &text.chunks {
    write_text_chunk(chunk, destination, opt, xml)?;
  }

  xml.end_element()?;
  Ok(())
}

fn write_text_positioning(
  text: &Text,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  for (attribute, samples) in [
    (AId::Rotate, text.rotate.as_slice()),
    (AId::Dx, text.dx.as_slice()),
    (AId::Dy, text.dy.as_slice()),
  ] {
    let nonzero = samples
      .iter()
      .any(|sample| sample.classify() != core::num::FpCategory::Zero);

    match crate::Presence::from(nonzero) {
      crate::Presence::Present => xml.write_numbers(attribute, samples)?,
      crate::Presence::Absent => {}
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each descent emits a strictly deeper node in the already depth-bounded drawing or clip tree"
  )
)]
fn write_group_element(
  g: &Group,
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match destination {
    ElementDestination::ClipPath => write_elements(g, ElementScope::ClipGroup(g), opt, xml),
    ElementDestination::Drawing => {
      start_group(g, opt, xml)?;
      write_group_style(g, opt, xml)?;
      write_elements(g, ElementScope::Drawing, opt, xml)?;
      xml.end_element()
    }
  }
}

fn start_group(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::G)?;

  match g.id.as_str() {
    "" => {}
    id => xml.write_id_attribute(id, opt)?,
  }

  write_group_clip(g, opt, xml)
}

fn write_group_clip(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match &g.clip_path {
    Some(clip) => {
      let Ok(id) = clip.id();
      xml.write_func_iri(AId::ClipPath, id, opt)
    }
    None => Ok(()),
  }
}

fn write_group_style(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_mask(g, opt, xml)?;
  write_group_filters(g, opt, xml)?;
  write_opacity(g, opt, xml)?;
  write_blending(g, xml)
}

fn write_mask(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match g.mask {
    Some(ref mask) => {
      let Ok(id) = mask.id();
      xml.write_func_iri(AId::Mask, id, opt)?;
    }
    None => {}
  }

  Ok(())
}

fn write_group_filters(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match g.filters.len() {
    1.. => {
      let prefix = match opt.id_prefix.as_deref() {
        ::core::option::Option::Some(explicit_present) => explicit_present,
        ::core::option::Option::None => "",
      };
      let ids: Vec<_> = g
        .filters
        .iter()
        .map(|filter| {
          let Ok(id) = filter.id();

          format!("url(#{}{})", prefix, id)
        })
        .collect();
      xml.write_svg_attribute(AId::Filter, &ids.join(" "))?;
    }
    0 => {}
  }

  Ok(())
}

fn write_opacity(
  g: &Group,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_opacity_attribute(AId::Opacity, g.opacity, xml)?;

  xml.write_transform(AId::Transform, g.transform, opt)?;
  Ok(())
}

fn write_blending(
  g: &Group,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match (g.blend_mode, g.isolation) {
    (BlendMode::Normal, crate::IsolateAnswer::No) => {}
    (_, _) => {
      let isolation = match g.isolation {
        crate::IsolateAnswer::Yes => "isolate",
        crate::IsolateAnswer::No => "auto",
      };
      xml.write_attribute_fmt(
        {
          let Ok(explicit_value) = AId::Style.to_str();
          explicit_value
        },
        format_args!("mix-blend-mode:{};isolation:{}", g.blend_mode, isolation),
      )?;
    }
  }

  Ok(())
}

trait XmlWriterExt {
  fn start_svg_element(
    &mut self,
    id: EId,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_svg_attribute<V: Display + ?Sized>(
    &mut self,
    id: AId,
    value: &V,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_id_attribute(
    &mut self,
    id: &str,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_color(
    &mut self,
    id: AId,
    color: Color,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_units(
    &mut self,
    id: AId,
    units: Units,
    def: Units,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_transform(
    &mut self,
    id: AId,
    units: Transform,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_visibility(
    &mut self,
    value: Visibility,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_func_iri(
    &mut self,
    aid: AId,
    id: &str,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_rect_attrs(
    &mut self,
    r: NonZeroRect,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_numbers(
    &mut self,
    aid: AId,
    list: &[f32],
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_image_element(
    &mut self,
    image: &Image,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_filter_input(
    &mut self,
    id: AId,
    input: &filter::Input,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_filter_primitive_attrs(
    &mut self,
    parent_rect: NonZeroRect,
    fe: &filter::Primitive,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;

  fn write_filter_transfer_function(
    &mut self,
    eid: EId,
    fe: &filter::TransferFunction,
  ) -> Result<(), console_core_extensible_markup_writer::Error>;
}

impl XmlWriterExt for XmlWriter {
  #[inline(never)]
  fn start_svg_element(
    &mut self,
    id: EId,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.start_element({
      let Ok(explicit_value) = id.to_str();
      explicit_value
    })?;

    Ok(())
  }

  #[inline(never)]
  fn write_svg_attribute<V: Display + ?Sized>(
    &mut self,
    id: AId,
    value: &V,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.write_attribute(
      {
        let Ok(explicit_value) = id.to_str();
        explicit_value
      },
      value,
    )?;

    Ok(())
  }

  #[inline(never)]
  fn write_id_attribute(
    &mut self,
    id: &str,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    match opt.id_prefix {
      Some(ref prefix) => {
        let full_id = format!("{}{}", prefix, id);
        self.write_attribute("id", &full_id)?;
      }
      None => {
        self.write_attribute("id", id)?;
      }
    };

    Ok(())
  }

  #[inline(never)]
  fn write_color(
    &mut self,
    id: AId,
    c: Color,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    let Ok([r1, r2]) = hex::encode_byte(c.red, hex::Case::Lower);
    let Ok([g1, g2]) = hex::encode_byte(c.green, hex::Case::Lower);
    let Ok([b1, b2]) = hex::encode_byte(c.blue, hex::Case::Lower);

    self.write_attribute_raw(
      {
        let Ok(explicit_value) = id.to_str();
        explicit_value
      },
      |buf| {
        buf.extend_from_slice(&[b'#', r1, r2, g1, g2, b1, b2]);
      },
    )?;

    Ok(())
  }

  fn write_units(
    &mut self,
    id: AId,
    units: Units,
    def: Units,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    match Equality::from(units == def) {
      Equality::Unequal => {
        self.write_attribute(
          {
            let Ok(explicit_value) = id.to_str();
            explicit_value
          },
          &units,
        )?;
      }
      Equality::Equal => {}
    };

    Ok(())
  }

  fn write_transform(
    &mut self,
    id: AId,
    ts: Transform,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    match DefaultValue::from(ts == Transform::default()) {
      DefaultValue::Custom => {
        self.write_attribute_raw(
          {
            let Ok(explicit_value) = id.to_str();
            explicit_value
          },
          |buf| {
            buf.extend_from_slice(b"matrix(");
            let Ok(()) = write_num(ts.sx, buf, opt.transforms_precision);
            buf.push(b' ');
            let Ok(()) = write_num(ts.ky, buf, opt.transforms_precision);
            buf.push(b' ');
            let Ok(()) = write_num(ts.kx, buf, opt.transforms_precision);
            buf.push(b' ');
            let Ok(()) = write_num(ts.sy, buf, opt.transforms_precision);
            buf.push(b' ');
            let Ok(()) = write_num(ts.tx, buf, opt.transforms_precision);
            buf.push(b' ');
            let Ok(()) = write_num(ts.ty, buf, opt.transforms_precision);
            buf.extend_from_slice(b")");
          },
        )?;
      }
      DefaultValue::Default => {}
    };

    Ok(())
  }

  fn write_visibility(
    &mut self,
    value: Visibility,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    match value {
      Visibility::Hidden | Visibility::Collapse => {
        self.write_attribute(
          {
            let Ok(explicit_value) = AId::Visibility.to_str();
            explicit_value
          },
          "hidden",
        )?;
      }
      Visibility::Visible => {}
    };

    Ok(())
  }

  fn write_func_iri(
    &mut self,
    aid: AId,
    id: &str,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    let prefix = match opt.id_prefix.as_deref() {
      ::core::option::Option::Some(explicit_present) => explicit_present,
      ::core::option::Option::None => "",
    };
    self.write_attribute_fmt(
      {
        let Ok(explicit_value) = aid.to_str();
        explicit_value
      },
      format_args!("url(#{}{})", prefix, id),
    )?;

    Ok(())
  }

  fn write_rect_attrs(
    &mut self,
    r: NonZeroRect,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.write_svg_attribute(
      AId::X,
      &({
        let Ok(explicit_value) = r.x();
        explicit_value
      }),
    )?;
    self.write_svg_attribute(
      AId::Y,
      &({
        let Ok(explicit_value) = r.y();
        explicit_value
      }),
    )?;
    let Ok(width) = r.width();
    self.write_svg_attribute(AId::Width, &width)?;
    let Ok(height) = r.height();
    self.write_svg_attribute(AId::Height, &height)?;

    Ok(())
  }

  fn write_numbers(
    &mut self,
    aid: AId,
    list: &[f32],
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.write_attribute_raw(
      {
        let Ok(explicit_value) = aid.to_str();
        explicit_value
      },
      |buf| {
        for n in list {
          let Ok(()) = append_number(buf, SvgNumber::Fraction(*n));
          buf.push(b' ');
        }

        match list.len() {
          1.. => {
            buf.pop();
          }
          0 => {}
        }
      },
    )?;

    Ok(())
  }

  fn write_filter_input(
    &mut self,
    id: AId,
    input: &filter::Input,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.write_attribute(
      {
        let Ok(explicit_value) = id.to_str();
        explicit_value
      },
      match input {
        filter::Input::SourceGraphic => "SourceGraphic",
        filter::Input::SourceAlpha => "SourceAlpha",
        filter::Input::Reference(s) => s,
      },
    )?;

    Ok(())
  }

  fn write_filter_primitive_attrs(
    &mut self,
    parent_rect: NonZeroRect,
    fe: &filter::Primitive,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    let Ok(parent_x) = parent_rect.x();
    let Ok(filter_x) = fe.rect().and_then(|rect| rect.x());

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(parent_x.partial_cmp(&filter_x)),
      &::core::convert::identity(Some(core::cmp::Ordering::Equal)),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        let Ok(rect) = fe.rect();
        self.write_svg_attribute(
          AId::X,
          &({
            let Ok(explicit_value) = rect.x();
            explicit_value
          }),
        )?;
      }
      ::core::cmp::Ordering::Equal => {}
    }

    let Ok(parent_y) = parent_rect.y();
    let Ok(filter_y) = fe.rect().and_then(|rect| rect.y());

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(parent_y.partial_cmp(&filter_y)),
      &::core::convert::identity(Some(core::cmp::Ordering::Equal)),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        let Ok(rect) = fe.rect();
        self.write_svg_attribute(
          AId::Y,
          &({
            let Ok(explicit_value) = rect.y();
            explicit_value
          }),
        )?;
      }
      ::core::cmp::Ordering::Equal => {}
    }

    let Ok(width) = parent_rect.width();
    let Ok(rect) = fe.rect();
    let Ok(rect_width) = rect.width();

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(
        <::core::primitive::f32 as ::core::cmp::PartialOrd>::partial_cmp(&width, &rect_width),
      ),
      &::core::convert::identity(::core::option::Option::Some(::core::cmp::Ordering::Equal)),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        let Ok(fe_rect) = fe.rect();
        self.write_svg_attribute(
          AId::Width,
          &({
            let Ok(explicit_value) = fe_rect.width();
            explicit_value
          }),
        )?;
      }
      ::core::cmp::Ordering::Equal => {}
    }

    let Ok(height) = parent_rect.height();
    let Ok(fe_rect) = fe.rect();
    let Ok(rect_height) = fe_rect.height();

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(
        <::core::primitive::f32 as ::core::cmp::PartialOrd>::partial_cmp(&height, &rect_height),
      ),
      &::core::convert::identity(::core::option::Option::Some(::core::cmp::Ordering::Equal)),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        self.write_svg_attribute(
          AId::Height,
          &({
            let Ok(explicit_value) = ({
              let Ok(explicit_value) = fe.rect();
              explicit_value
            })
            .height();
            explicit_value
          }),
        )?;
      }
      ::core::cmp::Ordering::Equal => {}
    }

    self.write_attribute(
      {
        let Ok(explicit_value) = AId::ColorInterpolationFilters.to_str();
        explicit_value
      },
      match fe.color_interpolation {
        filter::ColorInterpolation::SRGB => "sRGB",
        filter::ColorInterpolation::LinearRGB => "linearRGB",
      },
    )?;

    Ok(())
  }

  fn write_filter_transfer_function(
    &mut self,
    eid: EId,
    fe: &filter::TransferFunction,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    self.start_svg_element(eid)?;

    match fe {
      filter::TransferFunction::Identity => {
        self.write_svg_attribute(AId::Type, "identity")?;
      }
      filter::TransferFunction::Table(values) => {
        self.write_svg_attribute(AId::Type, "table")?;
        self.write_numbers(AId::TableValues, values)?;
      }
      filter::TransferFunction::Discrete(values) => {
        self.write_svg_attribute(AId::Type, "discrete")?;
        self.write_numbers(AId::TableValues, values)?;
      }
      filter::TransferFunction::Linear { slope, intercept } => {
        self.write_svg_attribute(AId::Type, "linear")?;
        self.write_svg_attribute(AId::Slope, &slope)?;
        self.write_svg_attribute(AId::Intercept, &intercept)?;
      }
      filter::TransferFunction::Gamma {
        amplitude,
        exponent,
        offset,
      } => {
        self.write_svg_attribute(AId::Type, "gamma")?;
        self.write_svg_attribute(AId::Amplitude, &amplitude)?;
        self.write_svg_attribute(AId::Exponent, &exponent)?;
        self.write_svg_attribute(AId::Offset, &offset)?;
      }
    }

    self.end_element()?;

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Embedded SVG trees share the parser's bound on nested document depth"
    )
  )]
  fn write_image_element(
    &mut self,
    image: &Image,
    opt: &WriteOptions,
  ) -> Result<(), console_core_extensible_markup_writer::Error> {
    start_image(opt, self, image)?;
    write_image_properties(image, self)?;
    let Ok(source) = ImageSource::from_kind(&image.kind);

    match source {
      ImageSource::Raster(mime, bytes) => write_image_href(self, mime, bytes),
      ImageSource::Vector(tree) => {
        let svg = tree.to_string(&WriteOptions::default())?;
        write_image_href(self, "svg+xml", svg.as_bytes())
      }
    }
  }
}

fn write_image_properties(
  image: &Image,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_visibility(image.visible)?;
  write_image_rendering(image.rendering_mode, xml)
}

fn write_image_href(
  xml: &mut XmlWriter,
  mime: &str,
  data: &[u8],
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(encoded) = base64::display(data);
  xml.write_attribute_fmt(
    "xlink:href",
    format_args!("data:image/{mime};base64, {encoded}"),
  )?;
  xml.end_element()
}

fn node_xlink(node: &Node) -> Result<crate::HasXlinkAnswer, Never> {
  let linked = match node {
    Node::Image(_) => true,
    Node::Path(_) => false,
    Node::Text(text) => text
      .chunks
      .iter()
      .any(|chunk| matches!(chunk.text_flow, TextFlow::Path(_))),
    Node::Group(group) => group
      .filters
      .iter()
      .flat_map(|filter| &filter.primitives)
      .any(|primitive| matches!(primitive.kind, filter::Kind::Image(_))),
  };

  Ok(HasXlinkAnswer::from(linked))
}

fn has_xlink(
  root: &Group,
) -> core::result::Result<crate::HasXlinkAnswer, console_core_never::Never> {
  let Ok(mut nodes) = TreeNodes::new(root, TreeWalk::ChildrenThenReferences);

  Ok(HasXlinkAnswer::from(nodes.any(|node| {
    matches!(node_xlink(node), Ok(HasXlinkAnswer::Yes))
  })))
}

fn write_base_grad(
  g: &BaseGradient,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_units(AId::GradientUnits, g.units, Units::ObjectBoundingBox)?;
  xml.write_transform(AId::GradientTransform, g.transform, opt)?;

  write_spread_method(g, xml)?;

  for s in &g.stops {
    write_base_grad_on_stops(xml, s)?;
  }

  Ok(())
}

fn write_base_grad_on_stops(
  xml: &mut XmlWriter,
  s: &crate::tree::Stop,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Stop)?;
  xml.write_svg_attribute(AId::Offset, &s.offset.get())?;
  write_stops(xml, s)?;
  Ok(())
}

fn write_spread_method(
  g: &BaseGradient,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match g.spread_method {
    SpreadMethod::Pad => {}
    SpreadMethod::Reflect => xml.write_svg_attribute(AId::SpreadMethod, "reflect")?,
    SpreadMethod::Repeat => xml.write_svg_attribute(AId::SpreadMethod, "repeat")?,
  }

  Ok(())
}

fn write_stops(
  xml: &mut XmlWriter,
  s: &crate::tree::Stop,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_color(AId::StopColor, s.color)?;

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(s.opacity),
    &::core::convert::identity(Opacity::ONE),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      xml.write_svg_attribute(AId::StopOpacity, &s.opacity.get())?;
    }
    ::core::cmp::Ordering::Equal => {}
  }

  xml.end_element()?;
  Ok(())
}

fn write_path(
  path: &Path,
  scope: ElementScope<'_>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(destination) = scope.destination();
  let Ok((transform, clip_id)) = scope.path_geometry();
  start_path(path, destination, opt, xml)?;
  write_path_style(path, opt, xml)?;
  write_rendering_mode(path, xml)?;
  write_path_geometry(transform, clip_id, opt, xml)?;
  write_path_data(path, opt, xml)
}

fn write_path_data(
  path: &Path,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_attribute_raw("d", |buf| {
    let Ok(segments) = path.data.segments();

    for segment in segments {
      let Ok(()) = write_segment(segment, buf, opt.coordinates_precision);
    }

    buf.pop();
  })?;
  xml.end_element()
}

fn write_segment(
  segment: console_core_paths::PathSegment,
  buf: &mut Vec<u8>,
  precision: u8,
) -> Result<(), Never> {
  use console_core_paths::PathSegment;

  match segment {
    PathSegment::MoveTo(p) => write_points(b"M ", &[p], buf, precision),
    PathSegment::LineTo(p) => write_points(b"L ", &[p], buf, precision),
    PathSegment::QuadTo(a, p) => write_points(b"Q ", &[a, p], buf, precision),
    PathSegment::CubicTo(a, b, p) => write_points(b"C ", &[a, b, p], buf, precision),
    PathSegment::Close => write_points(b"Z ", &[], buf, precision),
  }
}

fn write_points(
  command: &[u8; 2],
  points: &[console_core_paths::Point],
  buf: &mut Vec<u8>,
  precision: u8,
) -> Result<(), Never> {
  buf.extend_from_slice(command);

  for point in points {
    let Ok(()) = write_num(point.x, buf, precision);
    buf.push(b' ');
    let Ok(()) = write_num(point.y, buf, precision);
    buf.push(b' ');
  }

  Ok(())
}

fn start_path(
  path: &Path,
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Path)?;

  match path.id.len() {
    1.. => {
      xml.write_id_attribute(&path.id, opt)?;
    }
    0 => {}
  }

  write_fill(&path.fill, destination, opt, xml)?;
  Ok(())
}

fn write_path_style(
  path: &Path,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_stroke(&path.stroke, opt, xml)?;

  xml.write_visibility(path.visible)?;

  match Equality::from(path.paint_order == PaintOrder::StrokeAndFill) {
    Equality::Equal => {
      xml.write_svg_attribute(AId::PaintOrder, "stroke")?;
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn write_rendering_mode(
  path: &Path,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match path.rendering_mode {
    ShapeRendering::OptimizeSpeed => {
      xml.write_svg_attribute(AId::ShapeRendering, "optimizeSpeed")
    }
    ShapeRendering::CrispEdges => xml.write_svg_attribute(AId::ShapeRendering, "crispEdges"),
    ShapeRendering::GeometricPrecision => Ok(()),
  }
}

fn write_path_geometry(
  path_transform: Transform,
  clip_path: Option<&str>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match clip_path {
    Some(id) => {
      xml.write_func_iri(AId::ClipPath, id, opt)?;
    }
    None => {}
  }

  xml.write_transform(AId::Transform, path_transform, opt)?;
  Ok(())
}

fn write_fill(
  fill: &Option<Fill>,
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match fill {
    Some(fill_2) => {
      write_paint(AId::Fill, &fill_2.paint, opt, xml)?;
      write_opacity_attribute(AId::FillOpacity, fill_2.opacity, xml)?;

      write_rule(destination, xml, fill_2)?;
    }
    None => {
      xml.write_svg_attribute(AId::Fill, "none")?;
    }
  };

  Ok(())
}

fn write_opacity_attribute(
  name: AId,
  opacity: Opacity,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match Equality::from(opacity == Opacity::ONE) {
    Equality::Unequal => xml.write_svg_attribute(name, &opacity.get())?,
    Equality::Equal => {}
  }

  Ok(())
}

fn write_rule(
  destination: ElementDestination,
  xml: &mut XmlWriter,
  fill_2: &Fill,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match fill_2.rule {
    FillRule::EvenOdd => {
      let name = match destination {
        ElementDestination::ClipPath => AId::ClipRule,
        ElementDestination::Drawing => AId::FillRule,
      };

      xml.write_svg_attribute(name, "evenodd")?;
    }
    FillRule::NonZero => {}
  }

  Ok(())
}

fn write_stroke(
  stroke: &Option<Stroke>,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match stroke {
    Some(stroke_2) => {
      write_paint(AId::Stroke, &stroke_2.paint, opt, xml)?;
      write_opacity_attribute(AId::StrokeOpacity, stroke_2.opacity, xml)?;

      write_zero_proximity(xml, stroke_2)?;

      write_stroke_limits(xml, stroke_2)?;

      match stroke_2.linejoin {
        LineJoin::Miter => {}
        LineJoin::MiterClip => xml.write_svg_attribute(AId::StrokeLinejoin, "miter-clip")?,
        LineJoin::Round => xml.write_svg_attribute(AId::StrokeLinejoin, "round")?,
        LineJoin::Bevel => xml.write_svg_attribute(AId::StrokeLinejoin, "bevel")?,
      }

      write_dasharray(xml, stroke_2)?;
    }
    None => {
      xml.write_svg_attribute(AId::Stroke, "none")?;
    }
  };

  Ok(())
}

fn write_stroke_limits(
  xml: &mut XmlWriter,
  stroke_2: &Stroke,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_miterlimit(xml, stroke_2)?;

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(::core::primitive::f32::to_bits(stroke_2.width.get())),
    &::core::convert::identity(::core::primitive::f32::to_bits(1.0)),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      xml.write_svg_attribute(AId::StrokeWidth, &stroke_2.width.get())?;
    }
    ::core::cmp::Ordering::Equal => {}
  }

  write_linecap(xml, stroke_2)?;
  Ok(())
}

fn write_zero_proximity(
  xml: &mut XmlWriter,
  stroke_2: &Stroke,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match stroke_2.dashoffset.0.zero_proximity(4) {
    crate::ZeroProximity::Nonzero => {
      xml.write_svg_attribute(AId::StrokeDashoffset, &stroke_2.dashoffset.0)?;
    }
    crate::ZeroProximity::NearZero => {}
  }

  Ok(())
}

fn write_miterlimit(
  xml: &mut XmlWriter,
  stroke_2: &Stroke,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match DefaultValue::from(stroke_2.miterlimit == StrokeMiterlimit::default()) {
    DefaultValue::Custom => {
      let Ok(miterlimit) = stroke_2.miterlimit.get();
      xml.write_svg_attribute(AId::StrokeMiterlimit, &miterlimit)?;
    }
    DefaultValue::Default => {}
  }

  Ok(())
}

fn write_linecap(
  xml: &mut XmlWriter,
  stroke_2: &Stroke,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match stroke_2.linecap {
    LineCap::Butt => {}
    LineCap::Round => xml.write_svg_attribute(AId::StrokeLinecap, "round")?,
    LineCap::Square => xml.write_svg_attribute(AId::StrokeLinecap, "square")?,
  }

  Ok(())
}

fn write_dasharray(
  xml: &mut XmlWriter,
  stroke_2: &Stroke,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match stroke_2.dasharray {
    Some(ref array) => {
      xml.write_numbers(AId::StrokeDasharray, array)?;
    }
    None => {}
  }

  Ok(())
}

fn write_paint(
  aid: AId,
  paint: &Paint,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match paint {
    Paint::Color(c) => xml.write_color(aid, *c)?,
    Paint::LinearGradient(lg) => {
      let Ok(id) = lg.id();
      xml.write_func_iri(aid, id, opt)?;
    }
    Paint::RadialGradient(rg) => {
      let Ok(id) = rg.id();
      xml.write_func_iri(aid, id, opt)?;
    }
    Paint::Pattern(patt) => {
      let Ok(id) = patt.id();
      xml.write_func_iri(aid, id, opt)?;
    }
  };

  Ok(())
}

fn write_light_source(
  light: &filter::LightSource,
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match light {
    filter::LightSource::DistantLight(light_2) => {
      write_distant_light(xml, light_2)?;
    }
    filter::LightSource::PointLight(light_3) => {
      write_point_light(xml, light_3)?;
    }
    filter::LightSource::SpotLight(light_4) => {
      write_spot_light_target(xml, light_4)?;
    }
  }

  write_light_source_for_end_element(xml)
}

fn write_spot_light_target(
  xml: &mut XmlWriter,
  light_4: &crate::tree::filter::SpotLight,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_spot_light(xml, light_4)?;
  xml.write_svg_attribute(AId::PointsAtY, &light_4.points_at_y)?;
  write_light_source_on_spot_light(xml, light_4)?;
  Ok(())
}

fn write_light_source_for_end_element(
  xml: &mut XmlWriter,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.end_element()?;

  Ok(())
}

fn write_distant_light(
  xml: &mut XmlWriter,
  light_2: &crate::tree::filter::DistantLight,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::FeDistantLight)?;
  xml.write_svg_attribute(AId::Azimuth, &light_2.azimuth)?;
  xml.write_svg_attribute(AId::Elevation, &light_2.elevation)?;
  Ok(())
}

fn write_point_light(
  xml: &mut XmlWriter,
  light_3: &crate::tree::filter::PointLight,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::FePointLight)?;
  xml.write_svg_attribute(AId::X, &light_3.x)?;
  xml.write_svg_attribute(AId::Y, &light_3.y)?;
  xml.write_svg_attribute(AId::Z, &light_3.z)?;
  Ok(())
}

fn write_spot_light(
  xml: &mut XmlWriter,
  light_4: &crate::tree::filter::SpotLight,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::FeSpotLight)?;
  xml.write_svg_attribute(AId::X, &light_4.x)?;
  xml.write_svg_attribute(AId::Y, &light_4.y)?;
  xml.write_svg_attribute(AId::Z, &light_4.z)?;
  xml.write_svg_attribute(AId::PointsAtX, &light_4.points_at_x)?;
  Ok(())
}

fn write_light_source_on_spot_light(
  xml: &mut XmlWriter,
  light_4: &crate::tree::filter::SpotLight,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::PointsAtZ, &light_4.points_at_z)?;
  xml.write_svg_attribute(AId::SpecularExponent, &light_4.specular_exponent)?;

  match light_4.limiting_cone_angle {
    Some(n) => {
      xml.write_svg_attribute(AId::LimitingConeAngle, &n)?;
    }
    None => {}
  }

  Ok(())
}

static POW_VEC: &[f32] = &[
  1.0,
  10.0,
  100.0,
  1_000.0,
  10_000.0,
  100_000.0,
  1_000_000.0,
  10_000_000.0,
  100_000_000.0,
  1_000_000_000.0,
  10_000_000_000.0,
  100_000_000_000.0,
  1_000_000_000_000.0,
];

enum SvgNumber {
  Integer(i32),
  Fraction(f32),
}

fn append_number(buf: &mut Vec<u8>, number: SvgNumber) -> Result<(), Never> {
  let write_result = match number {
    SvgNumber::Integer(value) => write!(buf, "{value}"),
    SvgNumber::Fraction(value) => write!(buf, "{value}"),
  };

  match write_result {
    Ok(()) => {}
    Err(problem) => {
      console_core_logging::warn!("Could not write SVG coordinate bytes: {problem}");
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The writer serializes SVG user-space coordinates and unitless transform coefficients at the requested precision"
  )
)]
fn write_num(num: f32, buf: &mut Vec<u8>, precision: u8) -> Result<(), Never> {
  match num.fract().zero_proximity(4) {
    crate::ZeroProximity::NearZero => {
      let Ok(value) = console_core_number_conversion::toward_zero_i32(f64::from(num));

      return append_number(buf, SvgNumber::Integer(value));
    }
    crate::ZeroProximity::Nonzero => {}
  }

  let Ok(precision_index) = console_core_number_conversion::index(precision);
  let scale = match POW_VEC.get(precision_index) {
    Some(scale) => *scale,
    None => 1_000_000_000_000.0,
  };
  let rounded = (num * scale).round() / scale;

  append_number(buf, SvgNumber::Fraction(rounded))
}

fn write_font_families(
  xml: &mut XmlWriter,
  families: &[FontFamily],
  attribute_quote: AttributeQuote,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let font_family_to_str = |font_family: &FontFamily| match font_family {
    FontFamily::Monospace => "monospace".to_string(),
    FontFamily::Serif => "serif".to_string(),
    FontFamily::SansSerif => "sans-serif".to_string(),
    FontFamily::Cursive => "cursive".to_string(),
    FontFamily::Fantasy => "fantasy".to_string(),
    FontFamily::Named(s) => match parse_font_families(s) {
      Ok(_) => s.clone(),
      Err(problem) => {
        console_core_logging::debug!("Quoting SVG font family {s:?}: {problem}");

        match attribute_quote {
          AttributeQuote::Single => format!("\"{}\"", s),
          AttributeQuote::Double => format!("'{}'", s),
        }
      }
    },
  };

  match families.len() {
    1.. => {
      let written = families
        .iter()
        .map(font_family_to_str)
        .collect::<Vec<_>>()
        .join(", ");
      xml.write_svg_attribute(AId::FontFamily, &written)?;
    }
    0 => {}
  }

  Ok(())
}

fn write_span(
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  chunk: &TextChunk,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.start_svg_element(EId::Tspan)?;

  write_font_and_style(opt, xml, span)?;

  let stretch = match span.font.stretch {
    FontStretch::Condensed => Some("condensed"),
    FontStretch::ExtraCondensed => Some("extra-condensed"),
    FontStretch::UltraCondensed => Some("ultra-condensed"),
    FontStretch::SemiCondensed => Some("semi-condensed"),
    FontStretch::Expanded => Some("expanded"),
    FontStretch::SemiExpanded => Some("semi-expanded"),
    FontStretch::ExtraExpanded => Some("extra-expanded"),
    FontStretch::UltraExpanded => Some("ultra-expanded"),
    FontStretch::Normal => None,
  };

  write_font_properties(xml, span, stretch)?;

  write_text_length(xml, span)?;

  match Equality::from(span.length_adjust == LengthAdjust::SpacingAndGlyphs) {
    Equality::Equal => {
      xml.write_svg_attribute(AId::LengthAdjust, "spacingAndGlyphs")?;
    }
    Equality::Unequal => {}
  }

  match span.small_caps {
    crate::SmallCapsAnswer::Yes => {
      xml.write_svg_attribute(AId::FontVariant, "small-caps")?;
    }
    crate::SmallCapsAnswer::No => {}
  }

  match Equality::from(span.paint_order == PaintOrder::StrokeAndFill) {
    Equality::Equal => {
      xml.write_svg_attribute(AId::PaintOrder, "stroke fill")?;
    }
    Equality::Unequal => {}
  }

  match span.apply_kerning {
    crate::ApplyKerningAnswer::No => {
      xml.write_attribute("style", "font-kerning:none")?;
    }
    crate::ApplyKerningAnswer::Yes => {}
  }

  let dominant_baseline = match span.dominant_baseline {
    DominantBaseline::UseScript => Some("use-script"),
    DominantBaseline::NoChange => Some("no-change"),
    DominantBaseline::ResetSize => Some("reset-size"),
    DominantBaseline::TextBeforeEdge => Some("text-before-edge"),
    DominantBaseline::Middle => Some("middle"),
    DominantBaseline::Central => Some("central"),
    DominantBaseline::TextAfterEdge => Some("text-after-edge"),
    DominantBaseline::Ideographic => Some("ideographic"),
    DominantBaseline::Alphabetic => Some("alphabetic"),
    DominantBaseline::Hanging => Some("hanging"),
    DominantBaseline::Mathematical => Some("mathematical"),
    DominantBaseline::Auto => None,
  };

  write_dominant_baseline(xml, dominant_baseline)?;

  let alignment_baseline = match span.alignment_baseline {
    AlignmentBaseline::Baseline => Some("baseline"),
    AlignmentBaseline::BeforeEdge => Some("before-edge"),
    AlignmentBaseline::TextBeforeEdge => Some("text-before-edge"),
    AlignmentBaseline::Middle => Some("middle"),
    AlignmentBaseline::Central => Some("central"),
    AlignmentBaseline::AfterEdge => Some("after-edge"),
    AlignmentBaseline::TextAfterEdge => Some("text-after-edge"),
    AlignmentBaseline::Ideographic => Some("ideographic"),
    AlignmentBaseline::Alphabetic => Some("alphabetic"),
    AlignmentBaseline::Hanging => Some("hanging"),
    AlignmentBaseline::Mathematical => Some("mathematical"),
    AlignmentBaseline::Auto => None,
  };

  write_span_baseline_and_paint(destination, opt, xml, span, alignment_baseline)?;

  for baseline_shift in &span.baseline_shift {
    xml.start_svg_element(EId::Tspan)?;

    match baseline_shift {
      BaselineShift::Baseline => {}
      BaselineShift::Number(num) => xml.write_svg_attribute(AId::BaselineShift, num)?,
      BaselineShift::Subscript => xml.write_svg_attribute(AId::BaselineShift, "sub")?,
      BaselineShift::Superscript => xml.write_svg_attribute(AId::BaselineShift, "super")?,
    }
  }

  write_span_text(xml, chunk, span)
}

fn write_font_and_style(
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_font_families(xml, &span.font.families, opt.attribute_quote)?;

  write_style(xml, span)?;

  match span.font.weight {
    400 => {}
    _ => {
      xml.write_svg_attribute(AId::FontWeight, &span.font.weight)?;
    }
  }

  Ok(())
}

fn write_font_properties(
  xml: &mut XmlWriter,
  span: &TextSpan,
  stretch: Option<&str>,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  write_stretch(xml, stretch)?;

  write_span_font_attributes(xml, span)?;

  match ::core::primitive::f32::classify(span.word_spacing.0) {
    ::core::num::FpCategory::Nan
    | ::core::num::FpCategory::Infinite
    | ::core::num::FpCategory::Subnormal
    | ::core::num::FpCategory::Normal => {
      xml.write_svg_attribute(AId::WordSpacing, &span.word_spacing.0)?;
    }
    ::core::num::FpCategory::Zero => {}
  }

  Ok(())
}

fn write_text_length(
  xml: &mut XmlWriter,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match span.text_length {
    Some(text_length) => {
      xml.write_svg_attribute(AId::TextLength, &text_length.0)?;
    }
    None => {}
  }

  Ok(())
}

fn write_dominant_baseline(
  xml: &mut XmlWriter,
  dominant_baseline: Option<&str>,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match dominant_baseline {
    Some(name) => xml.write_svg_attribute(AId::DominantBaseline, name)?,
    None => {}
  }

  Ok(())
}

fn write_span_text(
  xml: &mut XmlWriter,
  chunk: &TextChunk,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  let Ok(start) = console_core_number_conversion::index(span.byte_range.start);
  let Ok(end) = console_core_number_conversion::index(span.byte_range.end);
  let cur_text = match chunk.text.get(start..end) {
    Some(text) => text,
    None => {
      return Err(console_core_extensible_markup_writer::Error::Formatting(
        std::fmt::Error,
      ));
    }
  };

  write_cur_text(xml, span, cur_text)
}

fn write_style(
  xml: &mut XmlWriter,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match span.font.style {
    FontStyle::Normal => {}
    FontStyle::Italic => xml.write_svg_attribute(AId::FontStyle, "italic")?,
    FontStyle::Oblique => xml.write_svg_attribute(AId::FontStyle, "oblique")?,
  }

  Ok(())
}

fn write_stretch(
  xml: &mut XmlWriter,
  stretch: Option<&str>,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match stretch {
    Some(name) => xml.write_svg_attribute(AId::FontStretch, name)?,
    None => {}
  }

  Ok(())
}

fn write_span_font_attributes(
  xml: &mut XmlWriter,
  span: &TextSpan,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_svg_attribute(AId::FontSize, &span.font_size)?;

  xml.write_visibility(span.visibility)?;

  match ::core::primitive::f32::classify(span.letter_spacing.0) {
    ::core::num::FpCategory::Nan
    | ::core::num::FpCategory::Infinite
    | ::core::num::FpCategory::Subnormal
    | ::core::num::FpCategory::Normal => {
      xml.write_svg_attribute(AId::LetterSpacing, &span.letter_spacing.0)?;
    }
    ::core::num::FpCategory::Zero => {}
  }

  Ok(())
}

fn write_span_baseline_and_paint(
  destination: ElementDestination,
  opt: &WriteOptions,
  xml: &mut XmlWriter,
  span: &TextSpan,
  alignment_baseline: Option<&str>,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  match alignment_baseline {
    Some(name) => xml.write_svg_attribute(AId::AlignmentBaseline, name)?,
    None => {}
  }

  write_fill(&span.fill, destination, opt, xml)?;
  write_stroke(&span.stroke, opt, xml)?;
  Ok(())
}

fn write_cur_text(
  xml: &mut XmlWriter,
  span: &TextSpan,
  cur_text: &str,
) -> Result<(), console_core_extensible_markup_writer::Error> {
  xml.write_text(&cur_text.replace('&', "&amp;"))?;

  for _ in &span.baseline_shift {
    xml.end_element()?;
  }

  xml.end_element()?;

  Ok(())
}
