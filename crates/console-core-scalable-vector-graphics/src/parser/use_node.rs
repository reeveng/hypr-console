use console_core_computer_concepts::Equality;
use std::sync::Arc;

use console_core_scalable_vector_graphics_values::{Length, LengthUnit};

use super::svgtree::{AId, EId, SvgNode};
use super::{converter, style};
use crate::tree::{ContextElement, GroupPaintContext};
use crate::{Group, IsValidLength, Node, NonZeroRect, Path, Size, Transform, ViewBox};

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Use children consume the same element or clip conversion budget as their enclosing context"
  )
)]
pub(crate) fn convert(
  node: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(first_child) = node.first_child();

  match first_child {
    Some(child) => convert_use_target(node, child, state, cache, parent),
    None => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Use children consume the same element or clip conversion budget as their enclosing context"
  )
)]
fn convert_use_target(
  node: SvgNode,
  child: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(target_tag) = child.tag_name();

  match (state.paint_scope, target_tag) {
    (converter::PaintScope::ClipOutline, Some(EId::Symbol)) => Ok(()),
    (_, _) => prepared_use(
      UseTarget {
        node,
        child,
        target_tag,
      },
      state,
      cache,
      parent,
    ),
  }
}

struct UseDraw<'a, 'input> {
  node: SvgNode<'a, 'input>,
  child: SvgNode<'a, 'input>,
  target_tag: Option<EId>,
  use_state: converter::State<'a>,
  orig: Transform,
  viewport: Transform,
}

struct UseTarget<'a, 'input> {
  node: SvgNode<'a, 'input>,
  child: SvgNode<'a, 'input>,
  target_tag: Option<EId>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The use element holds a ConversionDepth guard and referenced children must enter convert_element again"
  )
)]
fn prepared_use(
  target: UseTarget<'_, '_>,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(use_state) = use_context(target.node, state, cache);
  let Ok(orig) = target.node.resolve_transform(AId::Transform, state);
  let Ok(viewport) = use_offset(target.node, &use_state);
  let draw = UseDraw {
    node: target.node,
    child: target.child,
    target_tag: target.target_tag,
    use_state,
    orig,
    viewport,
  };

  match target.target_tag {
    Some(EId::Symbol) => symbol_use(draw, cache, parent),
    Some(_) | None => plain_use(draw, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The use element holds a ConversionDepth guard and referenced children must enter convert_element again"
  )
)]
fn use_context<'state>(
  node: SvgNode<'_, '_>,
  state: &'state converter::State<'state>,
  cache: &mut converter::Cache<'_>,
) -> core::result::Result<converter::State<'state>, console_core_never::Never> {
  let mut use_state = state.clone();
  let Ok(fill) = style::resolve_fill(node, style::ObjectBounds::Available, state, cache);
  let Ok(stroke) = style::resolve_stroke(node, style::ObjectBounds::Available, state, cache);
  use_state.context_paint = converter::ContextPaint {
    fill: fill.map(|mut paint| {
      paint.context_element = Some(ContextElement::UseNode);
      paint
    }),
    stroke: stroke.map(|mut paint| {
      paint.context_element = Some(ContextElement::UseNode);
      paint
    }),
  };

  Ok(use_state)
}

fn use_offset(
  node: SvgNode,
  use_state: &converter::State,
) -> core::result::Result<Transform, console_core_never::Never> {
  let viewport = Transform::default();
  let Ok(zero) = Length::zero();
  let Ok(x) = node.convert_user_length(AId::X, use_state, zero);
  let Ok(length_zero) = Length::zero();
  let Ok(y) = node.convert_user_length(AId::Y, use_state, length_zero);
  let Ok(pre_translate) = viewport.pre_translate_by(::console_core_paths::Point { x, y });

  Ok(pre_translate)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Use children consume the same element or clip conversion budget as their enclosing context"
  )
)]
fn symbol_use(
  mut draw: UseDraw<'_, '_>,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(view_box) = symbol_view_box(draw.node, &draw.use_state);
  draw.use_state.view_box = view_box;
  let Ok(viewport) = apply_viewbox(draw.node, draw.child, &draw.use_state, draw.viewport);
  draw.viewport = viewport;
  let Ok(clip) = get_clip_rect(draw.node, draw.child, &draw.use_state);

  match clip {
    Some(clip_rect) => append_clipped_symbol(
      SymbolCall {
        node: draw.node,
        child: draw.child,
        clip_rect,
        transforms: SymbolTransforms {
          group: draw.orig,
          viewport: draw.viewport,
        },
      },
      &draw.use_state,
      cache,
      parent,
    ),
    None => unclipped_symbol(draw, cache, parent),
  }
}

fn symbol_view_box(
  node: SvgNode,
  use_state: &converter::State,
) -> core::result::Result<NonZeroRect, console_core_never::Never> {
  let Ok(x) = use_state.view_box.x();
  let Ok(y) = use_state.view_box.y();
  let Ok(inherited_width) = use_state.view_box.width();
  let Ok(inherited_height) = use_state.view_box.height();
  let Ok(width) = use_extent(
    node,
    use_state,
    AId::Width,
    crate::UserLength(inherited_width),
  );
  let Ok(height) = use_extent(
    node,
    use_state,
    AId::Height,
    crate::UserLength(inherited_height),
  );
  let Ok(non_zero_rect) = NonZeroRect::from_xywh(x, y, width, height);

  Ok(match non_zero_rect {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => use_state.view_box,
  })
}

fn use_extent(
  node: SvgNode,
  use_state: &converter::State,
  attribute: AId,
  crate::UserLength(inherited): crate::UserLength,
) -> core::result::Result<f32, console_core_never::Never> {
  let Ok(has_attribute) = node.has_attribute(attribute);

  match has_attribute {
    crate::Presence::Present => {
      let Ok(def) = Length::new(100.0, LengthUnit::Percent);
      let Ok(convert_user_length) = node.convert_user_length(attribute, use_state, def);

      Ok(convert_user_length)
    }
    crate::Presence::Absent => Ok(inherited),
  }
}

fn apply_viewbox(
  node: SvgNode,
  child: SvgNode,
  use_state: &converter::State,
  viewport: Transform,
) -> core::result::Result<Transform, console_core_never::Never> {
  let Ok(viewbox) = viewbox_transform(node, child, use_state);

  match viewbox {
    Some(ts) => viewport.pre_concat(ts),
    None => Ok(viewport),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Use children consume the same element or clip conversion budget as their enclosing context"
  )
)]
fn unclipped_symbol(
  draw: UseDraw<'_, '_>,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(orig) = draw.orig.pre_concat(draw.viewport);
  let Ok(convert_group) = converter::convert_group(
    converter::GroupCall {
      node: draw.node,
      requirement: converter::GroupRequirement::AsNeeded,
      collect_children: &|cache_3, g| {
        let Ok(()) = convert_children(
          ChildWalk {
            node: draw.child,
            transform: orig,
            paint_context: GroupPaintContext::ParentBounds,
          },
          &draw.use_state,
          cache_3,
          g,
        );
      },
    },
    &draw.use_state,
    cache,
    parent,
  );

  match convert_group {
    Some(mut g) => {
      g.paint_context = GroupPaintContext::OwnBounds;
      g.transform = Transform::default();
      parent.children.push(Node::Group(Box::new(g)));

      Ok(())
    }
    None => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Use children consume the same element or clip conversion budget as their enclosing context"
  )
)]
fn plain_use(
  mut draw: UseDraw<'_, '_>,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(orig) = draw.orig.pre_concat(draw.viewport);

  match draw.target_tag {
    Some(EId::Svg) => {
      draw.use_state.use_size = (None, None);
      let Ok(width) = authored_use_size(draw.node, AId::Width, &draw.use_state);
      let Ok(height) = authored_use_size(draw.node, AId::Height, &draw.use_state);
      draw.use_state.use_size = (width, height);
    }
    Some(_) | None => {}
  }

  convert_children(
    ChildWalk {
      node: draw.node,
      transform: orig,
      paint_context: GroupPaintContext::OwnBounds,
    },
    &draw.use_state,
    cache,
    parent,
  )
}

fn authored_use_size(
  node: SvgNode,
  attribute: AId,
  state: &converter::State,
) -> Result<Option<f32>, console_core_never::Never> {
  match node.has_attribute(attribute) {
    Ok(crate::Presence::Absent) => Ok(None),
    Ok(crate::Presence::Present) => {
      let Ok(fallback) = Length::new(100.0, LengthUnit::Percent);
      let Ok(value) = node.convert_user_length(attribute, state, fallback);

      Ok(Some(value))
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Children of nested SVG viewports share the enclosing element conversion budget"
  )
)]
pub(crate) fn convert_svg(
  node: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(placed) = svg_placement(node, state);
  let Ok(new_state) = svg_view_state(node, state, placed);
  let Ok(clip) = get_clip_rect(node, node, state);

  match clip {
    Some(clip_rect) => clipped_svg(
      SvgClip {
        node,
        clip_rect,
        placed,
        state,
        new_state: &new_state,
      },
      cache,
      parent,
    ),
    None => unclipped_svg(node, placed, &new_state, cache, parent),
  }
}

#[derive(Clone, Copy)]
struct SvgPlacement {
  orig: Transform,
  viewport: Transform,
  origin: console_core_paths::Point,
}

fn svg_placement(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<SvgPlacement, console_core_never::Never> {
  let Ok(orig) = node.resolve_transform(AId::Transform, state);
  let mut viewport = Transform::default();
  let Ok(zero) = Length::zero();
  let Ok(x) = node.convert_user_length(AId::X, state, zero);
  let Ok(length_zero) = Length::zero();
  let Ok(y) = node.convert_user_length(AId::Y, state, length_zero);
  let Ok(pre_translate) = viewport.pre_translate_by(::console_core_paths::Point { x, y });
  viewport = pre_translate;
  let Ok(viewbox) = viewbox_transform(node, node, state);

  match viewbox {
    Some(ts) => {
      let Ok(pre_concat) = viewport.pre_concat(ts);
      viewport = pre_concat;
    }
    None => {}
  }

  Ok(SvgPlacement {
    orig,
    viewport,
    origin: console_core_paths::Point { x, y },
  })
}

fn svg_view_state<'state>(
  node: SvgNode<'_, '_>,
  state: &'state converter::State<'state>,
  placed: SvgPlacement,
) -> core::result::Result<converter::State<'state>, console_core_never::Never> {
  let mut new_state = state.clone();
  let Ok(viewbox) = node.parse_viewbox();

  new_state.view_box = match viewbox {
    Some(vb) => vb,
    None => {
      let Ok(bounds) = svg_fallback_view(node, state, placed);

      bounds
    }
  };

  Ok(new_state)
}

fn svg_fallback_view(
  node: SvgNode,
  state: &converter::State,
  placed: SvgPlacement,
) -> core::result::Result<NonZeroRect, console_core_never::Never> {
  let Ok((width, height)) = use_node_size(node, state);
  let Ok((width_2, height_2)) =
    apply_use_size(state, crate::UserLength(width), crate::UserLength(height));
  let Ok(non_zero_rect) =
    NonZeroRect::from_xywh(placed.origin.x, placed.origin.y, width_2, height_2);

  Ok(match non_zero_rect {
    Some(bounds) => bounds,
    None => state.view_box,
  })
}

struct SvgClip<'a, 'input> {
  node: SvgNode<'a, 'input>,
  clip_rect: NonZeroRect,
  placed: SvgPlacement,
  state: &'a converter::State<'a>,
  new_state: &'a converter::State<'a>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child of the clipped subtree enters the conversion depth guard in convert_element"
  )
)]
fn clipped_svg(
  clip: SvgClip<'_, '_>,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(mut g) = clip_element(
    clip.node,
    clip.clip_rect,
    clip.placed.orig,
    clip.state,
    cache,
  );
  let Ok(pre_concat) = parent.abs_transform.pre_concat(clip.placed.orig);
  g.abs_transform = pre_concat;
  let Ok(()) = convert_children(
    ChildWalk {
      node: clip.node,
      transform: clip.placed.viewport,
      paint_context: GroupPaintContext::ParentBounds,
    },
    clip.new_state,
    cache,
    &mut g,
  );
  let Ok(_) = g.calculate_bounding_boxes();
  parent.children.push(Node::Group(Box::new(g)));

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Children of nested SVG viewports share the enclosing element conversion budget"
  )
)]
fn unclipped_svg(
  node: SvgNode,
  placed: SvgPlacement,
  new_state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(pre_concat) = placed.orig.pre_concat(placed.viewport);
  let Ok(()) = convert_children(
    ChildWalk {
      node,
      transform: pre_concat,
      paint_context: GroupPaintContext::ParentBounds,
    },
    new_state,
    cache,
    parent,
  );

  Ok(())
}

struct SymbolTransforms {
  group: Transform,
  viewport: Transform,
}

struct SymbolCall<'a, 'input> {
  node: SvgNode<'a, 'input>,
  child: SvgNode<'a, 'input>,
  clip_rect: NonZeroRect,
  transforms: SymbolTransforms,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child of the clipped subtree enters the conversion depth guard in convert_element"
  )
)]
fn append_clipped_symbol(
  call: SymbolCall<'_, '_>,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> Result<(), console_core_never::Never> {
  let Ok(mut group) = clip_element(
    call.node,
    call.clip_rect,
    call.transforms.group,
    state,
    cache,
  );
  group.abs_transform = parent.abs_transform;
  let Ok(symbol) = converter::convert_group(
    converter::GroupCall {
      node: call.node,
      requirement: converter::GroupRequirement::Required,
      collect_children: &|child_cache, symbol_group| {
        let Ok(()) = convert_children(
          ChildWalk {
            node: call.child,
            transform: call.transforms.viewport,
            paint_context: GroupPaintContext::ParentBounds,
          },
          state,
          child_cache,
          symbol_group,
        );
      },
    },
    state,
    cache,
    &mut group,
  );

  match symbol {
    Some(mut rendered) => {
      group.paint_context = GroupPaintContext::OwnBounds;
      rendered.id.clear();
      rendered.transform = Transform::default();
      group.children.push(Node::Group(Box::new(rendered)));
    }
    None => {}
  }

  match group.has_children() {
    Ok(crate::Presence::Absent) => {}
    Ok(crate::Presence::Present) => {
      let Ok(_) = group.calculate_bounding_boxes();
      parent.children.push(Node::Group(Box::new(group)));
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The viewport clip and its outline are immutable when published in the SVG scene"
  )
)]
fn clip_element(
  node: SvgNode,
  clip_rect: NonZeroRect,
  transform: Transform,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Group, console_core_never::Never> {
  let Ok(gen_clip_path_id) = cache.gen_clip_path_id();
  let Ok(mut clip_path) = crate::ClipPath::empty(gen_clip_path_id);

  let Ok(rect) = clip_rect.to_rect();
  let Ok(path_builder) = console_core_paths::PathBuilder::from_rect(rect);

  match Path::new_simple(Arc::new(path_builder)) {
    Ok(Some(mut outline)) => {
      outline.fill = Some(crate::Fill::default());
      clip_path.root.children.push(Node::Path(Box::new(outline)));
    }
    Ok(None) => console_core_logging::debug!("Could not construct an SVG viewport clip outline"),
  }

  let id = match state.parent_markers.len() {
    0 => {
      let Ok(element_id) = node.element_id();

      element_id.to_string()
    }
    1.. => String::new(),
  };

  Ok(Group {
    id,
    transform,
    clip_path: Some(Arc::new(clip_path)),
    ..({
      let Ok(explicit_value) = Group::empty();
      explicit_value
    })
  })
}

#[derive(Clone, Copy)]
struct ChildWalk<'a, 'input> {
  node: SvgNode<'a, 'input>,
  transform: Transform,
  paint_context: GroupPaintContext,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Both drawing and clip children reenter a guarded conversion entry point"
  )
)]
fn convert_children(
  walk: ChildWalk<'_, '_>,
  state: &converter::State,
  cache: &mut converter::Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let parent_abs_transform = parent.abs_transform;
  let Ok(requirement) = child_requirement(walk.transform);
  let Ok(convert_group) = converter::convert_group(
    converter::GroupCall {
      node: walk.node,
      requirement,
      collect_children: &|cache_2, g| {
        let Ok(()) = place_child_group(walk, parent_abs_transform, state, cache_2, g);
      },
    },
    state,
    cache,
    parent,
  );

  attach_child_group(parent, convert_group)
}

fn child_requirement(
  transform: Transform,
) -> core::result::Result<converter::GroupRequirement, console_core_never::Never> {
  let Ok(is_identity) = transform.is_identity();

  Ok(match is_identity {
    console_core_paths::IsIdentityAnswer::Yes => converter::GroupRequirement::AsNeeded,
    console_core_paths::IsIdentityAnswer::No => converter::GroupRequirement::Required,
  })
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Both drawing and clip children reenter a guarded conversion entry point"
  )
)]
fn place_child_group(
  walk: ChildWalk<'_, '_>,
  parent_abs_transform: Transform,
  state: &converter::State,
  cache: &mut converter::Cache,
  g: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  g.transform = walk.transform;
  let Ok(pre_concat) = parent_abs_transform.pre_concat(walk.transform);
  g.abs_transform = pre_concat;
  g.paint_context = walk.paint_context;

  match state.paint_scope {
    converter::PaintScope::ClipOutline => {
      converter::convert_clip_path_elements(walk.node, state, cache, g)
    }
    converter::PaintScope::Normal => converter::convert_children(walk.node, state, cache, g),
  }
}

fn attach_child_group(
  parent: &mut Group,
  convert_group: Option<Group>,
) -> core::result::Result<(), console_core_never::Never> {
  match convert_group {
    Some(g) => {
      parent.children.push(Node::Group(Box::new(g)));

      Ok(())
    }
    None => Ok(()),
  }
}

fn get_clip_rect(
  use_node: SvgNode,
  symbol_node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  let Ok(clips) = overflow_clips(symbol_node);

  match clips {
    crate::Presence::Present => clipped_use_rect(use_node, state),
    crate::Presence::Absent => Ok(None),
  }
}

fn overflow_clips(
  symbol_node: SvgNode,
) -> core::result::Result<crate::Presence, console_core_never::Never> {
  let Ok(attribute) = symbol_node.attribute(AId::Overflow);

  Ok(match attribute {
    Some("visible") | Some("auto") => crate::Presence::Absent,
    Some(_) | None => crate::Presence::Present,
  })
}

fn clipped_use_rect(
  use_node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  let Ok(needed) = svg_use_has_size(use_node, state);

  match needed {
    crate::Presence::Present => measured_clip_rect(use_node, state),
    crate::Presence::Absent => Ok(None),
  }
}

fn svg_use_has_size(
  use_node: SvgNode,
  state: &converter::State,
) -> core::result::Result<crate::Presence, console_core_never::Never> {
  let Ok(tag_name) = use_node.tag_name();

  match (tag_name, state.use_size) {
    (Some(EId::Svg), (None, None)) => svg_dimensions_present(use_node),
    (_, _) => Ok(crate::Presence::Present),
  }
}

fn svg_dimensions_present(
  use_node: SvgNode,
) -> core::result::Result<crate::Presence, console_core_never::Never> {
  let Ok(width) = use_node.has_attribute(AId::Width);
  let Ok(height) = use_node.has_attribute(AId::Height);

  Ok(match (width, height) {
    (crate::Presence::Present, crate::Presence::Present) => crate::Presence::Present,
    (crate::Presence::Absent, _) | (_, crate::Presence::Absent) => crate::Presence::Absent,
  })
}

struct ClipBox {
  origin: console_core_paths::Point,
  width: crate::UserLength,
  height: crate::UserLength,
}

fn measured_clip_rect(
  use_node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  let Ok(mut box_) = clip_origin_size(use_node, state);
  let Ok(tag_name) = use_node.tag_name();

  match Equality::from(tag_name == Some(EId::Svg)) {
    Equality::Equal => {
      let Ok((width, height)) = apply_use_size(state, box_.width, box_.height);
      box_.width = crate::UserLength(width);
      box_.height = crate::UserLength(height);
    }
    Equality::Unequal => {}
  }

  valid_clip_rect(box_)
}

fn clip_origin_size(
  use_node: SvgNode,
  state: &converter::State,
) -> core::result::Result<ClipBox, console_core_never::Never> {
  let Ok(zero) = Length::zero();
  let Ok(x) = use_node.convert_user_length(AId::X, state, zero);
  let Ok(length_zero) = Length::zero();
  let Ok(y) = use_node.convert_user_length(AId::Y, state, length_zero);
  let Ok((width, height)) = use_node_size(use_node, state);

  Ok(ClipBox {
    origin: console_core_paths::Point { x, y },
    width: crate::UserLength(width),
    height: crate::UserLength(height),
  })
}

fn valid_clip_rect(
  box_: ClipBox,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  match (
    box_.width.0.length_validity(),
    box_.height.0.length_validity(),
  ) {
    (crate::LengthValidity::Valid, crate::LengthValidity::Valid) => {
      let Ok(non_zero_rect) =
        NonZeroRect::from_xywh(box_.origin.x, box_.origin.y, box_.width.0, box_.height.0);

      Ok(non_zero_rect)
    }
    (_, _) => Ok(None),
  }
}

fn apply_use_size(
  state: &converter::State,
  crate::UserLength(width): crate::UserLength,
  crate::UserLength(height): crate::UserLength,
) -> core::result::Result<(f32, f32), console_core_never::Never> {
  let width_2 = match state.use_size.0 {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => width,
  };
  let height_2 = match state.use_size.1 {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => height,
  };

  Ok((width_2, height_2))
}

fn use_node_size(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<(f32, f32), console_core_never::Never> {
  let Ok(def) = Length::new(100.0, LengthUnit::Percent);
  let Ok(w) = node.convert_user_length(AId::Width, state, def);
  let Ok(h) = node.convert_user_length(AId::Height, state, def);

  Ok((w, h))
}

fn viewbox_transform(
  node: SvgNode,
  linked: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  let Ok(size) = viewport_size(node, state);
  let size_2 = match size {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(viewbox) = linked.parse_viewbox();
  let rect = match viewbox {
    Some(value) => value,
    None => return Ok(None),
  };

  viewbox_to_transform(linked, rect, size_2)
}

fn viewport_size(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<Size>, console_core_never::Never> {
  let Ok((width, height)) = use_node_size(node, state);
  let Ok(tag_name) = node.tag_name();
  let Ok((width_2, height_2)) = match Equality::from(tag_name == Some(EId::Svg)) {
    Equality::Equal => apply_use_size(state, crate::UserLength(width), crate::UserLength(height)),
    Equality::Unequal => Ok((width, height)),
  };

  Size::from_wh(width_2, height_2)
}

fn viewbox_to_transform(
  linked: SvgNode,
  rect: NonZeroRect,
  size: Size,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  let Ok(attribute) = linked.attribute(AId::PreserveAspectRatio);
  let aspect = match attribute {
    Some(value) => value,
    None => console_core_scalable_vector_graphics_values::AspectRatio::default(),
  };
  let view_box = ViewBox { rect, aspect };
  let Ok(transform) = view_box.to_transform(size);

  Ok(Some(transform))
}
