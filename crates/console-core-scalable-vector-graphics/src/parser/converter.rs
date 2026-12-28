use console_core_computer_concepts::Equality;
use console_core_paths::{StrictNormalized, StrictNum};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

#[cfg(feature = "text")]
use crate::{FontVariation, GlyphId};
#[cfg(feature = "text")]
use console_core_font_database::Database;
#[cfg(feature = "text")]
use console_core_font_database::ID;
use console_core_paths::PathBuilder;
use console_core_scalable_vector_graphics_values::{
  Length, LengthUnit, PaintOrderKind, TransformOrigin,
};

use super::svgtree::{self, AId, EId, FromValue, SvgNode};
use super::units::{self, convert_length};
use super::{ConversionDepth, ConversionLimit, Error, Options, marker};
#[cfg(feature = "text")]
use crate::flatten::BitmapImage;
use crate::parser::paint_server::process_paint;
#[cfg(feature = "text")]
use crate::text::flatten::DatabaseExt;
use crate::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaintScope {
  Normal,
  ClipOutline,
}

#[derive(Clone, Copy)]
pub(super) enum DefinitionReuse {
  Shared,
  PerObject,
}

impl From<bool> for DefinitionReuse {
  fn from(reusable: bool) -> Self {
    match reusable {
      true => Self::Shared,
      false => Self::PerObject,
    }
  }
}

#[derive(Clone, Default)]
pub(crate) struct ContextPaint {
  pub(crate) fill: Option<Fill>,
  pub(crate) stroke: Option<Stroke>,
}

#[derive(Clone)]
pub struct State<'a> {
  pub(crate) paint_scope: PaintScope,
  pub(crate) parent_markers: Vec<SvgNode<'a, 'a>>,

  pub(crate) context_paint: ContextPaint,

  pub(crate) view_box: NonZeroRect,

  pub(crate) use_size: (Option<f32>, Option<f32>),
  pub(crate) opt: &'a Options<'a>,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The converter shares immutable resource definitions between references and maintains a copy-on-write font catalogue"
  )
)]
pub struct Cache<'a> {
  #[cfg(feature = "text")]
  pub console_core_font_database: Arc<Database>,

  #[cfg(feature = "text")]
  cache_outline: HashMap<(ID, GlyphId, Vec<FontVariation>), Option<console_core_paths::Path>>,
  #[cfg(feature = "text")]
  cache_colr: HashMap<(ID, GlyphId, Vec<FontVariation>), Option<Tree>>,
  #[cfg(feature = "text")]
  cache_svg: HashMap<(ID, GlyphId), Option<Node>>,
  #[cfg(feature = "text")]
  cache_raster: HashMap<(ID, GlyphId), Option<BitmapImage>>,
  #[cfg(feature = "text")]
  cache_optical_size_axis: HashMap<ID, crate::Presence>,

  pub clip_paths: HashMap<String, Arc<ClipPath>>,
  pub masks: HashMap<String, Arc<Mask>>,
  pub filters: HashMap<String, Arc<filter::Filter>>,
  pub paint: HashMap<String, Paint>,

  all_ids: HashSet<&'a str>,
  depth_limit_reached: bool,
  linear_gradient_index: u64,
  radial_gradient_index: u64,
  pattern_index: u64,
  clip_path_index: u64,
  mask_index: u64,
  filter_index: u64,
  image_index: u64,
}

impl Cache<'_> {
  #[cfg_attr(
    all(feature = "text", dylint_lib = "explicit081_no_shared_ownership"),
    expect(
      explicit081_no_shared_ownership,
      reason = "The parser initially borrows ownership of the caller's immutable font database snapshot"
    )
  )]
  pub(crate) fn new(
    #[cfg(feature = "text")] console_core_font_database: Arc<Database>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      #[cfg(feature = "text")]
      console_core_font_database,

      #[cfg(feature = "text")]
      cache_outline: HashMap::new(),
      #[cfg(feature = "text")]
      cache_colr: HashMap::new(),
      #[cfg(feature = "text")]
      cache_svg: HashMap::new(),
      #[cfg(feature = "text")]
      cache_raster: HashMap::new(),
      #[cfg(feature = "text")]
      cache_optical_size_axis: HashMap::new(),

      clip_paths: HashMap::new(),
      masks: HashMap::new(),
      filters: HashMap::new(),
      paint: HashMap::new(),

      all_ids: HashSet::new(),
      depth_limit_reached: false,
      linear_gradient_index: 0,
      radial_gradient_index: 0,
      pattern_index: 0,
      clip_path_index: 0,
      mask_index: 0,
      filter_index: 0,
      image_index: 0,
    })
  }

  pub(crate) fn descend(&mut self) -> Result<ConversionDepth, ConversionLimit> {
    match ConversionDepth::enter() {
      Ok(depth) => Ok(depth),
      Err(problem) => {
        self.depth_limit_reached = true;

        Err(problem)
      }
    }
  }

  pub(crate) fn gen_linear_gradient_id(
    &mut self,
  ) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id(
      "linearGradient",
      &mut self.linear_gradient_index,
      &self.all_ids,
    )
  }

  pub(crate) fn gen_radial_gradient_id(
    &mut self,
  ) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id(
      "radialGradient",
      &mut self.radial_gradient_index,
      &self.all_ids,
    )
  }

  pub(crate) fn gen_pattern_id(&mut self) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id("pattern", &mut self.pattern_index, &self.all_ids)
  }

  pub(crate) fn gen_clip_path_id(&mut self) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id("clipPath", &mut self.clip_path_index, &self.all_ids)
  }

  pub(crate) fn gen_mask_id(&mut self) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id("mask", &mut self.mask_index, &self.all_ids)
  }

  pub(crate) fn gen_filter_id(&mut self) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id("filter", &mut self.filter_index, &self.all_ids)
  }

  pub(crate) fn gen_image_id(&mut self) -> Result<NonEmptyString, console_core_never::Never> {
    generate_id("image", &mut self.image_index, &self.all_ids)
  }

  #[cfg(feature = "text")]
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "SVG glyphs are parsed under the shared nested document depth limit"
    )
  )]
  pub(crate) fn fontdb_svg(
    &mut self,
    font: ID,
    glyph: GlyphId,
  ) -> Result<Option<Node>, console_core_never::Never> {
    Ok(
      self
        .cache_svg
        .entry((font, glyph))
        .or_insert_with(|| self.console_core_font_database.svg(font, glyph))
        .clone(),
    )
  }

  #[cfg(feature = "text")]
  pub(crate) fn fontdb_raster(
    &mut self,
    font: ID,
    glyph: GlyphId,
  ) -> Result<Option<BitmapImage>, console_core_never::Never> {
    Ok(
      self
        .cache_raster
        .entry((font, glyph))
        .or_insert_with(|| self.console_core_font_database.raster(font, glyph))
        .clone(),
    )
  }

  #[cfg(feature = "text")]
  pub(crate) fn fontdb_outline(
    &mut self,
    font: ID,
    glyph: GlyphId,
    variations: &[FontVariation],
  ) -> Result<Option<console_core_paths::Path>, console_core_never::Never> {
    let key = (font, glyph, variations.to_vec());

    Ok(
      self
        .cache_outline
        .entry(key)
        .or_insert_with(|| {
          self
            .console_core_font_database
            .outline(font, glyph, variations)
        })
        .clone(),
    )
  }

  #[cfg(feature = "text")]
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Color glyph documents enter the same document depth guard when a generated SVG is parsed"
    )
  )]
  pub(crate) fn fontdb_colr(
    &mut self,
    font: ID,
    glyph: GlyphId,
    variations: &[FontVariation],
  ) -> Result<Option<Tree>, console_core_never::Never> {
    let key = (font, glyph, variations.to_vec());

    Ok(
      self
        .cache_colr
        .entry(key)
        .or_insert_with(|| {
          self
            .console_core_font_database
            .colr(font, glyph, variations)
        })
        .clone(),
    )
  }

  #[cfg(feature = "text")]
  pub(crate) fn optical_size_axis(
    &mut self,
    font: ID,
  ) -> Result<crate::Presence, console_core_never::Never> {
    Ok(
      *self
        .cache_optical_size_axis
        .entry(font)
        .or_insert_with(|| self.console_core_font_database.optical_size_axis(font)),
    )
  }
}

fn generate_id(
  prefix: &str,
  sequence: &mut u64,
  reserved_ids: &HashSet<&str>,
) -> Result<NonEmptyString, console_core_never::Never> {
  let Ok(reserved_count) = console_core_number_conversion::fixed_index(reserved_ids.len());

  for _ in 0..reserved_count {
    *sequence = sequence.wrapping_add(1);
    let Ok(candidate) = NonEmptyString::with_numeric_suffix(prefix, *sequence);
    let Ok(id) = candidate.get();

    match crate::Presence::from(reserved_ids.contains(id)) {
      crate::Presence::Present => {}
      crate::Presence::Absent => return Ok(candidate),
    }
  }

  *sequence = sequence.wrapping_add(1);
  NonEmptyString::with_numeric_suffix(prefix, *sequence)
}

impl<'a, 'input: 'a> SvgNode<'a, 'input> {
  pub(crate) fn convert_length(
    &self,
    aid: AId,
    object_units: Units,
    state: &State,
    def: Length,
  ) -> core::result::Result<f32, console_core_never::Never> {
    Ok({
      let Ok(explicit_value) = units::convert_length(
        {
          let Ok(explicit_value) = self.attribute(aid);

          match explicit_value {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => def,
          }
        },
        *self,
        aid,
        object_units,
        state,
      );
      explicit_value
    })
  }

  pub fn convert_user_length(
    &self,
    aid: AId,
    state: &State,
    def: Length,
  ) -> core::result::Result<f32, console_core_never::Never> {
    Ok({
      let Ok(explicit_value) = self.convert_length(aid, Units::UserSpaceOnUse, state, def);
      explicit_value
    })
  }

  pub fn parse_viewbox(
    &self,
  ) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
    let vb: console_core_scalable_vector_graphics_values::ViewBox = {
      let Ok(explicit_value) = self.attribute(AId::ViewBox);

      match explicit_value {
        Some(value) => value,
        None => return Ok(None),
      }
    };

    viewbox_rect(vb)
  }

  pub(crate) fn resolve_length(
    &self,
    aid: AId,
    state: &State,
    fallback: UserLength,
  ) -> Result<f32, console_core_never::Never> {
    let Ok(mut ancestors) = self.ancestors();
    let source =
      ancestors.find(|node| matches!(node.has_attribute(aid), Ok(crate::Presence::Present)));
    let node = match source {
      Some(node) => node,
      None => return Ok(fallback.0),
    };
    let Ok(authored) = node.attribute(aid);

    match authored {
      Some(length) => units::convert_user_length(length, node, aid, state),
      None => Ok(fallback.0),
    }
  }

  pub(crate) fn resolve_valid_length(
    &self,
    aid: AId,
    state: &State,
    fallback: UserLength,
  ) -> Result<Option<NonZeroPositiveF32>, console_core_never::Never> {
    let Ok(length) = self.resolve_length(aid, state, fallback);

    Ok(NonZeroPositiveF32::new(length))
  }

  pub(crate) fn try_convert_length(
    &self,
    aid: AId,
    object_units: Units,
    state: &State,
  ) -> core::result::Result<Option<f32>, console_core_never::Never> {
    Ok(Some({
      let Ok(explicit_value) = units::convert_length(
        {
          let Ok(explicit_value) = self.attribute(aid);

          match explicit_value {
            Some(value) => value,
            None => return Ok(None),
          }
        },
        *self,
        aid,
        object_units,
        state,
      );
      explicit_value
    }))
  }

  pub fn has_valid_transform(
    &self,
    aid: AId,
  ) -> core::result::Result<crate::HasValidTransformAnswer, console_core_never::Never> {
    let Ok(attribute) = self.attribute(aid);

    match attribute {
      Some(authored) => valid_authored_transform(authored),
      None => Ok(crate::HasValidTransformAnswer::Yes),
    }
  }

  pub fn is_visible_element(
    &self,
    opt: &crate::Options,
  ) -> core::result::Result<crate::IsVisibleElementAnswer, console_core_never::Never> {
    Ok(
      match crate::IsVisibleElementAnswer::from(
        ({
          let Ok(explicit_value) = self.attribute(AId::Display);
          explicit_value
        }) != Some("none"),
      ) {
        crate::IsVisibleElementAnswer::Yes => match crate::IsVisibleElementAnswer::from(matches!(
          {
            let Ok(explicit_value) = self.has_valid_transform(AId::Transform);
            explicit_value
          },
          crate::HasValidTransformAnswer::Yes
        )) {
          crate::IsVisibleElementAnswer::Yes => crate::IsVisibleElementAnswer::from(matches!(
            {
              let Ok(explicit_value) = super::switch::is_condition_passed(*self, opt);
              explicit_value
            },
            crate::IsConditionPassedAnswer::Yes
          )),
          crate::IsVisibleElementAnswer::No => crate::IsVisibleElementAnswer::No,
        },
        crate::IsVisibleElementAnswer::No => crate::IsVisibleElementAnswer::No,
      },
    )
  }
}

fn viewbox_rect(
  vb: console_core_scalable_vector_graphics_values::ViewBox,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  let Ok(x) = ::console_core_number_conversion::nearest_f32_from_f64(vb.x);
  let Ok(y) = ::console_core_number_conversion::nearest_f32_from_f64(vb.y);
  let Ok(width) = ::console_core_number_conversion::nearest_f32_from_f64(vb.w);
  let Ok(height) = ::console_core_number_conversion::nearest_f32_from_f64(vb.h);

  NonZeroRect::from_xywh(x, y, width, height)
}

fn valid_authored_transform(
  authored: &str,
) -> core::result::Result<crate::HasValidTransformAnswer, console_core_never::Never> {
  match console_core_scalable_vector_graphics_values::Transform::from_str(authored) {
    Ok(transform) => valid_transform_row(transform),
    Err(problem) => {
      console_core_logging::debug!("Invalid authored SVG transform: {problem}");

      Ok(crate::HasValidTransformAnswer::Yes)
    }
  }
}

fn valid_transform_row(
  ts: console_core_scalable_vector_graphics_values::Transform,
) -> core::result::Result<crate::HasValidTransformAnswer, console_core_never::Never> {
  let Ok(ts_2) = transform_row(ts);
  let Ok(valid) = ts_2.is_valid();

  Ok(match valid {
    console_core_paths::IsValidAnswer::Yes => crate::HasValidTransformAnswer::Yes,
    console_core_paths::IsValidAnswer::No => crate::HasValidTransformAnswer::No,
  })
}

fn transform_row(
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

pub trait SvgColorExt {
  fn split_alpha(self) -> (Color, Opacity);
}

impl SvgColorExt for console_core_scalable_vector_graphics_values::Color {
  fn split_alpha(self) -> (Color, Opacity) {
    (
      ({
        let Ok(explicit_value) = Color::new_rgb(self.red, self.green, self.blue);
        explicit_value
      }),
      Opacity::new_u8(self.alpha),
    )
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Recursive element conversion enters the shared conversion depth limit before resolving shapes and resources"
  )
)]
pub(crate) fn convert_doc(svg_doc: &svgtree::Document, opt: &Options) -> Result<Tree, Error> {
  let svg = svg_doc.root_element()?;
  let prepared = prepare_document(svg, opt)?;
  let PreparedDocument {
    mut tree,
    view_box,
    size,
    restore,
  } = prepared;

  match svg.is_visible_element(opt) {
    Ok(crate::IsVisibleElementAnswer::No) => return Ok(tree),
    Ok(crate::IsVisibleElementAnswer::Yes) => {}
  }

  fill_visible_document(
    &mut tree,
    svg_doc,
    svg,
    DocumentFill { view_box, size },
    opt,
  )?;
  let Ok(()) = restore_document_size(&mut tree, restore);

  Ok(tree)
}

struct PreparedDocument {
  tree: Tree,
  view_box: ViewBox,
  size: Size,
  restore: ViewportSizing,
}

fn prepare_document(svg: SvgNode, opt: &Options) -> Result<PreparedDocument, Error> {
  let (size, restore) = resolve_svg_size(svg, opt)?;
  let view_box = document_view_box(svg, size)?;
  let Ok(tree) = empty_document_tree(size, opt);

  Ok(PreparedDocument {
    tree,
    view_box,
    size,
    restore,
  })
}

fn document_view_box(svg: SvgNode, size: Size) -> Result<ViewBox, Error> {
  let Ok(parsed_viewbox) = svg.parse_viewbox();
  let bounds = match parsed_viewbox {
    Some(bounds) => bounds,
    None => {
      let Ok(fallback) = size.to_non_zero_rect(0.0, 0.0);
      fallback.ok_or(Error::InvalidSize)?
    }
  };
  let Ok(aspect) = svg.attribute(AId::PreserveAspectRatio);

  Ok(ViewBox {
    rect: bounds,
    aspect: match aspect {
      Some(authored) => authored,
      None => console_core_scalable_vector_graphics_values::AspectRatio::default(),
    },
  })
}

#[cfg_attr(
  all(feature = "text", dylint_lib = "explicit081_no_shared_ownership"),
  expect(
    explicit081_no_shared_ownership,
    reason = "The parser cache and returned tree use the same immutable font catalogue as the options until a font resolver extends its local catalogue"
  )
)]
fn empty_document_tree(size: Size, opt: &Options) -> Result<Tree, console_core_never::Never> {
  let Ok(root) = Group::empty();
  let _ = opt;

  Ok(Tree {
    size,
    root,
    linear_gradients: Vec::new(),
    radial_gradients: Vec::new(),
    patterns: Vec::new(),
    clip_paths: Vec::new(),
    masks: Vec::new(),
    filters: Vec::new(),
    #[cfg(feature = "text")]
    console_core_font_database: Arc::clone(&opt.console_core_font_database),
  })
}

struct DocumentFill {
  view_box: ViewBox,
  size: Size,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The cache retains the immutable options catalogue until a resolver extends its own copy"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Nested documents enter DocumentDepth and each root child enters the conversion guard in convert_element"
  )
)]
fn fill_visible_document(
  tree: &mut Tree,
  svg_doc: &svgtree::Document,
  svg: SvgNode,
  fill: DocumentFill,
  opt: &Options,
) -> Result<(), Error> {
  let state = State {
    paint_scope: PaintScope::Normal,
    context_paint: ContextPaint::default(),
    parent_markers: Vec::new(),
    view_box: fill.view_box.rect,
    use_size: (None, None),
    opt,
  };
  let Ok(mut cache) = Cache::new(
    #[cfg(feature = "text")]
    Arc::clone(&opt.console_core_font_database),
  );
  let Ok(()) = reserve_document_ids(svg_doc, &mut cache);
  let Ok(document_root) = svg_doc.root();
  let Ok(background) = document_background(svg);
  let Ok(transform) = fill.view_box.to_transform(fill.size);
  let Ok(()) = convert_document_root(
    DocumentRoot {
      document_root,
      transform,
      background,
    },
    &state,
    &mut cache,
    &mut tree.root,
  );

  (!(cache.depth_limit_reached))
    .then_some(())
    .ok_or_else(|| Error::ElementsLimitReached)?;

  finish_document(tree, cache)
}

fn restore_document_size(
  tree: &mut Tree,
  restore: ViewportSizing,
) -> Result<(), console_core_never::Never> {
  match restore {
    ViewportSizing::FromContentBounds => calculate_svg_bbox(tree),
    ViewportSizing::Explicit => Ok(()),
  }
}

fn reserve_document_ids<'a>(
  svg_doc: &'a svgtree::Document,
  cache: &mut Cache<'a>,
) -> Result<(), console_core_never::Never> {
  let Ok(descendants) = svg_doc.descendants();

  for node in descendants {
    let Ok(tag) = node.tag_name();

    match tag {
      Some(
        EId::ClipPath
        | EId::Filter
        | EId::LinearGradient
        | EId::Mask
        | EId::Pattern
        | EId::RadialGradient
        | EId::Image,
      ) => {
        let Ok(id) = node.element_id();

        match id {
          "" => {}
          reserved => {
            cache.all_ids.insert(reserved);
          }
        }
      }
      Some(_) | None => {}
    }
  }

  Ok(())
}

fn document_background(
  svg: SvgNode,
) -> Result<Option<console_core_scalable_vector_graphics_values::Color>, console_core_never::Never>
{
  let Ok(attribute) = svg.attribute::<&str>(AId::BackgroundColor);
  let source = match attribute {
    Some(source) => source,
    None => return Ok(None),
  };

  match console_core_scalable_vector_graphics_values::Paint::from_str(source) {
    Ok(console_core_scalable_vector_graphics_values::Paint::Color(color)) => Ok(Some(color)),
    Ok(
      console_core_scalable_vector_graphics_values::Paint::None
      | console_core_scalable_vector_graphics_values::Paint::Inherit
      | console_core_scalable_vector_graphics_values::Paint::CurrentColor
      | console_core_scalable_vector_graphics_values::Paint::FuncIRI(..)
      | console_core_scalable_vector_graphics_values::Paint::ContextFill
      | console_core_scalable_vector_graphics_values::Paint::ContextStroke,
    ) => Ok(None),
    Err(problem) => {
      console_core_logging::debug!("Ignoring SVG background color {source:?}: {problem}");
      Ok(None)
    }
  }
}

struct DocumentRoot<'a, 'input> {
  document_root: SvgNode<'a, 'input>,
  transform: Transform,
  background: Option<console_core_scalable_vector_graphics_values::Color>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Nested documents enter DocumentDepth and each root child enters the conversion guard in convert_element"
  )
)]
fn convert_document_root(
  root_draw: DocumentRoot<'_, '_>,
  state: &State,
  cache: &mut Cache,
  root: &mut Group,
) -> Result<(), console_core_never::Never> {
  let Ok(identity) = root_draw.transform.is_identity();

  match (identity, root_draw.background) {
    (console_core_paths::IsIdentityAnswer::Yes, None) => {
      convert_children(root_draw.document_root, state, cache, root)
    }
    (console_core_paths::IsIdentityAnswer::Yes | console_core_paths::IsIdentityAnswer::No, _) => {
      wrapped_document_root(root_draw, state, cache, root)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Nested documents enter DocumentDepth and each root child enters the conversion guard in convert_element"
  )
)]
fn wrapped_document_root(
  root_draw: DocumentRoot<'_, '_>,
  state: &State,
  cache: &mut Cache,
  root: &mut Group,
) -> Result<(), console_core_never::Never> {
  let Ok(mut group) = Group::empty();
  let Ok(()) = push_document_background(&mut group, root_draw.background, state);
  group.transform = root_draw.transform;
  group.abs_transform = root_draw.transform;
  let Ok(()) = convert_children(root_draw.document_root, state, cache, &mut group);
  let Ok(_geometry_bounds) = group.calculate_bounding_boxes();
  root.children.push(Node::Group(Box::new(group)));

  Ok(())
}

fn push_document_background(
  group: &mut Group,
  background: Option<console_core_scalable_vector_graphics_values::Color>,
  state: &State,
) -> Result<(), console_core_never::Never> {
  match background {
    Some(color) => {
      let Ok(area) = state.view_box.to_rect();
      let Ok(path) = background_path(color, area);

      match path {
        Some(path_2) => {
          group.children.push(Node::Path(Box::new(path_2)));

          Ok(())
        }
        None => Ok(()),
      }
    }
    None => Ok(()),
  }
}

fn finish_document(tree: &mut Tree, mut cache: Cache) -> Result<(), Error> {
  cache.clip_paths.clear();
  cache.masks.clear();
  cache.filters.clear();
  cache.paint.clear();

  let Ok(()) = super::paint_server::update_paint_servers(
    &mut tree.root,
    Transform::default(),
    None,
    None,
    &mut cache,
  );

  (!(cache.depth_limit_reached))
    .then_some(())
    .ok_or_else(|| Error::ElementsLimitReached)?;

  let Ok(()) = tree.collect_definitions();
  let Ok(_geometry_bounds) = tree.root.calculate_bounding_boxes();

  #[cfg(feature = "text")]
  {
    tree.console_core_font_database = cache.console_core_font_database;
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The published path can share its immutable outline with clones of the parsed tree"
  )
)]
fn background_path(
  background_color: console_core_scalable_vector_graphics_values::Color,
  area: FloatRectangle,
) -> core::result::Result<Option<Path>, console_core_never::Never> {
  let path = {
    let Ok(explicit_value) = PathBuilder::from_rect(area);
    explicit_value
  };

  let fill = Fill {
    paint: Paint::Color({
      let Ok(explicit_value) = Color::new_rgb(
        background_color.red,
        background_color.green,
        background_color.blue,
      );
      explicit_value
    }),
    opacity: match NormalizedF32::new(
      <f32 as ::core::convert::From<::core::primitive::u8>>::from(background_color.alpha) / 255.0,
    ) {
      Some(value) => value,
      None => return Ok(None),
    },
    ..Default::default()
  };

  let mut path_2 = {
    let Ok(explicit_value) = Path::new_simple(Arc::new(path));

    match explicit_value {
      Some(value) => value,
      None => return Ok(None),
    }
  };
  path_2.fill = Some(fill);

  Ok(Some(path_2))
}

enum ViewportSizing {
  Explicit,
  FromContentBounds,
}

enum ViewBoxSource {
  Authored,
  Default,
}

fn resolve_svg_size(svg: SvgNode, opt: &Options) -> Result<(Size, ViewportSizing), Error> {
  let Ok(author_viewbox) = svg.parse_viewbox();
  let (view_box, source) = svg_view_box(author_viewbox)?;
  let Ok(authored) = authored_viewport(svg);
  let state = State {
    paint_scope: PaintScope::Normal,
    context_paint: ContextPaint::default(),
    parent_markers: Vec::new(),
    view_box,
    use_size: (None, None),
    opt,
  };
  let Ok((width, height, sizing)) = match source {
    ViewBoxSource::Authored => authored_svg_size(svg, authored, view_box, &state),
    ViewBoxSource::Default => default_svg_size(svg, authored, &state),
  };
  let Ok(resolved) = Size::from_wh(width, height);
  let size = resolved.ok_or(Error::InvalidSize)?;

  Ok((size, sizing))
}

fn svg_view_box(
  author_viewbox: Option<NonZeroRect>,
) -> Result<(NonZeroRect, ViewBoxSource), Error> {
  match author_viewbox {
    Some(bounds) => Ok((bounds, ViewBoxSource::Authored)),
    None => {
      let Ok(default) = NonZeroRect::from_xywh(0.0, 0.0, 100.0, 100.0);
      let bounds = default.ok_or(Error::InvalidSize)?;

      Ok((bounds, ViewBoxSource::Default))
    }
  }
}

struct AuthoredViewport {
  width: Option<Length>,
  height: Option<Length>,
  resolved_width: Length,
  resolved_height: Length,
}

fn authored_viewport(svg: SvgNode) -> Result<AuthoredViewport, console_core_never::Never> {
  let Ok(width) = svg.attribute(AId::Width);
  let Ok(height) = svg.attribute(AId::Height);
  let Ok(default_dimension) = Length::new(100.0, LengthUnit::Percent);

  Ok(AuthoredViewport {
    width,
    height,
    resolved_width: match width {
      Some(length) => length,
      None => default_dimension,
    },
    resolved_height: match height {
      Some(length) => length,
      None => default_dimension,
    },
  })
}

fn authored_svg_size(
  svg: SvgNode,
  authored: AuthoredViewport,
  view_box: NonZeroRect,
  state: &State,
) -> Result<(f32, f32, ViewportSizing), console_core_never::Never> {
  let Ok(reference_width) = view_box.width();
  let Ok(reference_height) = view_box.height();
  let Ok(width) = viewport_dimension(
    svg,
    AId::Width,
    authored.resolved_width,
    UserLength(reference_width),
    state,
  );
  let Ok(height) = viewport_dimension(
    svg,
    AId::Height,
    authored.resolved_height,
    UserLength(reference_height),
    state,
  );

  Ok(match (authored.width, authored.height) {
    (Some(_), None) => (
      width,
      reference_height * width / reference_width,
      ViewportSizing::Explicit,
    ),
    (None, Some(_)) => (
      reference_width * height / reference_height,
      height,
      ViewportSizing::Explicit,
    ),
    (_, _) => (width, height, ViewportSizing::Explicit),
  })
}

fn default_svg_size(
  svg: SvgNode,
  authored: AuthoredViewport,
  state: &State,
) -> Result<(f32, f32, ViewportSizing), console_core_never::Never> {
  let Ok(width) = units::convert_user_length(authored.resolved_width, svg, AId::Width, state);
  let Ok(height) = units::convert_user_length(authored.resolved_height, svg, AId::Height, state);
  let sizing = match (authored.resolved_width.unit, authored.resolved_height.unit) {
    (LengthUnit::Percent, _) | (_, LengthUnit::Percent) => ViewportSizing::FromContentBounds,
    (_, _) => ViewportSizing::Explicit,
  };

  Ok((width, height, sizing))
}

fn viewport_dimension(
  node: SvgNode,
  attribute: AId,
  length: Length,
  reference: UserLength,
  state: &State,
) -> Result<f32, console_core_never::Never> {
  match length.unit {
    LengthUnit::Percent => {
      let Ok(percentage) = console_core_number_conversion::nearest_f32_from_f64(length.number);

      Ok(reference.0 * (percentage / 100.0))
    }
    LengthUnit::None
    | LengthUnit::Em
    | LengthUnit::Ex
    | LengthUnit::Px
    | LengthUnit::Inches
    | LengthUnit::Cm
    | LengthUnit::Mm
    | LengthUnit::Pt
    | LengthUnit::Pc => units::convert_user_length(length, node, attribute, state),
  }
}

fn calculate_svg_bbox(tree: &mut Tree) -> core::result::Result<(), console_core_never::Never> {
  let bbox = {
    let Ok(explicit_value) = tree.root.abs_bounding_box();
    explicit_value
  };

  {
    let Ok(explicit_value) = Size::from_wh(
      {
        let Ok(explicit_value) = bbox.right();
        explicit_value
      },
      {
        let Ok(explicit_value) = bbox.bottom();
        explicit_value
      },
    );

    match explicit_value {
      Some(size) => {
        tree.size = size;
      }
      None => {}
    }
  }

  Ok(())
}

#[inline(never)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each recursive child enters the tree depth guard in convert_element"
  )
)]
pub(crate) fn convert_children(
  parent_node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  for node in {
    let Ok(explicit_value) = parent_node.children();
    explicit_value
  } {
    ({
      let Ok(explicit_value) = convert_element(node, state, cache, parent);
      explicit_value
    });
  }

  Ok(())
}

#[inline(never)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Cache::descend caps this walk before dispatching any nested shapes or resources"
  )
)]
pub(crate) fn convert_element(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let _depth = match cache.descend() {
    Ok(depth) => depth,
    Err(super::ConversionLimit) => return Ok(()),
  };

  convert_descended_element(node, state, cache, parent)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch holds the ConversionDepth guard from convert_element and each descendant must acquire its own"
  )
)]
fn convert_descended_element(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(tag) = node.tag_name();

  match tag {
    Some(tag_name) => convert_tagged_element(tag_name, node, state, cache, parent),
    None => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch holds the ConversionDepth guard from convert_element and each descendant must acquire its own"
  )
)]
fn convert_tagged_element(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(graphic) = tag_name.is_graphic();

  match (graphic, tag_name) {
    (crate::IsGraphicAnswer::Yes, _)
    | (crate::IsGraphicAnswer::No, EId::G | EId::Switch | EId::Svg) => {
      convert_visible_element(tag_name, node, state, cache, parent)
    }
    (crate::IsGraphicAnswer::No, _) => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch holds the ConversionDepth guard from convert_element and each descendant must acquire its own"
  )
)]
fn convert_visible_element(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(visible) = node.is_visible_element(state.opt);

  match visible {
    crate::IsVisibleElementAnswer::No => Ok(()),
    crate::IsVisibleElementAnswer::Yes => {
      convert_use_or_switch(tag_name, node, state, cache, parent)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Cache::descend caps this walk before dispatching any nested shapes or resources"
  )
)]
fn convert_use_or_switch(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match Equality::from(tag_name == EId::Use) {
    Equality::Equal => super::use_node::convert(node, state, cache, parent),
    Equality::Unequal => convert_switch_or_svg(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Cache::descend caps this walk before dispatching any nested shapes or resources"
  )
)]
fn convert_switch_or_svg(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match Equality::from(tag_name == EId::Switch) {
    Equality::Equal => {
      let Ok(_) = super::switch::convert(node, state, cache, parent);

      Ok(())
    }
    Equality::Unequal => convert_nested_svg(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Cache::descend caps this walk before dispatching any nested shapes or resources"
  )
)]
fn convert_nested_svg(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(ancestor) = node.parent_element();

  match (tag_name, ancestor) {
    (EId::Svg, Some(_)) => super::use_node::convert_svg(node, state, cache, parent),
    (_, _) => convert_grouped_element(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Cache::descend caps this walk before dispatching any nested shapes or resources"
  )
)]
fn convert_grouped_element(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(explicit_value) = convert_group(
    GroupCall {
      node,
      requirement: GroupRequirement::AsNeeded,
      collect_children: &|cache_2, g| {
        let Ok(explicit_value) = convert_element_impl(tag_name, node, state, cache_2, g);
        explicit_value
      },
    },
    state,
    cache,
    parent,
  );

  match explicit_value {
    Some(g) => {
      parent.children.push(Node::Group(Box::new(g)));

      Ok(())
    }
    None => Ok(()),
  }
}

#[inline(never)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The element dispatcher holds the conversion guard while resolving child nodes and resources"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "The drawing dispatch deliberately skips every tag outside the rendered element subset"
  )
)]
fn convert_element_impl(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match tag_name {
    EId::Rectangle
    | EId::Circle
    | EId::Ellipse
    | EId::Line
    | EId::Polyline
    | EId::Polygon
    | EId::Path => convert_shape_element(node, state, cache, parent),
    EId::Image | EId::Text | EId::Svg | EId::G => {
      convert_container_element(tag_name, node, state, cache, parent)
    }
    _ => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch holds the ConversionDepth guard from convert_element and each descendant must acquire its own"
  )
)]
fn convert_shape_element(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(explicit_value) = super::shapes::convert(node, state);

  match explicit_value {
    Some(path) => convert_path(node, path, state, cache, parent),
    None => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "The drawing dispatch deliberately skips every tag outside the rendered element subset"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch holds the ConversionDepth guard from convert_element and each descendant must acquire its own"
  )
)]
fn convert_container_element(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match tag_name {
    EId::Image => {
      let Ok(_) = super::image::convert(node, state, cache, parent);

      Ok(())
    }
    EId::Text => convert_text_element(node, state, cache, parent),
    EId::Svg | EId::G => convert_children(node, state, cache, parent),
    _ => Ok(()),
  }
}

#[cfg_attr(
  all(feature = "text", dylint_lib = "explicit049_no_recursion"),
  expect(
    explicit049_no_recursion,
    reason = "Embedded glyph documents enter DocumentDepth before their text is converted"
  )
)]
fn convert_text_element(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  #[cfg(feature = "text")]
  {
    let Ok(()) = super::text::convert(node, state, cache, parent);
  }

  let _ = (node, state, cache, parent);

  Ok(())
}

#[inline(never)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each clip subtree consumes the shared conversion depth on entry"
  )
)]
pub(crate) fn convert_clip_path_elements(
  clip_node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let _depth = match cache.descend() {
    Ok(depth) => depth,
    Err(super::ConversionLimit) => return Ok(()),
  };

  for node in {
    let Ok(explicit_value) = clip_node.children();
    explicit_value
  } {
    let Ok(()) = convert_clip_child(node, state, cache, parent);
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each clip subtree consumes the shared conversion depth on entry"
  )
)]
fn convert_clip_child(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(tag) = node.tag_name();
  let tag_name = match tag {
    Some(v) => v,
    None => return Ok(()),
  };
  let Ok(graphic) = tag_name.is_graphic();

  match graphic {
    crate::IsGraphicAnswer::No => Ok(()),
    crate::IsGraphicAnswer::Yes => visible_clip_child(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every nested clip subtree enters Cache::descend in convert_clip_path_elements"
  )
)]
fn visible_clip_child(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(visible) = node.is_visible_element(state.opt);

  match visible {
    crate::IsVisibleElementAnswer::No => Ok(()),
    crate::IsVisibleElementAnswer::Yes => clip_use_or_group(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each clip subtree consumes the shared conversion depth on entry"
  )
)]
fn clip_use_or_group(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match Equality::from(tag_name == EId::Use) {
    Equality::Equal => super::use_node::convert(node, state, cache, parent),
    Equality::Unequal => clip_group(tag_name, node, state, cache, parent),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each clip subtree consumes the shared conversion depth on entry"
  )
)]
fn clip_group(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(explicit_value) = convert_group(
    GroupCall {
      node,
      requirement: GroupRequirement::AsNeeded,
      collect_children: &|cache_2, g| {
        let Ok(explicit_value) =
          convert_clip_path_elements_impl(tag_name, node, state, cache_2, g);
        explicit_value
      },
    },
    state,
    cache,
    parent,
  );

  match explicit_value {
    Some(g) => {
      parent.children.push(Node::Group(Box::new(g)));

      Ok(())
    }
    None => Ok(()),
  }
}

#[inline(never)]
#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "This dispatch runs under the clip depth guard, and conversion of a new resource consumes another level"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "Every element outside the SVG clip content subset follows the same diagnostic path"
  )
)]
fn convert_clip_path_elements_impl(
  tag_name: EId,
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match tag_name {
    EId::Rectangle | EId::Circle | EId::Ellipse | EId::Polyline | EId::Polygon | EId::Path => {
      let Ok(explicit_value) = super::shapes::convert(node, state);

      match explicit_value {
        Some(path) => {
          let Ok(()) = convert_path(node, path, state, cache, parent);
        }
        None => {}
      }
    }
    EId::Text => {
      #[cfg(feature = "text")]
      {
        let Ok(()) = super::text::convert(node, state, cache, parent);
      }
    }
    _ => {
      console_core_logging::warn!("'{}' is no a valid 'clip-path' child.", tag_name);
    }
  }

  Ok(())
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Isolation {
  #[default]
  Auto,
  Isolate,
}

impl<'a, 'input: 'a> FromValue<'a, 'input> for Isolation {
  fn parse(_: SvgNode, _: AId, value: &str) -> Option<Self> {
    match value {
      "auto" => Some(Isolation::Auto),
      "isolate" => Some(Isolation::Isolate),
      _ => None,
    }
  }
}

#[derive(Clone, Copy)]
pub(crate) enum GroupRequirement {
  Required,
  AsNeeded,
}

impl From<bool> for GroupRequirement {
  fn from(required: bool) -> Self {
    match required {
      true => Self::Required,
      false => Self::AsNeeded,
    }
  }
}

pub(crate) struct GroupCall<'a, 'input> {
  pub(crate) node: SvgNode<'a, 'input>,
  pub(crate) requirement: GroupRequirement,
  pub(crate) collect_children: &'a dyn Fn(&mut Cache<'_>, &mut Group),
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Mask and clip references enter Cache::descend and filter image targets reenter through guarded element conversion"
  )
)]
pub(crate) fn convert_group(
  call: GroupCall<'_, '_>,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<Option<Group>, console_core_never::Never> {
  let Ok(group_settings) = authored_group(call.node, state, parent.abs_transform);
  let (mut group, named) = group_settings;
  (call.collect_children)(cache, &mut group);

  match group_resources(call.node, state, cache, &mut group) {
    Ok(GroupResources::Available) => {}
    Ok(GroupResources::InvalidReference) => return Ok(None),
  }

  let Ok(requirement) = group_requirement(&group, named, call.requirement);

  match requirement {
    GroupRequirement::Required => {
      let Ok(_) = group.calculate_bounding_boxes();

      Ok(Some(group))
    }
    GroupRequirement::AsNeeded => {
      parent.children.append(&mut group.children);

      Ok(None)
    }
  }
}

fn group_requirement(
  group: &Group,
  named: GroupElement,
  requirement: GroupRequirement,
) -> Result<GroupRequirement, console_core_never::Never> {
  match (
    group.opacity.get().approx_ne_ulps(&1.0, 4),
    &group.clip_path,
    &group.mask,
    group.filters.as_slice(),
  ) {
    (false, None, None, []) => identity_requirement(group, named, requirement),
    _ => Ok(GroupRequirement::Required),
  }
}

fn identity_requirement(
  group: &Group,
  named: GroupElement,
  requirement: GroupRequirement,
) -> Result<GroupRequirement, console_core_never::Never> {
  let Ok(identity) = group.transform.is_identity();

  match identity {
    console_core_paths::IsIdentityAnswer::No => Ok(GroupRequirement::Required),
    console_core_paths::IsIdentityAnswer::Yes => blend_requirement(group, named, requirement),
  }
}

fn blend_requirement(
  group: &Group,
  named: GroupElement,
  requirement: GroupRequirement,
) -> Result<GroupRequirement, console_core_never::Never> {
  match Equality::from(group.blend_mode == BlendMode::Normal) {
    Equality::Unequal => Ok(GroupRequirement::Required),
    Equality::Equal => isolation_requirement(group, named, requirement),
  }
}

fn isolation_requirement(
  group: &Group,
  named: GroupElement,
  requirement: GroupRequirement,
) -> Result<GroupRequirement, console_core_never::Never> {
  match Equality::from(group.isolation == crate::IsolateAnswer::Yes) {
    Equality::Equal => Ok(GroupRequirement::Required),
    Equality::Unequal => named_requirement(named, requirement),
  }
}

fn named_requirement(
  named: GroupElement,
  requirement: GroupRequirement,
) -> Result<GroupRequirement, console_core_never::Never> {
  match named {
    GroupElement::GroupOrUse => Ok(GroupRequirement::Required),
    GroupElement::Other => Ok(requirement),
  }
}

enum GroupElement {
  GroupOrUse,
  Other,
}

fn authored_group(
  node: SvgNode,
  state: &State,
  parent_transform: Transform,
) -> Result<(Group, GroupElement), console_core_never::Never> {
  let Ok(opacity) = group_opacity(node, state);
  let Ok(transform) = node.resolve_transform(AId::Transform, state);
  let Ok(abs_transform) = parent_transform.pre_concat(transform);
  let Ok(kind) = group_kind(node);
  let Ok(id) = group_id(node, state, &kind);
  let Ok(blend_mode) = group_blend(node);
  let Ok(isolation) = group_isolation(node);
  let Ok(empty) = Group::empty();

  Ok((
    Group {
      id,
      transform,
      abs_transform,
      opacity,
      blend_mode,
      isolation,
      ..empty
    },
    kind,
  ))
}

fn group_opacity(node: SvgNode, state: &State) -> Result<Opacity, console_core_never::Never> {
  match state.paint_scope {
    PaintScope::ClipOutline => Ok(Opacity::ONE),
    PaintScope::Normal => authored_opacity(node),
  }
}

fn authored_opacity(node: SvgNode) -> Result<Opacity, console_core_never::Never> {
  let Ok(authored) = node.attribute(AId::Opacity);

  Ok(match authored {
    Some(value) => value,
    None => Opacity::ONE,
  })
}

fn group_kind(node: SvgNode) -> Result<GroupElement, console_core_never::Never> {
  let Ok(tag) = node.tag_name();

  Ok(match tag {
    Some(EId::G | EId::Use) => GroupElement::GroupOrUse,
    Some(_) | None => GroupElement::Other,
  })
}

fn group_id(
  node: SvgNode,
  state: &State,
  kind: &GroupElement,
) -> Result<String, console_core_never::Never> {
  match (kind, state.parent_markers.first()) {
    (GroupElement::GroupOrUse, None) => {
      let Ok(authored) = node.element_id();

      Ok(authored.to_owned())
    }
    (_, _) => Ok(String::new()),
  }
}

fn group_blend(node: SvgNode) -> Result<BlendMode, console_core_never::Never> {
  let Ok(authored_blend) = node.attribute(AId::MixBlendMode);

  Ok(match authored_blend {
    Some(mode) => mode,
    None => BlendMode::Normal,
  })
}

fn group_isolation(node: SvgNode) -> Result<crate::IsolateAnswer, console_core_never::Never> {
  let Ok(authored_isolation) = node.attribute(AId::Isolation);

  Ok(match authored_isolation {
    Some(Isolation::Isolate) => crate::IsolateAnswer::Yes,
    Some(Isolation::Auto) | None => crate::IsolateAnswer::No,
  })
}

enum GroupResources {
  Available,
  InvalidReference,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn group_resources(
  node: SvgNode,
  state: &State,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  let Ok(bounds) = group.calculate_object_bbox();
  let Ok(clip) = apply_group_clip(node, state, bounds, cache, group);

  match clip {
    GroupResources::Available => painted_group_resources(node, state, bounds, cache, group),
    GroupResources::InvalidReference => Ok(GroupResources::InvalidReference),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn apply_group_clip(
  node: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  let Ok(clip) = node.attribute::<SvgNode>(AId::ClipPath);

  match clip {
    Some(link) => store_group_clip(link, state, bounds, cache, group),
    None => Ok(GroupResources::Available),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn store_group_clip(
  link: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  match super::clippath::convert(link, state, bounds, cache) {
    Ok(Some(compiled)) => {
      group.clip_path = Some(compiled);

      Ok(GroupResources::Available)
    }
    Ok(None) => Ok(GroupResources::InvalidReference),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Mask and clip references enter Cache::descend and filter image targets reenter through guarded element conversion"
  )
)]
fn painted_group_resources(
  node: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  match state.paint_scope {
    PaintScope::ClipOutline => Ok(GroupResources::Available),
    PaintScope::Normal => masked_group_resources(node, state, bounds, cache, group),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn masked_group_resources(
  node: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  let Ok(mask) = node.attribute::<SvgNode>(AId::Mask);

  match mask {
    Some(link) => {
      let Ok(stored) = store_group_mask(link, state, bounds, cache, group);

      match stored {
        GroupResources::Available => filtered_group_resources(node, state, bounds, cache, group),
        GroupResources::InvalidReference => Ok(GroupResources::InvalidReference),
      }
    }
    None => filtered_group_resources(node, state, bounds, cache, group),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn store_group_mask(
  link: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  match super::mask::convert(link, state, bounds, cache) {
    Ok(Some(compiled)) => {
      group.mask = Some(compiled);

      Ok(GroupResources::Available)
    }
    Ok(None) => Ok(GroupResources::InvalidReference),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn filtered_group_resources(
  node: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  let Ok(filter) = node.attribute::<&str>(AId::Filter);

  match filter {
    Some(value) => named_group_filter(
      FilterApply {
        node,
        value,
        bounds,
      },
      state,
      cache,
      group,
    ),
    None => Ok(GroupResources::Available),
  }
}

struct FilterApply<'a, 'input> {
  node: SvgNode<'a, 'input>,
  value: &'a str,
  bounds: Option<NonZeroRect>,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "An feImage target must pass the conversion depth check in convert_element"
  )
)]
fn named_group_filter(
  apply: FilterApply<'_, '_>,
  state: &State,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  match apply.value.cmp("none") {
    core::cmp::Ordering::Equal => Ok(GroupResources::Available),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      store_group_filter(apply.node, state, apply.bounds, cache, group)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Clip, mask and filter conversions share the enclosing element depth limit"
  )
)]
fn store_group_filter(
  node: SvgNode,
  state: &State,
  bounds: Option<NonZeroRect>,
  cache: &mut Cache,
  group: &mut Group,
) -> Result<GroupResources, console_core_never::Never> {
  match super::filter::convert(node, state, bounds, cache) {
    Ok(compiled) => {
      group.filters = compiled;

      Ok(GroupResources::Available)
    }
    Err(problem) => {
      console_core_logging::debug!("SVG element has no usable filter reference: {problem:?}");

      Ok(GroupResources::InvalidReference)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The element guard remains held while path conversion resolves paints and markers"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Markers and layered fill and stroke nodes reuse the same immutable outline"
  )
)]
fn convert_path(
  node: SvgNode,
  path: console_core_paths::Path,
  state: &State,
  cache: &mut Cache,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(verbs) = path.verbs();

  match verbs {
    [] | [_] => return Ok(()),
    [_, _, ..] => {}
  }

  let outline = Arc::new(path);
  let Ok(paints) = resolved_path_paints(node, &outline, state, cache);
  let Ok(paints_2) = contextual_path_paints(paints, &outline, parent.abs_transform, cache);
  let Ok(marker) = path_markers(
    MarkerDraw {
      node,
      outline: &outline,
      paints: &paints_2,
      transform: parent.abs_transform,
    },
    state,
    cache,
  );
  let Ok(drawn) = drawn_path(node, outline, paints_2, state, parent.abs_transform);
  let Ok(raw_paint_order) = paints_order(node);

  match drawn {
    Some(path_2) => emit_path(parent, path_2, marker, raw_paint_order),
    None => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Markers and layered fill and stroke nodes reuse the same immutable outline"
  )
)]
type SharedOutline = Arc<console_core_paths::Path>;

fn paints_order(
  node: SvgNode,
) -> core::result::Result<
  console_core_scalable_vector_graphics_values::PaintOrder,
  console_core_never::Never,
> {
  let Ok(authored_order) = node.find_attribute(AId::PaintOrder);

  Ok(match authored_order {
    Some(order) => order,
    None => console_core_scalable_vector_graphics_values::PaintOrder::default(),
  })
}

struct PathPaints {
  fill: Option<Fill>,
  stroke: Option<Stroke>,
  visibility: Visibility,
  rendering_mode: ShapeRendering,
  paint_order: PaintOrder,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "A linked pattern reenters path conversion through children guarded by convert_element"
  )
)]
fn resolved_path_paints(
  node: SvgNode,
  outline: &SharedOutline,
  state: &State,
  cache: &mut Cache,
) -> core::result::Result<PathPaints, console_core_never::Never> {
  let Ok(object_bounds) = path_object_bounds(outline);
  let Ok(fill) = super::style::resolve_fill(node, object_bounds, state, cache);
  let Ok(stroke) = super::style::resolve_stroke(node, object_bounds, state, cache);
  let Ok(visibility) = path_visibility(node);
  let Ok(rendering_mode) = path_rendering(node, state);
  let Ok(raw_paint_order) = paints_order(node);
  let Ok(paint_order) = svg_paint_order_to_usvg(raw_paint_order);

  Ok(PathPaints {
    fill,
    stroke,
    visibility,
    rendering_mode,
    paint_order,
  })
}

fn path_object_bounds(
  outline: &SharedOutline,
) -> core::result::Result<super::style::ObjectBounds, console_core_never::Never> {
  let Ok(bounds) = outline.bounds();
  let Ok(width) = bounds.width();
  let Ok(height) = bounds.height();

  Ok(super::style::ObjectBounds::from(
    [width, height].into_iter().all(|dimension| dimension > 0.0),
  ))
}

fn path_visibility(node: SvgNode) -> core::result::Result<Visibility, console_core_never::Never> {
  let Ok(authored_visibility) = node.find_attribute(AId::Visibility);

  Ok(match authored_visibility {
    Some(value) => value,
    None => Visibility::Visible,
  })
}

fn path_rendering(
  node: SvgNode,
  state: &State,
) -> core::result::Result<ShapeRendering, console_core_never::Never> {
  let Ok(authored_rendering) = node.find_attribute(AId::ShapeRendering);

  Ok(match authored_rendering {
    Some(mode) => mode,
    None => state.opt.shape_rendering,
  })
}

fn contextual_path_paints(
  mut paints: PathPaints,
  outline: &SharedOutline,
  path_transform: Transform,
  cache: &mut Cache,
) -> core::result::Result<PathPaints, console_core_never::Never> {
  let Ok(()) = apply_fill_context(&mut paints.fill, outline, path_transform, cache);
  let Ok(()) = apply_stroke_context(&mut paints.stroke, outline, path_transform, cache);

  Ok(paints)
}

fn apply_fill_context(
  fill: &mut Option<Fill>,
  outline: &SharedOutline,
  path_transform: Transform,
  cache: &mut Cache,
) -> core::result::Result<(), console_core_never::Never> {
  match fill.as_mut() {
    Some(fill_2) => apply_paint_context(
      &mut fill_2.paint,
      &mut fill_2.context_element,
      outline,
      path_transform,
      cache,
    ),
    None => Ok(()),
  }
}

fn apply_stroke_context(
  stroke: &mut Option<Stroke>,
  outline: &SharedOutline,
  path_transform: Transform,
  cache: &mut Cache,
) -> core::result::Result<(), console_core_never::Never> {
  match stroke.as_mut() {
    Some(stroke_2) => apply_paint_context(
      &mut stroke_2.paint,
      &mut stroke_2.context_element,
      outline,
      path_transform,
      cache,
    ),
    None => Ok(()),
  }
}

fn apply_paint_context(
  paint: &mut Paint,
  context: &mut Option<ContextElement>,
  outline: &SharedOutline,
  path_transform: Transform,
  cache: &mut Cache,
) -> core::result::Result<(), console_core_never::Never> {
  match *context {
    Some(ContextElement::PathNode(context_transform, context_bbox)) => {
      let Ok(context_rect) = context_rectangle(context_bbox);
      let Ok(bounds) = outline.bounds();
      let area = super::paint_server::PaintArea {
        context_transform,
        context_bbox: context_rect,
        path_transform,
        bbox: bounds,
      };
      let Ok(_answer) = process_paint(
        paint,
        super::paint_server::PaintCoordinates::Context,
        area,
        cache,
      );
      *context = None;

      Ok(())
    }
    Some(ContextElement::UseNode) | None => Ok(()),
  }
}

fn context_rectangle(
  context_bbox: Option<NonZeroRect>,
) -> core::result::Result<Option<FloatRectangle>, console_core_never::Never> {
  match context_bbox {
    Some(rect) => {
      let Ok(mapped) = rect.to_rect();

      Ok(Some(mapped))
    }
    None => Ok(None),
  }
}

struct MarkerDraw<'a, 'input> {
  node: SvgNode<'a, 'input>,
  outline: &'a SharedOutline,
  paints: &'a PathPaints,
  transform: Transform,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Marker children enter convert_element under the shared conversion depth limit"
  )
)]
fn path_markers(
  draw: MarkerDraw<'_, '_>,
  state: &State,
  cache: &mut Cache,
) -> core::result::Result<Option<Group>, console_core_never::Never> {
  let Ok(marker_validity) = marker::is_valid(draw.node);

  match (marker_validity, draw.paints.visibility) {
    (crate::IsValidAnswer::Yes, Visibility::Visible) => drawn_markers(draw, state, cache),
    (_, _) => Ok(None),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The element guard remains held while path conversion resolves paints and markers"
  )
)]
fn drawn_markers(
  draw: MarkerDraw<'_, '_>,
  state: &State,
  cache: &mut Cache,
) -> core::result::Result<Option<Group>, console_core_never::Never> {
  let Ok(empty) = Group::empty();
  let mut marker_group = Group {
    abs_transform: draw.transform,
    ..empty
  };
  let Ok(marker_state) = marker_context(draw.outline, draw.paints, state, draw.transform);
  let Ok(()) = marker::convert(
    draw.node,
    draw.outline,
    &marker_state,
    cache,
    &mut marker_group,
  );
  let Ok(_) = marker_group.calculate_bounding_boxes();

  Ok(Some(marker_group))
}

fn marker_context<'state>(
  outline: &SharedOutline,
  paints: &PathPaints,
  state: &'state State<'state>,
  path_transform: Transform,
) -> core::result::Result<State<'state>, console_core_never::Never> {
  let mut marker_state = state.clone();
  let Ok(bbox) = tight_marker_bbox(outline);
  marker_state.context_paint = ContextPaint {
    fill: paints.fill.clone().map(|mut fill| {
      fill.context_element = Some(ContextElement::PathNode(path_transform, bbox));
      fill
    }),
    stroke: paints.stroke.clone().map(|mut stroke| {
      stroke.context_element = Some(ContextElement::PathNode(path_transform, bbox));
      stroke
    }),
  };

  Ok(marker_state)
}

fn tight_marker_bbox(
  outline: &SharedOutline,
) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
  let Ok(bounds) = outline.compute_tight_bounds();

  match bounds {
    Some(rect) => rect.to_non_zero_rect(),
    None => Ok(None),
  }
}

fn drawn_path(
  node: SvgNode,
  outline: SharedOutline,
  paints: PathPaints,
  state: &State,
  path_transform: Transform,
) -> core::result::Result<Option<Path>, console_core_never::Never> {
  let Ok(id) = path_element_id(node, state);
  let paint_visibility = match (&paints.fill, &paints.stroke) {
    (None, None) => Visibility::Hidden,
    (_, _) => paints.visibility,
  };

  Path::new(crate::tree::PathParts {
    id,
    visible: paint_visibility,
    fill: paints.fill,
    stroke: paints.stroke,
    paint_order: paints.paint_order,
    rendering_mode: paints.rendering_mode,
    data: outline,
    abs_transform: path_transform,
  })
}

fn path_element_id(
  node: SvgNode,
  state: &State,
) -> core::result::Result<String, console_core_never::Never> {
  Ok(match state.parent_markers.len() {
    0 => {
      let Ok(element_id) = node.element_id();

      element_id.to_string()
    }
    1.. => String::new(),
  })
}

fn emit_path(
  parent: &mut Group,
  path: Path,
  marker: Option<Group>,
  raw_paint_order: console_core_scalable_vector_graphics_values::PaintOrder,
) -> core::result::Result<(), console_core_never::Never> {
  match (raw_paint_order.order, marker) {
    ([PaintOrderKind::Markers, _, _], Some(markers_node)) => {
      parent.children.push(Node::Group(Box::new(markers_node)));
      parent.children.push(Node::Path(Box::new(path.clone())));

      Ok(())
    }
    ([first, PaintOrderKind::Markers, last], Some(markers_node)) => {
      let Ok(()) = append_single_paint_path(first, &path, parent);
      parent.children.push(Node::Group(Box::new(markers_node)));
      append_single_paint_path(last, &path, parent)
    }
    ([_, _, PaintOrderKind::Markers], Some(markers_node)) => {
      parent.children.push(Node::Path(Box::new(path.clone())));
      parent.children.push(Node::Group(Box::new(markers_node)));

      Ok(())
    }
    (_, _) => {
      parent.children.push(Node::Path(Box::new(path.clone())));

      Ok(())
    }
  }
}

fn append_single_paint_path(
  paint_order_kind: PaintOrderKind,
  path: &Path,
  parent: &mut Group,
) -> core::result::Result<(), console_core_never::Never> {
  match (paint_order_kind, &path.fill, &path.stroke) {
    (PaintOrderKind::Fill, Some(_), _) => {
      let mut fill_path = path.clone();
      fill_path.stroke = None;
      fill_path.id = String::new();
      parent.children.push(Node::Path(Box::new(fill_path)));
    }
    (PaintOrderKind::Stroke, _, Some(_)) => {
      let mut stroke_path = path.clone();
      stroke_path.fill = None;
      stroke_path.id = String::new();
      parent.children.push(Node::Path(Box::new(stroke_path)));
    }
    (PaintOrderKind::Fill, None, _)
    | (PaintOrderKind::Stroke, _, None)
    | (PaintOrderKind::Markers, _, _) => {}
  }

  Ok(())
}

pub fn svg_paint_order_to_usvg(
  order: console_core_scalable_vector_graphics_values::PaintOrder,
) -> core::result::Result<PaintOrder, console_core_never::Never> {
  Ok(
    match (
      match order.order {
        [_explicit_element, ..] => _explicit_element,
      },
      match order.order {
        [_, _explicit_element, ..] => _explicit_element,
      },
    ) {
      (console_core_scalable_vector_graphics_values::PaintOrderKind::Stroke, _) => {
        PaintOrder::StrokeAndFill
      }
      (
        console_core_scalable_vector_graphics_values::PaintOrderKind::Markers,
        console_core_scalable_vector_graphics_values::PaintOrderKind::Stroke,
      ) => PaintOrder::StrokeAndFill,
      _ => PaintOrder::FillAndStroke,
    },
  )
}

impl SvgNode<'_, '_> {
  pub(crate) fn resolve_transform(
    &self,
    transform_aid: AId,
    state: &State,
  ) -> core::result::Result<Transform, console_core_never::Never> {
    let Ok(authored) = self.attribute(transform_aid);
    let mut transform: Transform = match authored {
      Some(transform) => transform,
      None => Transform::default(),
    };
    let transform_origin: Option<TransformOrigin> = {
      let Ok(explicit_value) = self.attribute(AId::TransformOrigin);
      explicit_value
    };

    match transform_origin {
      Some(transform_origin_2) => {
        let dx = {
          let Ok(explicit_value) = convert_length(
            transform_origin_2.x_offset,
            *self,
            AId::Width,
            Units::UserSpaceOnUse,
            state,
          );
          explicit_value
        };
        let dy = {
          let Ok(explicit_value) = convert_length(
            transform_origin_2.y_offset,
            *self,
            AId::Height,
            Units::UserSpaceOnUse,
            state,
          );
          explicit_value
        };
        transform = {
          let Ok(explicit_value) = ({
            let Ok(explicit_value) = ({
              let Ok(explicit_value) = Transform::default()
                .pre_translate_by(::console_core_paths::Point { x: dx, y: dy });
              explicit_value
            })
            .pre_concat(transform);
            explicit_value
          })
          .pre_translate_by(::console_core_paths::Point { x: -dx, y: -dy });
          explicit_value
        };
      }
      None => {}
    }

    Ok(transform)
  }
}
