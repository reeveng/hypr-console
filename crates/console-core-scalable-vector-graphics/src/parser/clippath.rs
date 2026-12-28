use console_core_computer_concepts::Equality;
use std::str::FromStr;
use std::sync::Arc;

use super::converter;
use super::svgtree::{AId, EId, SvgNode};
use crate::{ClipPath, Group, NonEmptyString, NonZeroRect, Transform, Units};

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "A compiled immutable clip can be reused by any group and by the parser cache"
  )
)]
type SharedClip = Arc<ClipPath>;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "A compiled immutable clip can be reused by any group and by the parser cache"
  )
)]
fn share_clip(clip: ClipPath) -> core::result::Result<SharedClip, console_core_never::Never> {
  Ok(Arc::new(clip))
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "A compiled immutable clip can be reused by any group and by the parser cache"
  )
)]
fn share_clip_again(
  clip: &SharedClip,
) -> core::result::Result<SharedClip, console_core_never::Never> {
  Ok(clip.clone())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every linked or nested clip enters Cache::descend before walking its referenced elements"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "A compiled immutable clip can be reused by any group and by the parser cache"
  )
)]
pub(crate) fn convert(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Arc<ClipPath>>, console_core_never::Never> {
  let _depth = match cache.descend() {
    Ok(depth) => depth,
    Err(super::ConversionLimit) => return Ok(None),
  };
  let Ok(tag_name) = node.tag_name();

  match Equality::from(tag_name == Some(EId::ClipPath)) {
    Equality::Unequal => Ok(None),
    Equality::Equal => convert_clip_path(node, state, object_bbox, cache),
  }
}

enum PreparedClip {
  Cached(SharedClip),
  Fresh(ClipFrame),
}

struct ClipFrame {
  transform: Transform,
  units: Units,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked clips enter Cache::descend in convert and each child subtree is guarded by convert_clip_path_elements"
  )
)]
fn convert_clip_path(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<SharedClip>, console_core_never::Never> {
  let prepared = match clip_frame(node, state, cache) {
    Ok(None) => return Ok(None),
    Ok(Some(prepared)) => prepared,
  };

  match prepared {
    PreparedClip::Cached(clip) => Ok(Some(clip)),
    PreparedClip::Fresh(frame) => render_fresh_clip(node, state, object_bbox, cache, frame),
  }
}

fn clip_frame(
  node: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<PreparedClip>, console_core_never::Never> {
  let Ok(explicit_value) = resolve_clip_path_transform(node, state);
  let transform = match explicit_value {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(attribute) = node.attribute(AId::ClipPathUnits);
  let units = match attribute {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Units::UserSpaceOnUse,
  };

  reuse_or_fresh(node, cache, transform, units)
}

fn reuse_or_fresh(
  node: SvgNode,
  cache: &mut converter::Cache,
  transform: Transform,
  units: Units,
) -> core::result::Result<Option<PreparedClip>, console_core_never::Never> {
  let reuse = converter::DefinitionReuse::from(units == Units::UserSpaceOnUse);

  match reuse {
    converter::DefinitionReuse::Shared => {
      let Ok(element_id) = node.element_id();

      match cache.clip_paths.get(element_id) {
        Some(clip) => {
          let Ok(shared) = share_clip_again(clip);

          Ok(Some(PreparedClip::Cached(shared)))
        }
        None => Ok(Some(PreparedClip::Fresh(ClipFrame { transform, units }))),
      }
    }
    converter::DefinitionReuse::PerObject => {
      Ok(Some(PreparedClip::Fresh(ClipFrame { transform, units })))
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked clips enter Cache::descend in convert and each child subtree is guarded by convert_clip_path_elements"
  )
)]
fn render_fresh_clip(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
  frame: ClipFrame,
) -> core::result::Result<Option<SharedClip>, console_core_never::Never> {
  let transform = match place_clip_transform(&frame, object_bbox) {
    Ok(None) => return Ok(None),
    Ok(Some(transform)) => transform,
  };

  compose_clip(
    node,
    state,
    object_bbox,
    cache,
    ClipPlacement {
      transform,
      units: frame.units,
    },
  )
}

struct ClipPlacement {
  transform: Transform,
  units: Units,
}

fn place_clip_transform(
  frame: &ClipFrame,
  object_bbox: Option<NonZeroRect>,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  match frame.units {
    Units::UserSpaceOnUse => Ok(Some(frame.transform)),
    Units::ObjectBoundingBox => bbox_clip_transform(frame.transform, object_bbox),
  }
}

fn bbox_clip_transform(
  transform: Transform,
  object_bbox: Option<NonZeroRect>,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  let object_bbox_2 = match object_bbox {
    Some(value) => value,
    None => {
      console_core_logging::warn!("Clipping of zero-sized shapes is not allowed.");
      return Ok(None);
    }
  };
  let Ok(ts) = Transform::from_bbox(object_bbox_2);
  let Ok(pre_concat) = transform.pre_concat(ts);

  Ok(Some(pre_concat))
}

enum LinkedClip {
  Stop,
  Ready(Option<SharedClip>),
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked clips enter Cache::descend in convert and each child subtree is guarded by convert_clip_path_elements"
  )
)]
fn compose_clip(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
  placement: ClipPlacement,
) -> core::result::Result<Option<SharedClip>, console_core_never::Never> {
  let clip_path = match linked_clip_path(node, state, object_bbox, cache) {
    Ok(LinkedClip::Stop) => return Ok(None),
    Ok(LinkedClip::Ready(clip_path)) => clip_path,
  };

  let id = match clip_identity(node, cache, placement.units) {
    Ok(None) => return Ok(None),
    Ok(Some(id)) => id,
  };

  store_clip(
    node,
    state,
    cache,
    StoredClip {
      id,
      transform: placement.transform,
      clip_path,
    },
  )
}

struct StoredClip {
  id: NonEmptyString,
  transform: Transform,
  clip_path: Option<SharedClip>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every linked or nested clip enters Cache::descend before walking its referenced elements"
  )
)]
fn linked_clip_path(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> core::result::Result<LinkedClip, console_core_never::Never> {
  let Ok(node_attribute) = node.attribute::<SvgNode>(AId::ClipPath);

  match node_attribute {
    None => Ok(LinkedClip::Ready(None)),
    Some(link) => {
      let Ok(clip_path) = convert(link, state, object_bbox, cache);

      match crate::Presence::from(clip_path.is_some()) {
        crate::Presence::Absent => Ok(LinkedClip::Stop),
        crate::Presence::Present => Ok(LinkedClip::Ready(clip_path)),
      }
    }
  }
}

fn clip_identity(
  node: SvgNode,
  cache: &mut converter::Cache,
  units: Units,
) -> core::result::Result<Option<NonEmptyString>, console_core_never::Never> {
  let Ok(element_id) = node.element_id();
  let Ok(non_empty_string) = NonEmptyString::new(element_id.to_string());
  let id = match non_empty_string {
    Some(value) => value,
    None => return Ok(None),
  };

  disambiguate_clip_id(id, cache, units)
}

fn disambiguate_clip_id(
  id: NonEmptyString,
  cache: &mut converter::Cache,
  units: Units,
) -> core::result::Result<Option<NonEmptyString>, console_core_never::Never> {
  let reuse = converter::DefinitionReuse::from(units == Units::UserSpaceOnUse);

  match reuse {
    converter::DefinitionReuse::Shared => Ok(Some(id)),
    converter::DefinitionReuse::PerObject => {
      let Ok(name) = id.get();

      match crate::Presence::from(cache.clip_paths.contains_key(name)) {
        crate::Presence::Present => {
          let Ok(new_id) = cache.gen_clip_path_id();
          Ok(Some(new_id))
        }
        crate::Presence::Absent => Ok(Some(id)),
      }
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Linked clips enter Cache::descend in convert and each child subtree is guarded by convert_clip_path_elements"
  )
)]
fn store_clip(
  node: SvgNode,
  state: &converter::State,
  cache: &mut converter::Cache,
  stored: StoredClip,
) -> core::result::Result<Option<SharedClip>, console_core_never::Never> {
  let StoredClip {
    id,
    transform,
    clip_path,
  } = stored;
  let id_copy = ({
    let Ok(explicit_value) = id.get();
    explicit_value
  })
  .to_string();
  let Ok(root) = Group::empty();
  let mut clip = ClipPath {
    id,
    transform,
    clip_path,
    root,
  };
  let mut clip_state = state.clone();
  clip_state.paint_scope = converter::PaintScope::ClipOutline;
  let Ok(()) = converter::convert_clip_path_elements(node, &clip_state, cache, &mut clip.root);
  let Ok(has_children) = clip.root.has_children();

  Ok(match has_children {
    crate::Presence::Present => {
      let Ok(_) = clip.root.calculate_bounding_boxes();
      let Ok(clip_2) = share_clip(clip);
      let Ok(stored_2) = share_clip_again(&clip_2);
      cache.clip_paths.insert(id_copy, stored_2);
      Some(clip_2)
    }
    crate::Presence::Absent => None,
  })
}

fn resolve_clip_path_transform(
  node: SvgNode,
  state: &converter::State,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  let Ok(attribute) = node.attribute(AId::Transform);
  let value: &str = match attribute {
    Some(v) => v,
    None => return Ok(Some(Transform::default())),
  };

  let ts = match console_core_scalable_vector_graphics_values::Transform::from_str(value) {
    Ok(v) => v,
    Err(problem) => {
      console_core_logging::warn!(
        "Failed to parse {} value {value:?}: {problem}",
        AId::Transform
      );
      return Ok(None);
    }
  };
  let Ok(row) = clip_transform_row(ts);

  clip_transform_if_valid(node, state, row)
}

fn clip_transform_row(
  ts: console_core_scalable_vector_graphics_values::Transform,
) -> core::result::Result<Transform, console_core_never::Never> {
  let Ok(a) = ::console_core_number_conversion::nearest_f32_from_f64(ts.a);
  let Ok(b) = ::console_core_number_conversion::nearest_f32_from_f64(ts.b);
  let Ok(c) = ::console_core_number_conversion::nearest_f32_from_f64(ts.c);
  let Ok(d) = ::console_core_number_conversion::nearest_f32_from_f64(ts.d);
  let Ok(e) = ::console_core_number_conversion::nearest_f32_from_f64(ts.e);
  let Ok(f) = ::console_core_number_conversion::nearest_f32_from_f64(ts.f);

  Transform::from_row(a, b, c, d, e, f)
}

fn clip_transform_if_valid(
  node: SvgNode,
  state: &converter::State,
  row: Transform,
) -> core::result::Result<Option<Transform>, console_core_never::Never> {
  let Ok(is_valid) = row.is_valid();

  Ok(match is_valid {
    console_core_paths::IsValidAnswer::Yes => {
      let Ok(resolve_transform) = node.resolve_transform(AId::Transform, state);

      Some(resolve_transform)
    }
    console_core_paths::IsValidAnswer::No => None,
  })
}
