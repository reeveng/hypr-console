use console_core_scalable_vector_graphics_values::{Length, LengthUnit};

use super::converter;
use super::svgtree::{AId, SvgNode};
use crate::Units;

#[inline(never)]
pub(crate) fn convert_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let ::core::result::Result::Ok(n) =
    ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(match length.unit {
    LengthUnit::None | LengthUnit::Px => n,
    LengthUnit::Em => {
      n * ({
        let Ok(explicit_value) = resolve_font_size(node, state);
        explicit_value
      })
    }
    LengthUnit::Ex => {
      n * ({
        let Ok(explicit_value) = resolve_font_size(node, state);
        explicit_value
      }) / 2.0
    }
    LengthUnit::Inches => n * dpi,
    LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pt | LengthUnit::Pc | LengthUnit::Percent => {
      let Ok(scaled) = convert_scaled_length(length, node, aid, object_units, state);
      scaled
    }
  })
}

fn convert_scaled_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(n) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(match length.unit {
    LengthUnit::Cm => n * dpi / 2.54,
    LengthUnit::Mm => n * dpi / 25.4,
    LengthUnit::Pt => n * dpi / 72.0,
    LengthUnit::Pc => n * dpi / 6.0,
    LengthUnit::Percent
    | LengthUnit::None
    | LengthUnit::Px
    | LengthUnit::Em
    | LengthUnit::Ex
    | LengthUnit::Inches => {
      let Ok(value) = convert_percent_or_font_length(length, node, aid, object_units, state);
      value
    }
  })
}

fn convert_percent_or_font_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let Ok(n) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match length.unit {
    LengthUnit::Percent => percent_length(length, aid, object_units, state),
    LengthUnit::None | LengthUnit::Px => Ok(n),
    LengthUnit::Em => {
      let Ok(size) = resolve_font_size(node, state);
      Ok(n * size)
    }
    LengthUnit::Ex => {
      let Ok(size) = resolve_font_size(node, state);
      Ok(n * size / 2.0)
    }
    LengthUnit::Inches | LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pt | LengthUnit::Pc => {
      convert_physical_length(length, node, aid, object_units, state)
    }
  }
}

fn percent_length(
  length: Length,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let Ok(n) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(match object_units {
    Units::ObjectBoundingBox => n / 100.0,
    Units::UserSpaceOnUse => {
      let Ok(base) = viewport_extent(aid, state);
      base.0 * n / 100.0
    }
  })
}

fn convert_physical_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(match length.unit {
    LengthUnit::Inches => number * dpi,
    LengthUnit::Cm => number * dpi / 2.54,
    LengthUnit::Mm => number * dpi / 25.4,
    LengthUnit::Pt => number * dpi / 72.0,
    LengthUnit::Pc
    | LengthUnit::Percent
    | LengthUnit::None
    | LengthUnit::Px
    | LengthUnit::Em
    | LengthUnit::Ex => {
      let Ok(value) = convert_pc_length(length, node, aid, object_units, state);
      value
    }
  })
}

fn convert_pc_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match length.unit {
    LengthUnit::Pc => Ok(number * dpi / 6.0),
    LengthUnit::Inches => Ok(number * dpi),
    LengthUnit::Cm => Ok(number * dpi / 2.54),
    LengthUnit::Mm => Ok(number * dpi / 25.4),
    LengthUnit::Pt
    | LengthUnit::Percent
    | LengthUnit::None
    | LengthUnit::Px
    | LengthUnit::Em
    | LengthUnit::Ex => convert_point_or_text_length(length, node, aid, object_units, state),
  }
}

fn convert_point_or_text_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  object_units: Units,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match length.unit {
    LengthUnit::Pt => Ok(number * dpi / 72.0),
    LengthUnit::Percent => percent_length(length, aid, object_units, state),
    LengthUnit::None | LengthUnit::Px => Ok(number),
    LengthUnit::Em => {
      let Ok(size) = resolve_font_size(node, state);
      Ok(number * size)
    }
    LengthUnit::Ex | LengthUnit::Inches | LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pc => {
      convert_ex_or_physical_length(length, node, state)
    }
  }
}

fn convert_ex_or_physical_length(
  length: Length,
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  use crate::Presence;

  match Presence::from(matches!(length.unit, LengthUnit::Ex)) {
    Presence::Present => {
      let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);
      let Ok(size) = resolve_font_size(node, state);
      Ok(number * size / 2.0)
    }
    Presence::Absent => convert_inch_or_metric_length(length, state),
  }
}

fn convert_inch_or_metric_length(
  length: Length,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Inches)) {
    Presence::Present => Ok(number * dpi),
    Presence::Absent => convert_cm_or_smaller_length(length, state),
  }
}

fn convert_cm_or_smaller_length(
  length: Length,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Cm)) {
    Presence::Present => Ok(number * dpi / 2.54),
    Presence::Absent => convert_mm_or_pc_length(length, state),
  }
}

fn convert_mm_or_pc_length(
  length: Length,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = ::console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Mm)) {
    Presence::Present => Ok(number * dpi / 25.4),
    Presence::Absent => Ok(number * dpi / 6.0),
  }
}

pub(crate) fn convert_user_length(
  length: Length,
  node: SvgNode,
  aid: AId,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  Ok({
    let Ok(explicit_value) = convert_length(length, node, aid, Units::UserSpaceOnUse, state);
    explicit_value
  })
}

#[inline(never)]
pub(crate) fn convert_list(
  node: SvgNode,
  aid: AId,
  state: &converter::State,
) -> core::result::Result<Option<Vec<f32>>, console_core_never::Never> {
  let Ok(attribute) = node.attribute::<&str>(aid);

  Ok(match attribute {
    Some(text) => {
      let mut num_list = Vec::new();

      for length in
        console_core_scalable_vector_graphics_values::LengthListParser::from(text).flatten()
      {
        num_list.push({
          let Ok(explicit_value) = convert_user_length(length, node, aid, state);
          explicit_value
        });
      }

      Some(num_list)
    }
    None => None,
  })
}

fn viewport_extent(
  attribute: AId,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let horizontal = matches!(
    attribute,
    AId::Cx
      | AId::Dx
      | AId::Fx
      | AId::MarkerWidth
      | AId::RefX
      | AId::Rx
      | AId::Width
      | AId::X
      | AId::X1
      | AId::X2
  );
  let vertical = matches!(
    attribute,
    AId::Cy
      | AId::Dy
      | AId::Fy
      | AId::Height
      | AId::MarkerHeight
      | AId::RefY
      | AId::Ry
      | AId::Y
      | AId::Y1
      | AId::Y2
  );
  let Ok(width) = state.view_box.width();
  let Ok(height) = state.view_box.height();

  Ok(crate::UserLength(match (horizontal, vertical) {
    (true, _) => width,
    (false, true) => height,
    (false, false) => ((width.powi(2) + height.powi(2)) / 2.0).sqrt(),
  }))
}

#[inline(never)]
pub(crate) fn resolve_font_size(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<f32, console_core_never::Never> {
  let Ok(ancestors) = node.ancestors();
  let lineage: Vec<_> = ancestors.collect();
  let mut size = crate::UserLength(state.opt.font_size);

  for &ancestor in lineage.iter().rev().skip(1) {
    let Ok(resolved) = font_size_for_node(ancestor, size, state);
    size = resolved;
  }

  Ok(size.0)
}

fn font_size_for_node(
  node: SvgNode,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let Ok(length) = node.try_attribute::<Length>(AId::FontSize);

  match length {
    Some(length_2) => absolute_font_size(length_2, inherited, state),
    None => named_or_inherited_font_size(node, inherited),
  }
}

fn named_or_inherited_font_size(
  node: SvgNode,
  inherited: crate::UserLength,
) -> Result<crate::UserLength, console_core_never::Never> {
  let Ok(name) = node.attribute(AId::FontSize);

  match name {
    Some(name_2) => convert_named_font_size(name_2, inherited),
    None => Ok(inherited),
  }
}

fn absolute_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(crate::UserLength(match length.unit {
    LengthUnit::None | LengthUnit::Px => number,
    LengthUnit::Em => number * inherited.0,
    LengthUnit::Ex => number * inherited.0 / 2.0,
    LengthUnit::Inches => number * dpi,
    LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pt | LengthUnit::Pc | LengthUnit::Percent => {
      let Ok(size) = scaled_font_size(length, inherited, state);
      size.0
    }
  }))
}

fn scaled_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(crate::UserLength(match length.unit {
    LengthUnit::Cm => number * dpi / 2.54,
    LengthUnit::Mm => number * dpi / 25.4,
    LengthUnit::Pt => number * dpi / 72.0,
    LengthUnit::Pc => number * dpi / 6.0,
    LengthUnit::Percent
    | LengthUnit::None
    | LengthUnit::Px
    | LengthUnit::Em
    | LengthUnit::Ex
    | LengthUnit::Inches => {
      let Ok(size) = percent_or_relative_font_size(length, inherited, state);
      size.0
    }
  }))
}

fn percent_or_relative_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match length.unit {
    LengthUnit::Percent => Ok(crate::UserLength(number * inherited.0 * 0.01)),
    LengthUnit::None | LengthUnit::Px => Ok(crate::UserLength(number)),
    LengthUnit::Em => Ok(crate::UserLength(number * inherited.0)),
    LengthUnit::Ex => Ok(crate::UserLength(number * inherited.0 / 2.0)),
    LengthUnit::Inches | LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pt | LengthUnit::Pc => {
      physical_font_size(length, inherited, state)
    }
  }
}

fn physical_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  Ok(crate::UserLength(match length.unit {
    LengthUnit::Inches => number * dpi,
    LengthUnit::Cm => number * dpi / 2.54,
    LengthUnit::Mm => number * dpi / 25.4,
    LengthUnit::Pt => number * dpi / 72.0,
    LengthUnit::Pc
    | LengthUnit::Percent
    | LengthUnit::None
    | LengthUnit::Px
    | LengthUnit::Em
    | LengthUnit::Ex => {
      let Ok(size) = pc_or_relative_font_size(length, inherited, state);
      size.0
    }
  }))
}

fn pc_or_relative_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match length.unit {
    LengthUnit::Pc => Ok(crate::UserLength(number * dpi / 6.0)),
    LengthUnit::Percent => Ok(crate::UserLength(number * inherited.0 * 0.01)),
    LengthUnit::None | LengthUnit::Px => Ok(crate::UserLength(number)),
    LengthUnit::Em => Ok(crate::UserLength(number * inherited.0)),
    LengthUnit::Ex | LengthUnit::Inches | LengthUnit::Cm | LengthUnit::Mm | LengthUnit::Pt => {
      ex_or_physical_font_size(length, inherited, state)
    }
  }
}

fn ex_or_physical_font_size(
  length: Length,
  inherited: crate::UserLength,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  use crate::Presence;

  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Ex)) {
    Presence::Present => Ok(crate::UserLength(number * inherited.0 / 2.0)),
    Presence::Absent => inch_or_metric_font_size(length, state),
  }
}

fn inch_or_metric_font_size(
  length: Length,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Inches)) {
    Presence::Present => Ok(crate::UserLength(number * dpi)),
    Presence::Absent => cm_or_metric_font_size(length, state),
  }
}

fn cm_or_metric_font_size(
  length: Length,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Cm)) {
    Presence::Present => Ok(crate::UserLength(number * dpi / 2.54)),
    Presence::Absent => mm_or_point_font_size(length, state),
  }
}

fn mm_or_point_font_size(
  length: Length,
  state: &converter::State,
) -> Result<crate::UserLength, console_core_never::Never> {
  use crate::Presence;

  let dpi = state.opt.dpi;
  let Ok(number) = console_core_number_conversion::nearest_f32_from_f64(length.number);

  match Presence::from(matches!(length.unit, LengthUnit::Mm)) {
    Presence::Present => Ok(crate::UserLength(number * dpi / 25.4)),
    Presence::Absent => Ok(crate::UserLength(number * dpi / 72.0)),
  }
}

fn convert_named_font_size(
  name: &str,
  parent_font_size: crate::UserLength,
) -> Result<crate::UserLength, console_core_never::Never> {
  let factor = match name {
    "xx-small" => -3,
    "x-small" => -2,
    "small" => -1,
    "medium" => 0,
    _ => {
      let Ok(factor) = named_font_factor(name);
      factor
    }
  };

  Ok(crate::UserLength(parent_font_size.0 * 1.2f32.powi(factor)))
}

fn named_font_factor(name: &str) -> Result<i32, console_core_never::Never> {
  Ok(match name {
    "large" => 1,
    "x-large" => 2,
    "xx-large" => 3,
    "smaller" => -1,
    _ => {
      let Ok(factor) = named_font_factor_tail(name);
      factor
    }
  })
}

fn named_font_factor_tail(name: &str) -> Result<i32, console_core_never::Never> {
  Ok(match name {
    "larger" => 1,
    "xx-small" => -3,
    "x-small" => -2,
    "small" => -1,
    _ => {
      let Ok(factor) = named_font_factor_end(name);
      factor
    }
  })
}

fn named_font_factor_end(name: &str) -> Result<i32, console_core_never::Never> {
  Ok(match name {
    "medium" => 0,
    "large" => 1,
    "x-large" => 2,
    "xx-large" => 3,
    _ => {
      console_core_logging::warn!("Invalid 'font-size' value: '{}'.", name);
      0
    }
  })
}
