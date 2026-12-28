use std::sync::Arc;

use console_core_never::Never;
use console_core_scalable_vector_graphics_values::{Length, LengthUnit};

use super::converter;
use super::svgtree::{AId, EId, SvgNode};
use crate::{Group, Mask, MaskType, Node, NonEmptyString, NonZeroRect, Transform, Units};

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the resource cache share a single immutable mask definition when its coordinate system permits reuse"
  )
)]
type SharedMask = Arc<Mask>;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the resource cache share a single immutable mask definition when its coordinate system permits reuse"
  )
)]
fn share_mask(mask: Mask) -> Result<SharedMask, Never> {
  Ok(Arc::new(mask))
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the resource cache share a single immutable mask definition when its coordinate system permits reuse"
  )
)]
fn share_mask_again(mask: &SharedMask) -> Result<SharedMask, Never> {
  Ok(Arc::clone(mask))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every mask link enters the shared depth guard before resolving its children or following another mask"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Groups and the resource cache share a single immutable mask definition when its coordinate system permits reuse"
  )
)]
pub(crate) fn convert(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<Arc<Mask>>, console_core_never::Never> {
  let _depth = match cache.descend() {
    Ok(depth) => depth,
    Err(super::ConversionLimit) => return Ok(None),
  };

  match node.tag_name() {
    Ok(Some(EId::Mask)) => convert_mask(node, state, object_bbox, cache),
    Ok(Some(_) | None) => Ok(None),
  }
}

struct MaskAxes {
  units: Units,
  content_units: Units,
}

enum DefinedMask {
  Cached(SharedMask),
  Fresh(MaskAxes),
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn convert_mask(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> core::result::Result<Option<SharedMask>, console_core_never::Never> {
  let defined = match defined_mask(node, cache) {
    Ok(DefinedMask::Cached(mask)) => return Ok(Some(mask)),
    Ok(DefinedMask::Fresh(defined)) => defined,
  };

  build_mask(node, state, object_bbox, cache, defined)
}

fn defined_mask(node: SvgNode, cache: &mut converter::Cache) -> Result<DefinedMask, Never> {
  let Ok(authored_units) = node.attribute(AId::MaskUnits);
  let units = match authored_units {
    Some(units) => units,
    None => Units::ObjectBoundingBox,
  };
  let Ok(authored_content_units) = node.attribute(AId::MaskContentUnits);
  let content_units = match authored_content_units {
    Some(units_2) => units_2,
    None => Units::UserSpaceOnUse,
  };

  cached_mask(
    node,
    cache,
    MaskAxes {
      units,
      content_units,
    },
  )
}

fn cached_mask(
  node: SvgNode,
  cache: &mut converter::Cache,
  axes: MaskAxes,
) -> Result<DefinedMask, Never> {
  let cacheable = matches!(
    (axes.units, axes.content_units),
    (Units::UserSpaceOnUse, Units::UserSpaceOnUse)
  );
  let Ok(authored_id) = node.element_id();
  let existing = cache.masks.get(authored_id);

  match (cacheable.then_some(()), existing) {
    (Some(()), Some(mask)) => {
      let Ok(shared) = share_mask_again(mask);

      Ok(DefinedMask::Cached(shared))
    }
    (_, _) => Ok(DefinedMask::Fresh(axes)),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn build_mask(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
  axes: MaskAxes,
) -> Result<Option<SharedMask>, Never> {
  let Ok(authored_region) = mask_region(node, axes.units, state, object_bbox);
  let region = match authored_region {
    Some(region) => region,
    None => return Ok(None),
  };
  let id = match mask_id(node, cache) {
    Ok(None) => return Ok(None),
    Ok(Some(id)) => id,
  };

  store_mask(
    node,
    state,
    object_bbox,
    cache,
    MaskStore {
      id,
      region,
      content_units: axes.content_units,
    },
  )
}

fn mask_id(node: SvgNode, cache: &mut converter::Cache) -> Result<Option<NonEmptyString>, Never> {
  let Ok(authored_id) = node.element_id();
  let existing = cache.masks.get(authored_id);
  let Ok(source_id) = NonEmptyString::new(authored_id.to_owned());

  Ok(match (source_id, existing) {
    (Some(_), Some(_)) => {
      let Ok(generated) = cache.gen_mask_id();
      Some(generated)
    }
    (Some(id), None) => Some(id),
    (None, _) => None,
  })
}

struct MaskStore {
  id: NonEmptyString,
  region: MaskRegion,
  content_units: Units,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn store_mask(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
  store: MaskStore,
) -> Result<Option<SharedMask>, Never> {
  let Ok(cache_key) = store.id.get();
  let owned_key = cache_key.to_owned();
  let mask = match mask_definition(node, state, object_bbox, cache, store) {
    Ok(None) => return Ok(None),
    Ok(Some(mask)) => mask,
  };
  let Ok(mask_2) = share_mask(mask);
  let Ok(stored) = share_mask_again(&mask_2);
  cache.masks.insert(owned_key, stored);

  Ok(Some(mask_2))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn mask_definition(
  node: SvgNode,
  state: &converter::State,
  object_bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
  store: MaskStore,
) -> Result<Option<Mask>, Never> {
  let MaskStore {
    id,
    region,
    content_units,
  } = store;

  match region {
    MaskRegion::Empty(rect) => {
      let Ok(root) = Group::empty();

      Ok(Some(Mask {
        id,
        rect,
        kind: MaskType::Luminance,
        mask: None,
        root,
      }))
    }
    MaskRegion::Visible(rect) => render_mask(
      MaskDraw {
        node,
        id,
        rect,
        units: content_units,
        bbox: object_bbox,
      },
      state,
      cache,
    ),
  }
}

enum MaskRegion {
  Visible(NonZeroRect),
  Empty(NonZeroRect),
}

fn mask_region(
  node: SvgNode,
  units: Units,
  state: &converter::State,
  bbox: Option<NonZeroRect>,
) -> Result<Option<MaskRegion>, Never> {
  let Ok(offset) = Length::new(-10.0, LengthUnit::Percent);
  let Ok(extent) = Length::new(120.0, LengthUnit::Percent);
  let Ok(x) = node.convert_length(AId::X, units, state, offset);
  let Ok(y) = node.convert_length(AId::Y, units, state, offset);
  let Ok(w) = node.convert_length(AId::Width, units, state, extent);
  let Ok(h) = node.convert_length(AId::Height, units, state, extent);
  let Ok(candidate) = NonZeroRect::from_xywh(x, y, w, h);
  let region = match candidate {
    Some(rect) => rect,
    None => {
      let Ok(id) = node.element_id();
      console_core_logging::warn!("SVG mask {id:?} has an invalid region");

      return Ok(None);
    }
  };

  let Ok(classified) = classify_mask_region(units, bbox, region);

  Ok(Some(classified))
}

fn classify_mask_region(
  units: Units,
  bbox: Option<NonZeroRect>,
  region: NonZeroRect,
) -> Result<MaskRegion, Never> {
  Ok(match (units, bbox) {
    (Units::UserSpaceOnUse, _) => MaskRegion::Visible(region),
    (Units::ObjectBoundingBox, None) => MaskRegion::Empty(region),
    (Units::ObjectBoundingBox, Some(bounds)) => {
      let Ok(answer) = mapped_mask_region(region, bounds);

      answer
    }
  })
}

fn mapped_mask_region(region: NonZeroRect, bounds: NonZeroRect) -> Result<MaskRegion, Never> {
  Ok(match region.bbox_transform(bounds) {
    Ok(Some(mapped)) => MaskRegion::Visible(mapped),
    Ok(None) => MaskRegion::Empty(region),
  })
}

struct MaskDraw<'a> {
  node: SvgNode<'a, 'a>,
  id: NonEmptyString,
  rect: NonZeroRect,
  units: Units,
  bbox: Option<NonZeroRect>,
}

enum LinkedMask {
  Failed,
  None,
  Ready(SharedMask),
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Mask links reenter convert under its shared depth guard"
  )
)]
fn linked_mask(
  node: SvgNode,
  state: &converter::State,
  bbox: Option<NonZeroRect>,
  cache: &mut converter::Cache,
) -> Result<LinkedMask, Never> {
  let Ok(authored_link) = node.attribute::<SvgNode>(AId::Mask);

  match authored_link {
    None => Ok(LinkedMask::None),
    Some(link) => match convert(link, state, bbox, cache) {
      Ok(Some(mask)) => Ok(LinkedMask::Ready(mask)),
      Ok(None) => Ok(LinkedMask::Failed),
    },
  }
}

fn mask_kind(node: SvgNode) -> Result<MaskType, Never> {
  let Ok(authored_type) = node.attribute(AId::MaskType);

  Ok(match authored_type {
    Some("alpha") => MaskType::Alpha,
    Some(_) | None => MaskType::Luminance,
  })
}

enum ContentPlace {
  Ready,
  Empty,
}

fn place_mask_content(
  group: &mut Group,
  units: Units,
  bbox: Option<NonZeroRect>,
) -> Result<ContentPlace, Never> {
  match (units, bbox) {
    (Units::ObjectBoundingBox, Some(bounds)) => {
      let Ok(transform) = Transform::from_bbox(bounds);
      group.transform = transform;
      group.abs_transform = transform;
      Ok(ContentPlace::Ready)
    }
    (Units::ObjectBoundingBox, None) => {
      console_core_logging::warn!("SVG mask content on a shape with empty bounds");
      Ok(ContentPlace::Empty)
    }
    (Units::UserSpaceOnUse, _) => Ok(ContentPlace::Ready),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn mask_root(
  node: SvgNode,
  units: Units,
  bbox: Option<NonZeroRect>,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> Result<Option<Group>, Never> {
  let Ok(mut group) = Group::empty();

  match place_mask_content(&mut group, units, bbox) {
    Ok(ContentPlace::Empty) => return Ok(None),
    Ok(ContentPlace::Ready) => {}
  }

  let Ok(()) = converter::convert_children(node, state, cache, &mut group);

  match group.has_children() {
    Ok(crate::Presence::Absent) => Ok(None),
    Ok(crate::Presence::Present) => finish_mask_root(group, units),
  }
}

fn finish_mask_root(mut group: Group, units: Units) -> Result<Option<Group>, Never> {
  let Ok(_) = group.calculate_bounding_boxes();

  Ok(Some(match units {
    Units::UserSpaceOnUse => group,
    Units::ObjectBoundingBox => {
      let Ok(mut root) = Group::empty();
      root.children.push(Node::Group(Box::new(group)));
      let Ok(_) = root.calculate_bounding_boxes();

      root
    }
  }))
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each mask link acquires a ConversionDepth guard in convert and mask children enter the same budget in convert_element"
  )
)]
fn render_mask(
  draw: MaskDraw<'_>,
  state: &converter::State,
  cache: &mut converter::Cache,
) -> Result<Option<Mask>, Never> {
  let MaskDraw {
    node,
    id,
    rect,
    units,
    bbox,
  } = draw;
  let mask = match linked_mask(node, state, bbox, cache) {
    Ok(LinkedMask::Failed) => return Ok(None),
    Ok(LinkedMask::None) => None,
    Ok(LinkedMask::Ready(mask)) => Some(mask),
  };
  let Ok(kind) = mask_kind(node);

  match mask_root(node, units, bbox, state, cache) {
    Ok(None) => Ok(None),
    Ok(Some(root)) => Ok(Some(Mask {
      id,
      rect,
      kind,
      mask,
      root,
    })),
  }
}
