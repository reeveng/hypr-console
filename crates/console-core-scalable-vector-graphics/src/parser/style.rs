use super::converter::{self, SvgColorExt};
use super::paint_server;
use super::svgtree::{AId, FromValue, SvgNode};
use crate::tree::ContextElement;
use crate::{
  Color, Fill, FillRule, LineCap, LineJoin, Opacity, Paint, Stroke, StrokeMiterlimit, Units,
};
use console_core_computer_concepts::Equality;

impl<'a, 'input: 'a> FromValue<'a, 'input> for LineCap {
  fn parse(_: SvgNode, _: AId, value: &str) -> Option<Self> {
    match value {
      "butt" => Some(LineCap::Butt),
      "round" => Some(LineCap::Round),
      "square" => Some(LineCap::Square),
      _ => None,
    }
  }
}

impl<'a, 'input: 'a> FromValue<'a, 'input> for LineJoin {
  fn parse(_: SvgNode, _: AId, value: &str) -> Option<Self> {
    match value {
      "miter" => Some(LineJoin::Miter),
      "miter-clip" => Some(LineJoin::MiterClip),
      "round" => Some(LineJoin::Round),
      "bevel" => Some(LineJoin::Bevel),
      _ => None,
    }
  }
}

impl<'a, 'input: 'a> FromValue<'a, 'input> for FillRule {
  fn parse(_: SvgNode, _: AId, value: &str) -> Option<Self> {
    match value {
      "nonzero" => Some(FillRule::NonZero),
      "evenodd" => Some(FillRule::EvenOdd),
      _ => None,
    }
  }
}

#[derive(Clone, Copy)]
pub(crate) enum ObjectBounds {
  Available,
  Absent,
}

impl From<bool> for ObjectBounds {
  fn from(has_bounds: bool) -> Self {
    match has_bounds {
      true => Self::Available,
      false => Self::Absent,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Pattern children consume the element depth budget before resolving any further fills"
  )
)]
pub(crate) fn resolve_fill(
  node: SvgNode,
  bounds: ObjectBounds,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Fill>, console_core_never::Never> {
  match state.paint_scope {
    super::converter::PaintScope::ClipOutline => clip_outline_fill(node),
    super::converter::PaintScope::Normal => painted_fill(node, bounds, state, cache),
  }
}

fn clip_outline_fill(
  node: SvgNode,
) -> core::result::Result<Option<Fill>, console_core_never::Never> {
  let Ok(black) = Color::black();
  let Ok(explicit_value) = node.find_attribute(AId::ClipRule);
  let rule = match explicit_value {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => crate::tree::FillRule::NonZero,
  };

  Ok(Some(Fill {
    paint: Paint::Color(black),
    opacity: Opacity::ONE,
    rule,
    context_element: None,
  }))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked paints can reenter style resolution through pattern children, each guarded by Cache::descend in convert_element"
  )
)]
fn painted_fill(
  node: SvgNode,
  bounds: ObjectBounds,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Fill>, console_core_never::Never> {
  let mut sub_opacity = Opacity::ONE;
  let mut context = PaintContext {
    state,
    opacity: &mut sub_opacity,
    cache,
  };
  let Ok(resolved) = inherited_paint(node, PaintProperty::Fill, bounds, &mut context);
  let (paint, context_element) = match resolved {
    Some(pair) => pair,
    None => return Ok(None),
  };

  finish_fill(node, paint, context_element, sub_opacity)
}

#[derive(Clone, Copy)]
enum PaintProperty {
  Fill,
  Stroke,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked paints can reenter style resolution through pattern children, each guarded by Cache::descend in convert_element"
  )
)]
fn inherited_paint(
  node: SvgNode,
  property: PaintProperty,
  bounds: ObjectBounds,
  context: &mut PaintContext,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  let Ok(aid) = property.attribute();
  let Ok(mut ancestors) = node.ancestors();
  let ancestor = match ancestors.find(|candidate| {
    let Ok(present) = candidate.has_attribute(aid);

    matches!(present, crate::Presence::Present)
  }) {
    Some(found) => found,
    None => return property.initial(),
  };
  let Ok(attribute) = ancestor.attribute(aid);
  let value: &str = match attribute {
    Some(text) => text,
    None => return Ok(None),
  };
  convert_paint(
    node,
    PaintQuery { value, aid, bounds },
    context.state,
    context.opacity,
    context.cache,
  )
}

impl PaintProperty {
  fn attribute(self) -> Result<AId, console_core_never::Never> {
    Ok(match self {
      Self::Fill => AId::Fill,
      Self::Stroke => AId::Stroke,
    })
  }

  fn initial(self) -> Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
    match self {
      Self::Fill => {
        let Ok(black) = Color::black();
        Ok(Some((Paint::Color(black), None)))
      }
      Self::Stroke => Ok(None),
    }
  }
}

fn finish_fill(
  node: SvgNode,
  paint: Paint,
  context_element: Option<ContextElement>,
  sub_opacity: Opacity,
) -> core::result::Result<Option<Fill>, console_core_never::Never> {
  let Ok(find_attribute) = node.find_attribute::<Opacity>(AId::FillOpacity);
  let fill_opacity = match find_attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Opacity::ONE,
  };
  let Ok(node_find_attribute) = node.find_attribute(AId::FillRule);
  let rule = match node_find_attribute {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => crate::tree::FillRule::NonZero,
  };

  Ok(Some(Fill {
    paint,
    opacity: sub_opacity * fill_opacity,
    rule,
    context_element,
  }))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Pattern children consume the element depth budget before resolving any further strokes"
  )
)]
pub(crate) fn resolve_stroke(
  node: SvgNode,
  bounds: ObjectBounds,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Stroke>, console_core_never::Never> {
  match state.paint_scope {
    super::converter::PaintScope::ClipOutline => Ok(None),
    super::converter::PaintScope::Normal => painted_stroke(node, bounds, state, cache),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Pattern children consume the element depth budget before resolving any further strokes"
  )
)]
fn painted_stroke(
  node: SvgNode,
  bounds: ObjectBounds,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Stroke>, console_core_never::Never> {
  let authored = match stroke_paint(node, bounds, state, cache) {
    Ok(None) => return Ok(None),
    Ok(Some(authored)) => authored,
  };

  assemble_stroke(node, state, authored)
}

struct StrokePaint {
  paint: Paint,
  context_element: Option<ContextElement>,
  sub_opacity: Opacity,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked paints can reenter style resolution through pattern children, each guarded by Cache::descend in convert_element"
  )
)]
fn stroke_paint(
  node: SvgNode,
  bounds: ObjectBounds,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<StrokePaint>, console_core_never::Never> {
  let mut sub_opacity = Opacity::ONE;
  let mut context = PaintContext {
    state,
    opacity: &mut sub_opacity,
    cache,
  };
  let Ok(resolved) = inherited_paint(node, PaintProperty::Stroke, bounds, &mut context);
  let (paint, context_element) = match resolved {
    Some(pair) => pair,
    None => return Ok(None),
  };

  Ok(Some(StrokePaint {
    paint,
    context_element,
    sub_opacity,
  }))
}

fn assemble_stroke(
  node: SvgNode,
  state: &converter::State,
  authored: StrokePaint,
) -> core::result::Result<Option<Stroke>, console_core_never::Never> {
  let Ok(resolve_valid_length) =
    node.resolve_valid_length(AId::StrokeWidth, state, crate::UserLength(1.0));
  let width = match resolve_valid_length {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(miterlimit) = stroke_miterlimit(node);
  let Ok(node_find_attribute) = node.find_attribute::<Opacity>(AId::StrokeOpacity);
  let stroke_opacity = match node_find_attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Opacity::ONE,
  };
  let Ok(dasharray) = conv_dasharray(node, state);
  let Ok(dashoffset) = node.resolve_length(AId::StrokeDashoffset, state, crate::UserLength(0.0));
  let Ok(linecap) = stroke_linecap(node);
  let Ok(linejoin) = stroke_linejoin(node);

  Ok(Some(Stroke {
    paint: authored.paint,
    dasharray,
    dashoffset: crate::StrokeDashOffset(dashoffset),
    miterlimit,
    opacity: authored.sub_opacity * stroke_opacity,
    width,
    linecap,
    linejoin,
    context_element: authored.context_element,
  }))
}

fn stroke_miterlimit(
  node: SvgNode,
) -> core::result::Result<StrokeMiterlimit, console_core_never::Never> {
  let Ok(find_attribute) = node.find_attribute(AId::StrokeMiterlimit);
  let miterlimit = match find_attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => 4.0,
  };
  let miterlimit_2 = match ::core::cmp::PartialOrd::partial_cmp(
    &::core::convert::identity(miterlimit),
    &::core::convert::identity(1.0),
  ) {
    ::core::option::Option::Some(::core::cmp::Ordering::Less) => 1.0,
    ::core::option::Option::Some(::core::cmp::Ordering::Equal)
    | ::core::option::Option::Some(::core::cmp::Ordering::Greater)
    | ::core::option::Option::None => miterlimit,
  };

  StrokeMiterlimit::new(miterlimit_2)
}

fn stroke_linecap(node: SvgNode) -> core::result::Result<LineCap, console_core_never::Never> {
  let Ok(explicit_value) = node.find_attribute(AId::StrokeLinecap);

  Ok(match explicit_value {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => crate::tree::LineCap::Butt,
  })
}

fn stroke_linejoin(node: SvgNode) -> core::result::Result<LineJoin, console_core_never::Never> {
  let Ok(explicit_value) = node.find_attribute(AId::StrokeLinejoin);

  Ok(match explicit_value {
    ::core::option::Option::Some(explicit_present) => explicit_present,
    ::core::option::Option::None => crate::tree::LineJoin::Miter,
  })
}

struct PaintQuery<'a> {
  value: &'a str,
  aid: AId,
  bounds: ObjectBounds,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked paints can reenter style resolution through pattern children, each guarded by Cache::descend in convert_element"
  )
)]
fn convert_paint(
  node: SvgNode,
  query: PaintQuery,
  state: &converter::State,
  opacity: &mut Opacity,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  let paint = match console_core_scalable_vector_graphics_values::Paint::from_str(query.value) {
    Ok(paint) => paint,
    Err(problem) => match invalid_paint(query.aid, query.value, &problem) {
      Ok(None) => return Ok(None),
      Ok(Some(paint)) => paint,
    },
  };

  let mut context = PaintContext {
    state,
    opacity,
    cache,
  };

  authored_paint(node, query, &mut context, paint)
}

struct PaintContext<'a, 'state, 'cache> {
  state: &'a converter::State<'state>,
  opacity: &'a mut Opacity,
  cache: &'a mut converter::Cache<'cache>,
}

fn invalid_paint<Problem: core::fmt::Display>(
  aid: AId,
  value: &str,
  problem: &Problem,
) -> core::result::Result<
  Option<console_core_scalable_vector_graphics_values::Paint<'static>>,
  console_core_never::Never,
> {
  console_core_logging::warn!("Invalid SVG paint for {aid}: {value:?}: {problem}");

  match Equality::from(aid == AId::Fill) {
    Equality::Equal => {
      let Ok(black) = console_core_scalable_vector_graphics_values::Color::black();

      Ok(Some(
        console_core_scalable_vector_graphics_values::Paint::Color(black),
      ))
    }
    Equality::Unequal => Ok(None),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A pattern can reenter style resolution only through a guarded child conversion"
  )
)]
fn authored_paint(
  node: SvgNode,
  query: PaintQuery,
  context: &mut PaintContext,
  paint: console_core_scalable_vector_graphics_values::Paint,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  match paint {
    console_core_scalable_vector_graphics_values::Paint::None => Ok(None),
    console_core_scalable_vector_graphics_values::Paint::Inherit => Ok(None),
    console_core_scalable_vector_graphics_values::Paint::ContextFill => {
      context_fill_paint(context.state)
    }
    console_core_scalable_vector_graphics_values::Paint::ContextStroke => {
      context_stroke_paint(context.state)
    }
    console_core_scalable_vector_graphics_values::Paint::CurrentColor
    | console_core_scalable_vector_graphics_values::Paint::Color(_)
    | console_core_scalable_vector_graphics_values::Paint::FuncIRI(_, _) => {
      color_or_iri_paint(node, query, context, paint)
    }
  }
}

fn context_fill_paint(
  state: &converter::State,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  Ok(
    state
      .context_paint
      .fill
      .clone()
      .map(|fill| (fill.paint, fill.context_element)),
  )
}

fn context_stroke_paint(
  state: &converter::State,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  Ok(
    state
      .context_paint
      .stroke
      .clone()
      .map(|stroke| (stroke.paint, stroke.context_element)),
  )
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A pattern can reenter style resolution only through a guarded child conversion"
  )
)]
fn color_or_iri_paint(
  node: SvgNode,
  query: PaintQuery,
  context: &mut PaintContext,
  paint: console_core_scalable_vector_graphics_values::Paint,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  match paint {
    console_core_scalable_vector_graphics_values::Paint::CurrentColor => {
      current_color_pair(node, context.opacity)
    }
    console_core_scalable_vector_graphics_values::Paint::Color(svg_color) => {
      let Ok(paint_2) = solid_color_paint(svg_color, context.opacity);

      Ok(paint_2.map(|color| (color, None)))
    }
    console_core_scalable_vector_graphics_values::Paint::FuncIRI(id, fallback) => {
      func_iri_paint(node, query, IriPaint { id, fallback }, context)
    }
    console_core_scalable_vector_graphics_values::Paint::None
    | console_core_scalable_vector_graphics_values::Paint::Inherit
    | console_core_scalable_vector_graphics_values::Paint::ContextFill
    | console_core_scalable_vector_graphics_values::Paint::ContextStroke => {
      simple_context_paint(context.state, paint)
    }
  }
}

struct IriPaint<'a> {
  id: &'a str,
  fallback: Option<console_core_scalable_vector_graphics_values::PaintFallback>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A pattern can reenter style resolution only through a guarded child conversion"
  )
)]
fn func_iri_paint(
  node: SvgNode,
  query: PaintQuery,
  iri: IriPaint,
  context: &mut PaintContext,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  let Ok(linked) = resolve_linked_paint(
    node,
    PaintLink {
      id: iri.id,
      attribute: query.aid,
      bounds: query.bounds,
    },
    context,
  );
  let paint_3 = match linked {
    LinkedPaint::Resolved(paint_2) => Some(paint_2),
    LinkedPaint::InvalidTarget => None,
    LinkedPaint::Unavailable => {
      let Ok(authored_fallback) = from_fallback(node, iri.fallback, context.opacity);

      authored_fallback
    }
  };

  Ok(paint_3.map(|resolved| (resolved, None)))
}

fn current_color_pair(
  node: SvgNode,
  opacity: &mut Opacity,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  let Ok(paint) = current_color_paint(node, opacity);

  Ok(paint.map(|color| (color, None)))
}

fn simple_context_paint(
  state: &converter::State,
  paint: console_core_scalable_vector_graphics_values::Paint,
) -> core::result::Result<Option<(Paint, Option<ContextElement>)>, console_core_never::Never> {
  match paint {
    console_core_scalable_vector_graphics_values::Paint::None
    | console_core_scalable_vector_graphics_values::Paint::Inherit => Ok(None),
    console_core_scalable_vector_graphics_values::Paint::ContextFill => context_fill_paint(state),
    console_core_scalable_vector_graphics_values::Paint::ContextStroke => {
      context_stroke_paint(state)
    }
    console_core_scalable_vector_graphics_values::Paint::CurrentColor
    | console_core_scalable_vector_graphics_values::Paint::Color(_)
    | console_core_scalable_vector_graphics_values::Paint::FuncIRI(_, _) => Ok(None),
  }
}

enum LinkedPaint {
  Resolved(Paint),
  InvalidTarget,
  Unavailable,
}

struct PaintLink<'a> {
  id: &'a str,
  attribute: AId,
  bounds: ObjectBounds,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked paints can reenter style resolution through pattern children, each guarded by Cache::descend in convert_element"
  )
)]
fn resolve_linked_paint(
  node: SvgNode,
  link: PaintLink,
  context: &mut PaintContext,
) -> Result<LinkedPaint, console_core_never::Never> {
  let Ok(document) = node.document();
  let Ok(reference) = document.element_by_id(link.id);
  let target = match reference {
    Some(target) => target,
    None => return Ok(LinkedPaint::Unavailable),
  };
  let Ok(element) = target.tag_name();
  let tag = match element {
    Some(tag) => tag,
    None => return Ok(LinkedPaint::InvalidTarget),
  };

  linked_paint_server(link, target, tag, context)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Paint-server targets consume the element conversion depth limit"
  )
)]
fn linked_paint_server(
  link: PaintLink,
  target: SvgNode,
  tag: super::svgtree::EId,
  context: &mut PaintContext,
) -> Result<LinkedPaint, console_core_never::Never> {
  match tag.is_paint_server() {
    Ok(crate::IsPaintServerAnswer::Yes) => converted_paint_server(link, target, context),
    Ok(crate::IsPaintServerAnswer::No) => {
      console_core_logging::warn!("'{tag}' cannot be used to {} a shape.", link.attribute);

      Ok(LinkedPaint::InvalidTarget)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Paint-server targets consume the element conversion depth limit"
  )
)]
fn converted_paint_server(
  link: PaintLink,
  target: SvgNode,
  context: &mut PaintContext,
) -> Result<LinkedPaint, console_core_never::Never> {
  match paint_server::convert(target, context.state, context.cache) {
    Ok(Some(paint_server::ServerOrColor::Server(paint))) => server_for_bounds(link.bounds, paint),
    Ok(Some(paint_server::ServerOrColor::Color {
      color,
      opacity: alpha,
    })) => {
      *context.opacity = alpha;

      Ok(LinkedPaint::Resolved(Paint::Color(color)))
    }
    Ok(None) => Ok(LinkedPaint::Unavailable),
  }
}

fn server_for_bounds(
  bounds: ObjectBounds,
  paint: Paint,
) -> Result<LinkedPaint, console_core_never::Never> {
  let Ok(units) = paint.units();

  match (bounds, units) {
    (ObjectBounds::Absent, Units::ObjectBoundingBox) => Ok(LinkedPaint::Unavailable),
    (_, _) => Ok(LinkedPaint::Resolved(paint)),
  }
}

fn from_fallback(
  node: SvgNode,
  fallback: Option<console_core_scalable_vector_graphics_values::PaintFallback>,
  opacity: &mut Opacity,
) -> core::result::Result<Option<Paint>, console_core_never::Never> {
  let fallback_2 = match fallback {
    Some(value) => value,
    None => return Ok(None),
  };

  fallback_paint(node, fallback_2, opacity)
}

fn fallback_paint(
  node: SvgNode,
  fallback: console_core_scalable_vector_graphics_values::PaintFallback,
  opacity: &mut Opacity,
) -> core::result::Result<Option<Paint>, console_core_never::Never> {
  match fallback {
    console_core_scalable_vector_graphics_values::PaintFallback::None => Ok(None),
    console_core_scalable_vector_graphics_values::PaintFallback::CurrentColor => {
      current_color_paint(node, opacity)
    }
    console_core_scalable_vector_graphics_values::PaintFallback::Color(svg_color) => {
      solid_color_paint(svg_color, opacity)
    }
  }
}

fn current_color_paint(
  node: SvgNode,
  opacity: &mut Opacity,
) -> core::result::Result<Option<Paint>, console_core_never::Never> {
  let Ok(find_attribute) = node.find_attribute(AId::Color);
  let svg_color: console_core_scalable_vector_graphics_values::Color = match find_attribute {
    ::core::option::Option::Some(option_value) => option_value,
    ::core::option::Option::None => {
      let Ok(black) = console_core_scalable_vector_graphics_values::Color::black();

      black
    }
  };
  let (color, alpha) = svg_color.split_alpha();
  *opacity = alpha;

  Ok(Some(Paint::Color(color)))
}

fn solid_color_paint(
  svg_color: console_core_scalable_vector_graphics_values::Color,
  opacity: &mut Opacity,
) -> core::result::Result<Option<Paint>, console_core_never::Never> {
  let (color, alpha) = svg_color.split_alpha();
  *opacity = alpha;

  Ok(Some(Paint::Color(color)))
}

fn conv_dasharray(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<Vec<f32>>, console_core_never::Never> {
  let Ok(mut ancestors) = node.ancestors();
  let node_2 = match ancestors.find(|n| {
    let Ok(has_attribute) = n.has_attribute(AId::StrokeDasharray);

    matches!(has_attribute, crate::Presence::Present)
  }) {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(convert_list) = super::units::convert_list(node_2, AId::StrokeDasharray, state);
  let list = match convert_list {
    Some(value) => value,
    None => return Ok(None),
  };

  accepted_dasharray(list)
}

fn accepted_dasharray(
  list: Vec<f32>,
) -> core::result::Result<Option<Vec<f32>>, console_core_never::Never> {
  match crate::LengthValidity::from(list.iter().all(|length| length.is_sign_positive())) {
    crate::LengthValidity::Valid => {}
    crate::LengthValidity::Invalid => return Ok(None),
  }

  let Ok(sum) = dash_sum(&list);

  match sum {
    crate::ZeroProximity::NearZero => Ok(None),
    crate::ZeroProximity::Nonzero => even_dasharray(list),
  }
}

fn dash_sum(
  list: &[f32],
) -> core::result::Result<crate::ZeroProximity, console_core_never::Never> {
  let mut sum: f32 = 0.0;

  for n in list.iter() {
    sum += *n;
  }

  Ok(crate::ApproxZeroUlps::zero_proximity(&sum, 4))
}

fn even_dasharray(
  list: Vec<f32>,
) -> core::result::Result<Option<Vec<f32>>, console_core_never::Never> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(list.len().wrapping_rem(2)),
    &::core::convert::identity(0),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      let mut tmp_list = list.clone();
      tmp_list.extend_from_slice(&list);
      Ok(Some(tmp_list))
    }
    ::core::cmp::Ordering::Equal => Ok(Some(list)),
  }
}

#[cfg(test)]
mod tests {
  use crate::{Color, Node, Options, Paint, Tree};

  #[test]
  fn fill_and_stroke_resolve_independently_on_the_nearest_ancestor()
  -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
      <rect id="initial" width="10" height="10"/>
      <g fill="red" stroke="blue">
        <g fill="lime"><rect id="inherited" width="20" height="20"/></g>
        <rect id="overridden" width="30" height="30" fill="none"/>
      </g>
    </svg>"#;
    let tree = Tree::from_str(source, &Options::default())?;
    let black = Paint::Color(Color {
      red: 0,
      green: 0,
      blue: 0,
    });
    let green = Paint::Color(Color {
      red: 0,
      green: 255,
      blue: 0,
    });
    let blue = Paint::Color(Color {
      red: 0,
      green: 0,
      blue: 255,
    });

    for (id, fill, stroke) in [
      ("initial", Some(&black), None),
      ("inherited", Some(&green), Some(&blue)),
      ("overridden", None, Some(&blue)),
    ] {
      let Ok(node) = tree.node_by_id(id);
      let path = match node {
        Some(Node::Path(path)) => path,
        Some(Node::Group(_) | Node::Text(_) | Node::Image(_)) | None => {
          return Err(Box::from("missing test path"));
        }
      };
      let Ok(actual_fill) = path.fill();
      let Ok(actual_stroke) = path.stroke();
      assert_eq!(actual_fill.map(|item| item.paint()), fill.map(Ok));
      assert_eq!(actual_stroke.map(|item| item.paint()), stroke.map(Ok));
    }

    Ok(())
  }
}
