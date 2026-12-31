use crate::fallback::{FontFallbackIter, FontFallbackRequest};
use crate::{
  Align, Attrs, AttrsList, CacheKeyFlags, Color, DecorationMetrics, DecorationSpan, Ellipsize,
  EllipsizeHeightLimit, Family, Font, FontSystem, GlyphDecorationData, Hinting, LayoutGlyph,
  LayoutLine, Metrics, Wrap,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;

use alloc::collections::VecDeque;
use core::cmp::Ordering;
use core::fmt;
use core::mem;
use core::ops::Range;

use console_core_font_database::{Pitch, Style};
use console_core_text_boundaries::{ClusterKind, UnicodeSegmentation};
use console_core_writing_scripts::{Script, UnicodeScript};
use std::collections::hash_map::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shaping {
  Basic,

  Advanced,
}

impl Shaping {
  fn run(
    self,
    glyphs: &mut Vec<ShapeGlyph>,
    font_system: &mut FontSystem,
    (line, attrs_list): (&str, &AttrsList),
    options: RunShaping,
  ) -> Result<(), console_core_never::Never> {
    match self {
      Self::Basic => shape_skip(
        font_system,
        glyphs,
        line,
        attrs_list,
        options.start_run,
        options.end_run,
      ),
      #[cfg(not(feature = "shape-run-cache"))]
      Self::Advanced => shape_run(glyphs, font_system, line, attrs_list, options),
      #[cfg(feature = "shape-run-cache")]
      Self::Advanced => shape_run_cached(glyphs, font_system, line, attrs_list, options),
    }
  }
}

const NUM_SHAPE_PLANS: u32 = 6;

#[derive(Default)]
pub struct ShapeBuffer {
  shape_plan_cache: VecDeque<(
    console_core_font_database::ID,
    console_core_text_shaping::ShapePlan,
  )>,

  harfrust_buffer: Option<console_core_text_shaping::UnicodeBuffer>,

  scripts: Vec<Script>,

  spans: Vec<ShapeSpan>,

  words: Vec<ShapeWord>,

  visual_lines: Vec<VisualLine>,
  cached_visual_lines: Vec<VisualLine>,

  glyph_sets: Vec<Vec<LayoutGlyph>>,
}

#[derive(Debug)]
struct LayoutStorage {
  visual_lines: Vec<VisualLine>,
  cached_visual_lines: Vec<VisualLine>,
  cached_glyph_sets: Vec<Vec<LayoutGlyph>>,
}

impl ShapeBuffer {
  fn recycle_layout(
    &mut self,
    layout_lines: &mut Vec<LayoutLine>,
  ) -> Result<LayoutStorage, console_core_never::Never> {
    let mut visual_lines = mem::take(&mut self.visual_lines);
    let mut cached_visual_lines = mem::take(&mut self.cached_visual_lines);
    cached_visual_lines.clear();
    cached_visual_lines.extend(visual_lines.drain(..).map(|mut l| {
      match l.clear() {
        Ok(value) => value,
      };

      l
    }));

    let mut cached_glyph_sets = mem::take(&mut self.glyph_sets);
    cached_glyph_sets.clear();
    cached_glyph_sets.extend(layout_lines.drain(..).rev().map(|mut v| {
      v.glyphs.clear();
      v.glyphs
    }));

    Ok(LayoutStorage {
      visual_lines,
      cached_visual_lines,
      cached_glyph_sets,
    })
  }
}

impl fmt::Debug for ShapeBuffer {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.pad("ShapeBuffer { .. }")
  }
}

fn text_range(line: &str, range: Range<u32>) -> Result<Option<&str>, console_core_never::Never> {
  let Ok(start) = console_core_number_conversion::index(range.start);
  let Ok(end) = console_core_number_conversion::index(range.end);
  Ok(line.get(start..end))
}

fn glyph_cluster_ends(
  glyphs: &mut [ShapeGlyph],
  direction: crate::TextDirection,
  run_end: crate::RunEnd,
) -> Result<(), console_core_never::Never> {
  match direction {
    crate::TextDirection::LeftToRight => assign_cluster_ends(glyphs.iter_mut().rev(), run_end),
    crate::TextDirection::RightToLeft => assign_cluster_ends(glyphs.iter_mut(), run_end),
  }
}

fn assign_cluster_ends<'a>(
  glyphs: impl Iterator<Item = &'a mut ShapeGlyph>,
  run_end: crate::RunEnd,
) -> Result<(), console_core_never::Never> {
  let mut next_start = run_end.0;
  let mut cluster_end = run_end.0;

  for glyph in glyphs {
    match Equality::from(glyph.start == next_start) {
      Equality::Unequal => cluster_end = next_start,
      Equality::Equal => {}
    }

    glyph.end = cluster_end;
    next_start = glyph.start;
  }

  Ok(())
}

#[doc = "Submit the entire run in one push to keep shaping byte offsets relative to the run."]
fn shape_fallback(
  scratch: &mut ShapeBuffer,
  glyphs: &mut Vec<ShapeGlyph>,
  font: &Font,
  run: &str,
  attrs_list: &AttrsList,
  options: FallbackShaping,
) -> Result<Vec<u32>, console_core_never::Never> {
  let mut buffer = match scratch.harfrust_buffer.take() {
    Some(recycled) => recycled,
    None => {
      let Ok(explicit_value) = console_core_text_shaping::UnicodeBuffer::new();
      explicit_value
    }
  };
  let Ok(direction) = shape_fallback_direction(options);
  ({
    let Ok(explicit_value) = buffer.set_direction(direction);
    explicit_value
  });

  let normalized = run.find('\t').map(|_| run.replace('\t', " "));
  let text = match normalized.as_deref() {
    Some(expanded) => expanded,
    None => run,
  };
  let Ok(()) = buffer.push_str(text);

  ({
    let Ok(explicit_value) = buffer.guess_segment_properties();
    explicit_value
  });

  let Ok(attrs) = attrs_list.get_span(options.start_run);
  let Ok(feature_start) = console_core_number_conversion::index(0);
  let Ok(feature_end) = console_core_number_conversion::index(u32::MAX);
  let features: Vec<_> = attrs
    .font_features
    .features
    .iter()
    .map(|feature| {
      let Ok(bytes) = feature.tag.as_bytes();
      let Ok(tag) = console_core_text_shaping::Tag::new(bytes);

      {
        let Ok(explicit_value) =
          console_core_text_shaping::Feature::new(tag, feature.value, feature_start..feature_end);
        explicit_value
      }
    })
    .collect();

  let Ok(shaper) = font.shaper();
  let Ok(plan) = shape_plan(&mut scratch.shape_plan_cache, font, &buffer, &features);
  let shaped = {
    let Ok(explicit_value) = shaper.shape(buffer, {
      let Ok(explicit_value) = ({
        let Ok(explicit_value) = ({
          let Ok(explicit_value) = console_core_text_shaping::ShapeOptions::new();
          explicit_value
        })
        .plan(plan);
        explicit_value
      })
      .features(&features);
      explicit_value
    });
    explicit_value
  };
  let Ok(missing) = append_shaped_glyphs(glyphs, font, attrs_list, options, &shaped);
  scratch.harfrust_buffer = Some({
    let Ok(explicit_value) = shaped.clear();
    explicit_value
  });

  Ok(missing)
}

fn shape_fallback_direction(
  options: FallbackShaping,
) -> Result<console_core_text_shaping::Direction, console_core_never::Never> {
  Ok(match options.span_direction {
    crate::TextDirection::LeftToRight => console_core_text_shaping::Direction::LeftToRight,
    crate::TextDirection::RightToLeft => console_core_text_shaping::Direction::RightToLeft,
  })
}

fn shape_plan<'a>(
  cache: &'a mut VecDeque<(
    console_core_font_database::ID,
    console_core_text_shaping::ShapePlan,
  )>,
  font: &Font,
  buffer: &console_core_text_shaping::UnicodeBuffer,
  features: &[console_core_text_shaping::Feature],
) -> Result<Option<&'a console_core_text_shaping::ShapePlan>, console_core_never::Never> {
  let Ok(id) = font.id();
  let Ok(instance) = font.shaper_instance();
  let Ok(language) = buffer.language();
  let Ok(script) = buffer.script();
  let Ok(direction) = buffer.direction();
  let Ok(plan_key) = console_core_text_shaping::ShapePlanKey::new(Some(script), direction);
  let Ok(plan_key_with_features) = plan_key.features(features);
  let Ok(plan_key_with_instance) = plan_key_with_features.instance(Some(instance));
  let Ok(plan_key_with_language) = plan_key_with_instance.language(language.as_ref());
  let Ok(existing) = shape_plan_existing(cache, id, &plan_key_with_language);

  match existing {
    Some(position) => {
      let Ok(index) = console_core_number_conversion::index(position);
      return Ok(cache.get(index).map(|(_, plan)| plan));
    }
    None => {}
  }

  let Ok(shaper) = font.shaper();
  let plan = match console_core_text_shaping::ShapePlan::new(
    shaper,
    direction,
    Some(script),
    language.as_ref(),
    features,
  ) {
    Ok(created) => created,
    Err(_unavailable_plan) => return Ok(None),
  };
  let Ok(limit) = console_core_number_conversion::index(NUM_SHAPE_PLANS);

  match ::core::cmp::PartialOrd::partial_cmp(&(cache.len()), &(limit)) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
      let _evicted = cache.pop_front();
    }
    Some(::core::cmp::Ordering::Less) | None => {}
  }

  cache.push_back((id, plan));
  Ok(cache.back().map(|(_, cached)| cached))
}

fn shape_plan_existing<'a>(
  cache: &'a mut VecDeque<(
    console_core_font_database::ID,
    console_core_text_shaping::ShapePlan,
  )>,
  id: console_core_font_database::ID,
  plan_key_with_language: &console_core_text_shaping::ShapePlanKey<'_>,
) -> Result<Option<u32>, console_core_never::Never> {
  Ok(
    cache
      .iter()
      .position(|(font_id, plan)| match Equality::from(*font_id == id) {
        Equality::Unequal => false,
        Equality::Equal => matches!(
          plan_key_with_language.matches(plan),
          Ok(console_core_text_shaping::explicit_answers::GlyphMatch::Matched)
        ),
      })
      .map(|index| {
        let Ok(position) = console_core_number_conversion::fitted::<_, u32>(index);
        position
      }),
  )
}

fn append_shaped_glyphs(
  glyphs: &mut Vec<ShapeGlyph>,
  font: &Font,
  attrs_list: &AttrsList,
  options: FallbackShaping,
  shaped: &console_core_text_shaping::GlyphBuffer,
) -> Result<Vec<u32>, console_core_never::Never> {
  let Ok(metrics) = font.metrics();
  let Ok(font_id) = font.id();
  let Ok(font_monospace_em_width) = font.monospace_em_width();
  let font_scale = f32::from(metrics.units_per_em);
  let ascent = metrics.ascent.0 / font_scale;
  let descent = -metrics.descent.0 / font_scale;
  let em_distance = |units| {
    let Ok(value) = console_core_number_conversion::narrow_f32(f64::from(units));
    value / font_scale
  };
  let infos = {
    let Ok(explicit_value) = shaped.glyph_infos();
    explicit_value
  };
  let positions = {
    let Ok(explicit_value) = shaped.glyph_positions();
    explicit_value
  };
  let mut missing = Vec::new();
  let Ok(first_glyph) = console_core_number_conversion::fitted::<_, u32>(glyphs.len());
  let Ok(glyph_start) = console_core_number_conversion::index(first_glyph);
  glyphs.reserve(infos.len());

  for (info, position) in infos.iter().zip(positions) {
    let Ok(cluster) = console_core_number_conversion::fitted::<_, u32>(info.cluster);
    let start = options.start_run.within_limits_add(cluster);
    let Ok(glyph_id) = console_core_number_conversion::fitted::<_, u16>(info.glyph_id);

    match info.glyph_id {
      0 => missing.push(start),
      _ => {}
    }

    let Ok(attrs) = attrs_list.get_span(start);
    let Ok(cache_key_flags) = override_fake_italic(attrs.cache_key_flags, font, &attrs);
    glyphs.push(ShapeGlyph {
      start,
      end: options.end_run.0,
      x_advance: em_distance(position.x_advance)
        + attrs.letter_spacing_opt.map_or(0.0, |spacing| spacing.0),
      y_advance: em_distance(position.y_advance),
      x_offset: em_distance(position.x_offset),
      y_offset: em_distance(position.y_offset),
      ascent,
      descent,
      font_monospace_em_width,
      font_id,
      font_weight: attrs.weight,
      glyph_id,
      color_opt: attrs.color_opt,
      metadata: attrs.metadata,
      cache_key_flags,
      metrics_opt: attrs.metrics_opt.map(Into::into),
    });
  }

  match glyphs.get_mut(glyph_start..) {
    Some(new_glyphs) => {
      let Ok(()) = glyph_cluster_ends(new_glyphs, options.span_direction, options.end_run);
    }
    None => {}
  }

  Ok(missing)
}

fn collect_run_scripts(
  scripts: &mut Vec<Script>,
  run: &str,
) -> Result<(), console_core_never::Never> {
  scripts.clear();
  let mut seen = crate::HashMap::default();

  for character in run.chars() {
    let Ok(script) = character.script();

    let excluded = matches!(
      script,
      Script::Common | Script::Inherited | Script::Latin | Script::Unknown
    );

    match crate::Presence::from(excluded) {
      crate::Presence::Present => continue,
      crate::Presence::Absent => {}
    }

    match seen.entry(script) {
      Entry::Occupied(_) => {}
      Entry::Vacant(slot) => {
        slot.insert(());
        scripts.push(script);
      }
    }
  }

  Ok(())
}

fn shape_run(
  glyphs: &mut Vec<ShapeGlyph>,
  font_system: &mut FontSystem,
  line: &str,
  attrs_list: &AttrsList,
  RunShaping {
    start_run,
    end_run,
    span_direction,
  }: RunShaping,
) -> Result<(), console_core_never::Never> {
  let Ok(checked_range) = text_range(line, start_run..end_run.0);
  let run = match checked_range {
    Some(text) => text,
    None => return Ok(()),
  };
  let options = FallbackShaping {
    start_run,
    end_run,
    span_direction,
  };
  shape_selected(glyphs, font_system, run, attrs_list, options)
}

fn shape_selected(
  glyphs: &mut Vec<ShapeGlyph>,
  font_system: &mut FontSystem,
  run: &str,
  attrs_list: &AttrsList,
  options: FallbackShaping,
) -> Result<(), console_core_never::Never> {
  let Ok(attrs) = attrs_list.get_span(options.start_run);
  let word = crate::words::Word {
    text: run,
    attrs: attrs_list,
    direction: options.span_direction,
    start: options.start_run,
  };
  let Ok(lookup) = word.lookup(&font_system.words, &attrs, glyphs);

  match lookup {
    crate::words::Lookup::Reused => Ok(()),
    crate::words::Lookup::Bypass => shape_word(glyphs, font_system, &word, attrs, options),
    crate::words::Lookup::Store(key) => {
      let Ok(first) = console_core_number_conversion::fitted::<_, u32>(glyphs.len());
      let Ok(()) = shape_word(glyphs, font_system, &word, attrs, options);
      let Ok(start) = console_core_number_conversion::index(first);

      match glyphs.get(start..) {
        Some(shaped) => word.store(&mut font_system.words, key, shaped),
        None => Ok(()),
      }
    }
  }
}

fn shape_word(
  glyphs: &mut Vec<ShapeGlyph>,
  font_system: &mut FontSystem,
  word: &crate::words::Word<'_>,
  attrs: Attrs<'_>,
  options: FallbackShaping,
) -> Result<(), console_core_never::Never> {
  let run = word.text;
  let mut scratch = mem::take(&mut font_system.shape_buffer);
  let Ok(()) = collect_run_scripts(&mut scratch.scripts, run);
  console_core_logging::trace!("      Run {:?}: '{}'", scratch.scripts, run);

  let Ok(fonts) = font_system.get_font_matches(&attrs);
  let default_families = [&attrs.family];
  let scripts = mem::take(&mut scratch.scripts);
  let Ok(mut font_iter) = FontFallbackIter::new(FontFallbackRequest {
    font_system,
    font_match_keys: &fonts,
    default_families: &default_families,
    scripts: &scripts,
    word: run,
    ideal_weight: attrs.weight,
  });

  let font = match font_iter.next() {
    Some(selected) => selected,
    None => {
      scratch.scripts = scripts;
      font_system.shape_buffer = scratch;
      return Ok(());
    }
  };
  let Ok(()) = shape_with_fallback(glyphs, &mut scratch, (&font, &mut font_iter), word, options);
  let Ok(()) = font_iter.check_missing(run);
  scratch.scripts = scripts;
  font_system.shape_buffer = scratch;
  Ok(())
}

fn shape_with_fallback(
  glyphs: &mut Vec<ShapeGlyph>,
  scratch: &mut ShapeBuffer,
  (font, font_iter): (&Font, &mut FontFallbackIter<'_>),
  word: &crate::words::Word<'_>,
  options: FallbackShaping,
) -> Result<(), console_core_never::Never> {
  let run = word.text;
  let attrs_list = word.attrs;
  let Ok(first_glyph) = console_core_number_conversion::fitted::<_, u32>(glyphs.len());
  let Ok(initial_missing) = shape_fallback(scratch, glyphs, font, run, attrs_list, options);
  let mut missing = initial_missing
    .into_iter()
    .collect::<alloc::collections::BTreeSet<_>>();

  match missing.len() {
    0 => {}
    1.. => {
      for fallback_font in font_iter.by_ref() {
        let Ok(font_id) = fallback_font.id();
        console_core_logging::trace!("Evaluating fallback with font '{font_id:?}'");
        let mut fallback_glyphs = Vec::new();
        let Ok(fallback_missing) = shape_fallback(
          scratch,
          &mut fallback_glyphs,
          &fallback_font,
          run,
          attrs_list,
          options,
        );
        let Ok(()) = merge_fallback_glyphs(
          glyphs,
          crate::GlyphIndex(first_glyph),
          &mut missing,
          fallback_glyphs,
          fallback_missing,
        );

        match missing.len() {
          0 => break,
          1.. => {}
        }
      }
    }
  }

  Ok(())
}

fn merge_fallback_glyphs(
  glyphs: &mut Vec<ShapeGlyph>,
  glyph_start: crate::GlyphIndex,
  missing: &mut alloc::collections::BTreeSet<u32>,
  fallback_glyphs: Vec<ShapeGlyph>,
  fallback_missing: Vec<u32>,
) -> Result<(), console_core_never::Never> {
  let unavailable: alloc::collections::BTreeSet<_> = fallback_missing.into_iter().collect();
  let mut pending: Option<FallbackCluster> = None;

  for glyph in fallback_glyphs {
    match pending.as_mut() {
      Some(cluster) => {
        match (
          glyph.start.cmp(&cluster.range.start),
          glyph.end.cmp(&cluster.range.end),
        ) {
          (Ordering::Greater | Ordering::Equal, Ordering::Less | Ordering::Equal) => {
            cluster.glyphs.push(glyph);
            continue;
          }
          _ => {}
        }
      }
      None => {}
    }

    let Ok(()) = commit_fallback_cluster(glyphs, glyph_start, missing, pending.take());

    pending = match (
      missing.contains(&glyph.start),
      unavailable.contains(&glyph.start),
    ) {
      (true, false) => Some(FallbackCluster {
        range: glyph.start..glyph.end,
        glyphs: vec![glyph],
      }),
      _ => None,
    };
  }

  commit_fallback_cluster(glyphs, glyph_start, missing, pending)
}

struct FallbackCluster {
  range: Range<u32>,
  glyphs: Vec<ShapeGlyph>,
}

fn commit_fallback_cluster(
  glyphs: &mut Vec<ShapeGlyph>,
  glyph_start: crate::GlyphIndex,
  missing: &mut alloc::collections::BTreeSet<u32>,
  pending: Option<FallbackCluster>,
) -> Result<(), console_core_never::Never> {
  let cluster = match pending {
    Some(shaped) => shaped,
    None => return Ok(()),
  };
  let Ok(first_index) = console_core_number_conversion::index(glyph_start.0);
  let run_glyphs = match glyphs.get(first_index..) {
    Some(run) => run,
    None => return Ok(()),
  };
  let inside = |glyph: &ShapeGlyph| {
    matches!(
      (
        glyph.start >= cluster.range.start,
        glyph.end <= cluster.range.end
      ),
      (true, true)
    )
  };
  let Ok(prefix) = console_core_number_conversion::fitted::<_, u32>(
    run_glyphs.iter().take_while(|glyph| !inside(glyph)).count(),
  );
  let Ok(prefix_index) = console_core_number_conversion::index(prefix);
  let Ok(replaced) = console_core_number_conversion::fitted::<_, u32>(
    run_glyphs
      .iter()
      .skip(prefix_index)
      .take_while(|glyph| inside(glyph))
      .count(),
  );
  let Ok(start) = console_core_number_conversion::index(glyph_start.0.within_limits_add(prefix));
  let Ok(end) = console_core_number_conversion::index(
    glyph_start
      .0
      .within_limits_add(prefix)
      .within_limits_add(replaced),
  );
  drop(glyphs.splice(start..end, cluster.glyphs));
  missing.retain(|position| !cluster.range.contains(position));
  Ok(())
}

#[cfg(feature = "shape-run-cache")]
#[doc = "The legacy key has no direction field. Drawing threads use the bounded cache exclusively."]
fn shape_run_cached(
  glyphs: &mut Vec<ShapeGlyph>,
  font_system: &mut FontSystem,
  line: &str,
  attrs_list: &AttrsList,
  options: RunShaping,
) -> Result<(), console_core_never::Never> {
  let run_range = match (&font_system.words, options.span_direction) {
    (None, crate::TextDirection::LeftToRight) => options.start_run..options.end_run.0,
    (Some(_), crate::TextDirection::LeftToRight)
    | (Some(_) | None, crate::TextDirection::RightToLeft) => {
      return shape_run(glyphs, font_system, line, attrs_list, options);
    }
  };
  let Ok(candidate) = run_key(line, attrs_list, run_range);
  let key = match candidate {
    Some(selected) => selected,
    None => return Ok(()),
  };
  reuse_run(glyphs, font_system, (line, attrs_list), options, key)
}

#[cfg(feature = "shape-run-cache")]
fn reuse_run(
  glyphs: &mut Vec<ShapeGlyph>,
  font_system: &mut FontSystem,
  (line, attrs_list): (&str, &AttrsList),
  options: RunShaping,
  key: crate::ShapeRunKey,
) -> Result<(), console_core_never::Never> {
  let Ok(existing) = font_system.shape_run_cache.get(&key);
  let start = options.start_run;

  match existing {
    Some(shaped) => {
      glyphs.extend(shaped.iter().cloned().map(|mut glyph| {
        glyph.start = glyph.start.within_limits_add(start);
        glyph.end = glyph.end.within_limits_add(start);
        glyph
      }));
      Ok(())
    }
    None => {
      let mut shaped = Vec::new();
      let Ok(()) = shape_run(&mut shaped, font_system, line, attrs_list, options);
      glyphs.extend_from_slice(&shaped);

      for glyph in &mut shaped {
        glyph.start = glyph.start.within_limits_subtract(start);
        glyph.end = glyph.end.within_limits_subtract(start);
      }

      font_system.shape_run_cache.insert(key, shaped)
    }
  }
}

#[cfg(feature = "shape-run-cache")]
fn run_key(
  line: &str,
  attrs_list: &AttrsList,
  range: Range<u32>,
) -> Result<Option<crate::ShapeRunKey>, console_core_never::Never> {
  let Ok(selected) = text_range(line, range.clone());
  let text = match selected {
    Some(text) => text,
    None => return Ok(None),
  };
  clipped_attrs(text, attrs_list, range).map(Some)
}

#[cfg(feature = "shape-run-cache")]
fn clipped_attrs(
  text: &str,
  attrs_list: &AttrsList,
  range: Range<u32>,
) -> Result<crate::ShapeRunKey, console_core_never::Never> {
  use console_core_schema::{Equivalence, Identity, Schema};
  let Ok(defaults) = attrs_list.defaults();
  let Ok(default_attrs) = crate::AttrsOwned::new(&defaults);
  let mut attrs_spans = Vec::new();

  for (span, attrs) in &attrs_list.spans {
    let start = span.start.within_limits_subtract(range.start);
    let end = span.end.min(range.end).within_limits_subtract(range.start);

    match end.within_limits_subtract(start) {
      0 => continue,
      1.. => {}
    }

    let Ok(relation) = Identity::<_>::SCHEMA.equivalent(attrs, &default_attrs);

    match relation {
      Equivalence::Equal => {}
      Equivalence::Different => attrs_spans.push((start..end, attrs.clone())),
    }
  }

  Ok(crate::ShapeRunKey {
    text: text.to_owned(),
    default_attrs,
    attrs_spans,
  })
}

fn shape_skip(
  font_system: &mut FontSystem,
  glyphs: &mut Vec<ShapeGlyph>,
  line: &str,
  attrs_list: &AttrsList,
  start_run: u32,
  end_run: crate::RunEnd,
) -> Result<(), console_core_never::Never> {
  let Ok(attrs) = attrs_list.get_span(start_run);
  let Ok(fonts) = font_system.get_font_matches(&attrs);
  let default_families = [&attrs.family];
  let Ok(mut font_iter) = FontFallbackIter::new(FontFallbackRequest {
    font_system,
    font_match_keys: &fonts,
    default_families: &default_families,
    scripts: &[],
    word: "",
    ideal_weight: attrs.weight,
  });
  let font = match font_iter.next() {
    Some(selected) => selected,
    None => return Ok(()),
  };
  let Ok(first_glyph) = console_core_number_conversion::fitted::<_, u32>(glyphs.len());
  let Ok(glyph_start) = console_core_number_conversion::index(first_glyph);
  let Ok(()) = shape_skip_glyphs(glyphs, &font, line, attrs_list, start_run, end_run);

  let run_glyphs = match glyphs.get_mut(glyph_start..) {
    Some(present) => present,
    None => return Ok(()),
  };

  match attrs.family {
    Family::Name(_) => {}
    Family::Serif | Family::SansSerif | Family::Cursive | Family::Fantasy | Family::Monospace => {
      return Ok(());
    }
  }

  let missing = run_glyphs.iter().any(|glyph| glyph.glyph_id == 0);

  match crate::Presence::from(missing) {
    crate::Presence::Present => {}
    crate::Presence::Absent => return Ok(()),
  }

  let Ok(font_id) = font.id();
  let Ok(db) = font_system.db();
  let Ok(fallback_face) = db.face(font_id);
  let family = match fallback_face.map(|face| face.pitch) {
    Some(Pitch::Fixed) => Family::Monospace,
    Some(Pitch::Proportional) | None => Family::SansSerif,
  };
  let Ok(defaults) = Attrs::new();
  let Ok(with_family) = defaults.family(family);
  let Ok(with_weight) = with_family.weight(attrs.weight);
  let Ok(with_style) = with_weight.style(attrs.style);
  let Ok(fallback_attrs) = with_style.stretch(attrs.stretch);
  let Ok(fallback_fonts) = font_system.get_font_matches(&fallback_attrs);
  let families = [&family];
  let Ok(mut fallback_iter) = FontFallbackIter::new(FontFallbackRequest {
    font_system,
    font_match_keys: &fallback_fonts,
    default_families: &families,
    scripts: &[],
    word: "",
    ideal_weight: attrs.weight,
  });

  match fallback_iter.next() {
    Some(fallback_font) => {
      fill_missing_basic_glyphs(run_glyphs, &fallback_font, line, attrs_list)
    }
    None => Ok(()),
  }
}

fn fill_missing_basic_glyphs(
  glyphs: &mut [ShapeGlyph],
  font: &Font,
  line: &str,
  attrs_list: &AttrsList,
) -> Result<(), console_core_never::Never> {
  let Ok(opened) = font.face();
  let face = match opened {
    Some(parsed) => parsed,
    None => return Ok(()),
  };
  finish_face(glyphs, font, line, attrs_list, &face)
}

fn finish_face(
  glyphs: &mut [ShapeGlyph],
  font: &Font,
  line: &str,
  attrs_list: &AttrsList,
  face: &console_core_text_shaping::FontRef<'_>,
) -> Result<(), console_core_never::Never> {
  let charmap = console_core_font_metrics::MetadataProvider::charmap(face);
  let Ok(metrics) = font.metrics();
  let Ok(glyph_metrics) = crate::font::advances_per_em(face);
  let Ok(font_id) = font.id();
  let Ok(em_width) = font.monospace_em_width();
  let scale = f32::from(metrics.units_per_em);

  for glyph in glyphs.iter_mut().reject(|glyph| glyph.glyph_id != 0) {
    let Ok(checked_range) = text_range(line, glyph.start..glyph.end);
    let text = match checked_range {
      Some(cluster) => cluster,
      None => continue,
    };
    let codepoint = text.chars().next().map_or('\0', |value| value);
    let Ok(glyph_id) = crate::font::glyph_in(&charmap, codepoint);

    match glyph_id {
      0 => continue,
      _ => {}
    }

    let Ok(attrs) = attrs_list.get_span(glyph.start);
    let Ok(advance) = crate::font::advance_in(&glyph_metrics, glyph_id);
    let Ok(flags) = override_fake_italic(attrs.cache_key_flags, font, &attrs);
    glyph.glyph_id = glyph_id;
    glyph.font_id = font_id;
    glyph.font_monospace_em_width = em_width;
    glyph.ascent = metrics.ascent.0 / scale;
    glyph.descent = -metrics.descent.0 / scale;
    glyph.x_advance = advance + attrs.letter_spacing_opt.map_or(0.0, |spacing| spacing.0);
    glyph.cache_key_flags = flags;
  }

  Ok(())
}

fn shape_skip_glyphs(
  glyphs: &mut Vec<ShapeGlyph>,
  font: &Font,
  line: &str,
  attrs_list: &AttrsList,
  start_run: u32,
  end_run: crate::RunEnd,
) -> Result<(), console_core_never::Never> {
  let Ok(opened) = font.face();
  let face = match opened {
    Some(parsed) => parsed,
    None => return Ok(()),
  };
  let Ok(checked_range) = text_range(line, start_run..end_run.0);
  let run = match checked_range {
    Some(text) => text,
    None => return Ok(()),
  };

  let Ok(font_id) = font.id();
  let Ok(font_monospace_em_width) = font.monospace_em_width();
  let charmap = console_core_font_metrics::MetadataProvider::charmap(&face);
  let Ok(metrics) = font.metrics();
  let Ok(glyph_metrics) = crate::font::advances_per_em(&face);
  let scale = f32::from(metrics.units_per_em);
  let ascent = metrics.ascent.0 / scale;
  let descent = -metrics.descent.0 / scale;

  glyphs.extend(run.char_indices().map(|(index, codepoint)| {
    let Ok(offset) = console_core_number_conversion::fitted::<_, u32>(index);
    let Ok(length) = console_core_number_conversion::fitted::<_, u32>(codepoint.len_utf8());
    let start = start_run.within_limits_add(offset);
    let Ok(glyph_id) = crate::font::glyph_in(&charmap, codepoint);
    let Ok(advance) = crate::font::advance_in(&glyph_metrics, glyph_id);
    let Ok(attrs) = attrs_list.get_span(start);
    let Ok(cache_key_flags) = override_fake_italic(attrs.cache_key_flags, font, &attrs);

    ShapeGlyph {
      start,
      end: start.within_limits_add(length),
      x_advance: advance + attrs.letter_spacing_opt.map_or(0.0, |spacing| spacing.0),
      y_advance: 0.0,
      x_offset: 0.0,
      y_offset: 0.0,
      ascent,
      descent,
      font_monospace_em_width,
      font_id,
      font_weight: attrs.weight,
      glyph_id,
      color_opt: attrs.color_opt,
      metadata: attrs.metadata,
      cache_key_flags,
      metrics_opt: attrs.metrics_opt.map(Into::into),
    }
  }));

  Ok(())
}

fn override_fake_italic(
  cache_key_flags: CacheKeyFlags,
  font: &Font,
  attrs: &Attrs,
) -> Result<CacheKeyFlags, console_core_never::Never> {
  {
    Ok(match (font.italic_or_oblique, attrs.style) {
      (false, Style::Italic | Style::Oblique) => cache_key_flags | CacheKeyFlags::FAKE_ITALIC,
      _ => cache_key_flags,
    })
  }
}

#[derive(Clone, Debug)]
#[cfg_attr(test, derive(PartialEq))]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the shaping advances, offsets, ascent and descent are fractions of an em"
  )
)]
pub struct ShapeGlyph {
  pub start: u32,
  pub end: u32,
  pub x_advance: f32,
  pub y_advance: f32,
  pub x_offset: f32,
  pub y_offset: f32,
  pub ascent: f32,
  pub descent: f32,
  pub font_monospace_em_width: Option<f32>,
  pub font_id: console_core_font_database::ID,
  pub font_weight: console_core_font_database::Weight,
  pub glyph_id: u16,
  pub color_opt: Option<Color>,
  pub metadata: u32,
  pub cache_key_flags: CacheKeyFlags,
  pub metrics_opt: Option<Metrics>,
}

impl ShapeGlyph {
  fn adjusted_font_size(
    &self,
    crate::FontSize(font_size): crate::FontSize,
    match_mono_em_width: Option<f32>,
  ) -> Result<f32, console_core_never::Never> {
    Ok(match (match_mono_em_width, self.font_monospace_em_width) {
      (Some(match_em_width), Some(glyph_em_width)) => {
        match <::core::primitive::f32 as ::core::cmp::PartialOrd>::partial_cmp(
          &glyph_em_width,
          &match_em_width,
        ) {
          Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater) | None => {
            let glyph_to_match_factor = glyph_em_width / match_em_width;
            let glyph_font_size =
              glyph_to_match_factor.round().max(1.0) / glyph_to_match_factor * font_size;
            console_core_logging::trace!(
              "Adjusted glyph font size ({font_size} => {glyph_font_size})"
            );
            glyph_font_size
          }
          Some(::core::cmp::Ordering::Equal) => font_size,
        }
      }
      (Some(_), None) | (None, Some(_)) | (None, None) => font_size,
    })
  }

  const fn layout(
    &self,
    crate::FontSize(font_size): crate::FontSize,
    line_height_opt: Option<f32>,
    x: crate::HorizontalPosition,
    y: crate::VerticalPosition,
    w: crate::GlyphWidth,
    level: console_core_text_direction::Level,
  ) -> Result<LayoutGlyph, console_core_never::Never> {
    let crate::HorizontalPosition(x_2) = x;

    let crate::VerticalPosition(y_2) = y;

    let crate::GlyphWidth(w_2) = w;

    {
      Ok(LayoutGlyph {
        start: self.start,
        end: self.end,
        font_size,
        line_height_opt,
        font_id: self.font_id,
        font_weight: self.font_weight,
        glyph_id: self.glyph_id,
        x: x_2,
        y: y_2,
        w: w_2,
        level,
        x_offset: self.x_offset,
        y_offset: self.y_offset,
        color_opt: self.color_opt,
        metadata: self.metadata,
        cache_key_flags: self.cache_key_flags,
      })
    }
  }

  pub fn width(
    &self,
    size: impl Into<crate::FontSize>,
  ) -> Result<f32, console_core_never::Never> {
    let crate::FontSize(font_size) = Into::<crate::FontSize>::into(size);
    Ok(self.metrics_opt.map_or(font_size, |x| x.font_size) * self.x_advance)
  }
}

fn decoration_metrics(
  font: &Font,
) -> Result<(DecorationMetrics, DecorationMetrics, f32), console_core_never::Never> {
  {
    let Ok(metrics) = font.metrics();
    let upem = f32::from(metrics.units_per_em);

    use core::num::FpCategory;

    match upem.classify() {
      FpCategory::Zero => {
        return Ok((
          DecorationMetrics::default(),
          DecorationMetrics::default(),
          0.0,
        ));
      }
      FpCategory::Normal | FpCategory::Subnormal | FpCategory::Infinite | FpCategory::Nan => {}
    }

    Ok((
      DecorationMetrics {
        offset: metrics.underline.map_or(-0.125, |d| d.offset.0 / upem),
        thickness: metrics
          .underline
          .map_or(1.0 / 14.0, |d| d.thickness.0 / upem),
      },
      DecorationMetrics {
        offset: metrics.strikeout.map_or(0.3, |d| d.offset.0 / upem),
        thickness: metrics
          .strikeout
          .map_or(1.0 / 14.0, |d| d.thickness.0 / upem),
      },
      metrics.ascent.0 / upem,
    ))
  }
}

const ELLIPSIS_SPAN: u32 = u32::MAX;

fn shape_ellipsis(
  font_system: &mut FontSystem,
  attrs: &Attrs,
  shaping: Shaping,
  span_direction: crate::TextDirection,
) -> Result<Vec<ShapeGlyph>, console_core_never::Never> {
  {
    let Ok(attrs_list) = AttrsList::new(attrs);
    let level = match span_direction {
      crate::TextDirection::RightToLeft => console_core_text_direction::Level::RIGHT_TO_LEFT,
      crate::TextDirection::LeftToRight => console_core_text_direction::Level::LEFT_TO_RIGHT,
    };
    let Ok(word) = ShapeWord::new(
      font_system,
      "\u{2026}",
      &attrs_list,
      0..({
        let Ok(value) = console_core_number_conversion::fitted::<_, u32>("\u{2026}".len());
        value
      }),
      level,
      crate::Whitespace::Text,
      shaping,
    );
    let mut glyphs = word.glyphs;

    let shaped = glyphs.iter().any(|glyph| glyph.glyph_id != 0);

    match crate::Presence::from(shaped) {
      crate::Presence::Absent => {
        let Ok(fallback) = ShapeWord::new(
          font_system,
          "...",
          &attrs_list,
          0..({
            let Ok(value) = console_core_number_conversion::fitted::<_, u32>("...".len());
            value
          }),
          level,
          crate::Whitespace::Text,
          shaping,
        );
        glyphs = fallback.glyphs;
      }
      crate::Presence::Present => {}
    }

    Ok(glyphs)
  }
}

#[derive(Clone, Debug)]
pub struct ShapeWord {
  pub whitespace: crate::Whitespace,
  pub glyphs: Vec<ShapeGlyph>,
}

impl ShapeWord {
  pub(crate) fn empty() -> Result<Self, console_core_never::Never> {
    {
      Ok(Self {
        whitespace: crate::Whitespace::Blank,
        glyphs: Vec::default(),
      })
    }
  }

  pub fn new(
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    word_range: Range<u32>,
    level: console_core_text_direction::Level,
    whitespace: crate::Whitespace,
    shaping: Shaping,
  ) -> Result<Self, console_core_never::Never> {
    {
      let Ok(mut empty) = Self::empty();

      match empty.build(
        font_system,
        line,
        attrs_list,
        WordShaping {
          word_range,
          level,
          whitespace,
          shaping,
        },
      ) {
        Ok(value) => value,
      };

      Ok(empty)
    }
  }

  pub fn build(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    options: WordShaping,
  ) -> Result<(), console_core_never::Never> {
    let WordShaping {
      word_range,
      level,
      whitespace,
      shaping,
    } = options;

    {
      let Ok(selected) = text_range(line, word_range.clone());
      let word = match selected {
        Some(text) => text,
        None => return Ok(()),
      };

      console_core_logging::trace!("      Word {whitespace:?}: '{word}'");

      let mut glyphs = mem::take(&mut self.glyphs);
      glyphs.clear();

      let Ok(bidi_direction) = level.direction();
      let span_direction = crate::TextDirection::from(bidi_direction);

      let Ok(compatibility) = Self::word_compatibility(word, &word_range, attrs_list);

      match compatibility {
        crate::Compatibility::Compatible => {
          let Ok(_) = shaping.run(
            &mut glyphs,
            font_system,
            (line, attrs_list),
            RunShaping {
              start_run: word_range.start,
              end_run: crate::RunEnd(word_range.end),
              span_direction,
            },
          );
        }
        crate::Compatibility::Incompatible => {
          let Ok(()) = Self::shape_word_runs(
            &mut glyphs,
            font_system,
            (line, word),
            attrs_list,
            WordShaping {
              word_range,
              level,
              whitespace,
              shaping,
            },
          );
        }
      }

      self.whitespace = whitespace;
      self.glyphs = glyphs;

      Ok(())
    }
  }

  fn word_compatibility(
    word: &str,
    range: &Range<u32>,
    attrs_list: &AttrsList,
  ) -> Result<crate::Compatibility, console_core_never::Never> {
    let simple = word.bytes().all(|byte| matches!(byte, b' '..=b'~' | b'\t'));

    match (simple, word.is_empty()) {
      (true, false) => {}
      _ => return Ok(crate::Compatibility::Incompatible),
    }

    let Ok(start) = attrs_list.get_span(range.start);
    let Ok(spans) = attrs_list.spans_iter();

    for (_, owned) in spans
      .reject(|(other, _)| range.end <= other.start)
      .reject(|(other, _)| other.end <= range.start)
    {
      let Ok(attrs) = owned.as_attrs();
      let Ok(compatibility) = start.compatible(&attrs);

      match compatibility {
        crate::Compatibility::Compatible => {}
        crate::Compatibility::Incompatible => return Ok(compatibility),
      }
    }

    Ok(crate::Compatibility::Compatible)
  }

  fn shape_word_runs(
    glyphs: &mut Vec<ShapeGlyph>,
    font_system: &mut FontSystem,
    (line, word): (&str, &str),
    attrs_list: &AttrsList,
    options: WordShaping,
  ) -> Result<(), console_core_never::Never> {
    let Ok(direction) = options.level.direction();
    let span_direction = crate::TextDirection::from(direction);
    let mut start_run = options.word_range.start;
    let Ok(mut attrs) = attrs_list.defaults();
    let Ok(graphemes) = word.grapheme_indices(ClusterKind::Extended);

    for (index, _) in graphemes {
      let Ok(offset) = console_core_number_conversion::fitted::<_, u32>(index);
      let start_egc = options.word_range.start.within_limits_add(offset);
      let Ok(next_attrs) = attrs_list.get_span(start_egc);
      let Ok(compatibility) = attrs.compatible(&next_attrs);

      match compatibility {
        crate::Compatibility::Compatible => continue,
        crate::Compatibility::Incompatible => {}
      }

      let Ok(()) = options.shaping.run(
        glyphs,
        font_system,
        (line, attrs_list),
        RunShaping {
          start_run,
          end_run: crate::RunEnd(start_egc),
          span_direction,
        },
      );
      start_run = start_egc;
      attrs = next_attrs;
    }

    match ::core::cmp::PartialOrd::partial_cmp(&(start_run), &(options.word_range.end)) {
      Some(::core::cmp::Ordering::Less) => options.shaping.run(
        glyphs,
        font_system,
        (line, attrs_list),
        RunShaping {
          start_run,
          end_run: crate::RunEnd(options.word_range.end),
          span_direction,
        },
      ),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Ok(()),
    }
  }

  pub fn width(
    &self,
    font_size: impl Into<crate::FontSize>,
  ) -> Result<f32, console_core_never::Never> {
    let size = Into::<crate::FontSize>::into(font_size);

    {
      let mut width = 0.0;

      for glyph in &self.glyphs {
        width += match glyph.width(size) {
          Ok(value) => value,
        };
      }

      Ok(width)
    }
  }
}

#[derive(Clone, Debug)]
pub struct ShapeSpan {
  pub level: console_core_text_direction::Level,
  pub words: Vec<ShapeWord>,

  pub decoration_spans: Vec<(Range<u32>, GlyphDecorationData)>,
}

enum PunctuationBreak {
  KeepTogether,
  MayBreak,
}

impl From<bool> for PunctuationBreak {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::KeepTogether,
      false => Self::MayBreak,
    }
  }
}

fn punctuation_pair(
  text: &str,
  boundary: u32,
) -> Result<Option<[char; 2]>, console_core_never::Never> {
  let Ok(offset) = console_core_number_conversion::index(boundary);
  let (left, right) = match text.split_at_checked(offset) {
    Some(halves) => halves,
    None => return Ok(None),
  };

  Ok(match (left.chars().next_back(), right.chars().next()) {
    (Some(before), Some(after)) => [before, after]
      .iter()
      .all(char::is_ascii_punctuation)
      .then_some([before, after]),
    (None, Some(_)) | (Some(_), None) | (None, None) => None,
  })
}

fn punctuation_break(
  fonts: &mut FontSystem,
  attrs_list: &AttrsList,
  boundary: u32,
  [left, right]: [char; 2],
) -> Result<PunctuationBreak, console_core_never::Never> {
  let probe = format!("{left}{right}");
  let Ok(attrs) = attrs_list.get_span(boundary);
  let Ok(matches) = fonts.get_font_matches(&attrs);
  let families = [&attrs.family];
  let Ok(mut iter) = FontFallbackIter::new(FontFallbackRequest {
    font_system: fonts,
    font_match_keys: &matches,
    default_families: &families,
    scripts: &[],
    word: &probe,
    ideal_weight: attrs.weight,
  });
  let font = match iter.next() {
    Some(selected) => selected,
    None => return Ok(PunctuationBreak::MayBreak),
  };
  let mut glyphs = Vec::new();
  let Ok(scratch) = iter.shape_caches();
  let Ok(end) = console_core_number_conversion::fitted::<_, u32>(probe.len());
  let _missing = shape_fallback(
    scratch,
    &mut glyphs,
    &font,
    &probe,
    attrs_list,
    FallbackShaping {
      start_run: 0,
      end_run: crate::RunEnd(end),
      span_direction: crate::TextDirection::LeftToRight,
    },
  );

  match glyphs.len().cmp(&probe.chars().count()) {
    core::cmp::Ordering::Less => return Ok(PunctuationBreak::KeepTogether),
    core::cmp::Ordering::Greater => return Ok(PunctuationBreak::MayBreak),
    core::cmp::Ordering::Equal => {}
  }

  let Ok(opened) = font.face();
  let face = match opened {
    Some(parsed) => parsed,
    None => return Ok(PunctuationBreak::KeepTogether),
  };
  let charmap = console_core_font_metrics::MetadataProvider::charmap(&face);
  let decision = glyphs.iter().zip(probe.chars()).any(|(glyph, character)| {
    let Ok(expected) = crate::font::glyph_in(&charmap, character);
    glyph.glyph_id != expected
  });

  Ok(PunctuationBreak::from(decision))
}

impl ShapeSpan {
  pub(crate) fn empty() -> Result<Self, console_core_never::Never> {
    {
      Ok(Self {
        level: console_core_text_direction::Level::LEFT_TO_RIGHT,
        words: Vec::default(),
        decoration_spans: Vec::new(),
      })
    }
  }

  pub fn new(
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    span_range: Range<u32>,
    line_direction: crate::TextDirection,
    level: console_core_text_direction::Level,
    shaping: Shaping,
  ) -> Result<Self, console_core_never::Never> {
    let line_rtl = line_direction == crate::TextDirection::RightToLeft;

    {
      let Ok(mut empty) = Self::empty();

      match empty.build(
        font_system,
        line,
        attrs_list,
        SpanShaping {
          span_range,
          line_direction: crate::TextDirection::from(line_rtl),
          level,
          shaping,
        },
      ) {
        Ok(value) => value,
      };

      Ok(empty)
    }
  }

  pub fn build(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    options: SpanShaping,
  ) -> Result<(), console_core_never::Never> {
    let Ok(checked_range) = text_range(line, options.span_range.clone());
    let span = match checked_range {
      Some(text) => text,
      None => return Ok(()),
    };
    let Ok(direction) = options.level.direction();
    console_core_logging::trace!(
      "  Span {}: '{}'",
      match direction {
        console_core_text_direction::Direction::RightToLeft => "RTL",
        console_core_text_direction::Direction::LeftToRight => "LTR",
      },
      span
    );

    let mut cached_words = mem::take(&mut font_system.shape_buffer.words);
    cached_words.clear();
    let aligned = Equality::from(options.line_direction == crate::TextDirection::from(direction));

    match aligned {
      Equality::Unequal => cached_words.append(&mut self.words),
      Equality::Equal => cached_words.extend(self.words.drain(..).rev()),
    }

    let Ok(()) = self.shape_words(font_system, line, attrs_list, &options, &mut cached_words);

    let Ok(()) = self.build_line_direction(&options, aligned);

    self.level = options.level;
    let Ok(()) =
      self.build_decorations(font_system, attrs_list, options.span_range, cached_words);
    Ok(())
  }

  fn build_line_direction(
    &mut self,
    options: &SpanShaping,
    aligned: Equality,
  ) -> Result<(), console_core_never::Never> {
    match options.line_direction {
      crate::TextDirection::RightToLeft => {
        for word in &mut self.words {
          word.glyphs.reverse();
        }
      }
      crate::TextDirection::LeftToRight => {}
    }

    match aligned {
      Equality::Unequal => self.words.reverse(),
      Equality::Equal => {}
    }

    Ok(())
  }

  fn shape_words(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    options: &SpanShaping,
    cached_words: &mut Vec<ShapeWord>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(selected) = text_range(line, options.span_range.clone());
    let span = match selected {
      Some(text) => text,
      None => return Ok(()),
    };
    let mut start_word = 0;
    let Ok(breaks) = console_core_line_breaking::linebreaks(span);

    for (end_word, _) in breaks {
      let Ok(end_offset) = console_core_number_conversion::fitted::<_, u32>(end_word);
      let boundary = options.span_range.start.within_limits_add(end_offset);

      let Ok(pair) = punctuation_pair(span, end_offset);

      match pair {
        Some([left, right]) => {
          let Ok(decision) = punctuation_break(font_system, attrs_list, boundary, [left, right]);

          match decision {
            PunctuationBreak::KeepTogether => continue,
            PunctuationBreak::MayBreak => {}
          }
        }
        None => {}
      }

      let Ok(checked_range) = text_range(span, start_word..end_offset);
      let section = match checked_range {
        Some(text) => text,
        None => continue,
      };
      let content = section.trim_end_matches(char::is_whitespace);
      let Ok(content_length) = console_core_number_conversion::fitted::<_, u32>(content.len());
      let absolute_start = options.span_range.start.within_limits_add(start_word);
      let end_text = absolute_start.within_limits_add(content_length);

      match ::core::cmp::PartialOrd::partial_cmp(
        &(start_word),
        &(start_word.within_limits_add(content_length)),
      ) {
        Some(::core::cmp::Ordering::Less) => {
          let Ok(()) = self.push_word(
            font_system,
            line,
            attrs_list,
            cached_words,
            WordShaping {
              word_range: absolute_start..end_text,
              level: options.level,
              whitespace: crate::Whitespace::Text,
              shaping: options.shaping,
            },
          );
        }
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
      }

      let blanks = match section.get(content.len()..) {
        Some(remainder) => remainder,
        None => continue,
      };

      for (index, character) in blanks.char_indices() {
        let Ok(offset) = console_core_number_conversion::fitted::<_, u32>(index);
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(character.len_utf8());
        let start = end_text.within_limits_add(offset);
        let Ok(()) = self.push_word(
          font_system,
          line,
          attrs_list,
          cached_words,
          WordShaping {
            word_range: start..start.within_limits_add(length),
            level: options.level,
            whitespace: crate::Whitespace::Blank,
            shaping: options.shaping,
          },
        );
      }

      start_word = end_offset;
    }

    Ok(())
  }

  fn push_word(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    cached_words: &mut Vec<ShapeWord>,
    options: WordShaping,
  ) -> Result<(), console_core_never::Never> {
    let mut word = match cached_words.pop() {
      Some(recycled) => recycled,
      None => {
        let Ok(empty) = ShapeWord::empty();
        empty
      }
    };
    let Ok(()) = word.build(font_system, line, attrs_list, options);
    self.words.push(word);
    Ok(())
  }

  fn build_decorations(
    &mut self,
    font_system: &mut FontSystem,
    attrs_list: &AttrsList,
    span_range: Range<u32>,
    cached_words: Vec<ShapeWord>,
  ) -> Result<(), console_core_never::Never> {
    self.decoration_spans.clear();
    font_system.shape_buffer.words = cached_words;
    let Ok(default_attrs) = attrs_list.defaults();
    let Ok(default_decoration) = default_attrs.text_decoration.has_decoration();
    let decorated = match default_decoration {
      crate::Decoration::Decorated => true,
      crate::Decoration::Plain => {
        let Ok(attrs) = attrs_list.spans_iter();
        attrs
          .reject(|(range, _)| range.start.max(span_range.start) >= range.end.min(span_range.end))
          .any(|(_, owned)| {
            let Ok(span_attrs) = owned.as_attrs();
            let Ok(decoration) = span_attrs.text_decoration.has_decoration();
            decoration == crate::Decoration::Decorated
          })
      }
    };

    match crate::Presence::from(decorated) {
      crate::Presence::Present => {}
      crate::Presence::Absent => return Ok(()),
    }

    let glyph = match self.words.iter().find_map(|word| word.glyphs.first()) {
      Some(primary) => primary,
      None => return Ok(()),
    };
    let Ok(font) = font_system.get_font(glyph.font_id, glyph.font_weight);
    let primary_font = match font {
      Some(present) => present,
      None => return Ok(()),
    };
    let Ok((underline_metrics, strikethrough_metrics, ascent)) =
      decoration_metrics(&primary_font);
    let basis = GlyphDecorationData {
      text_decoration: default_attrs.text_decoration,
      underline_metrics,
      strikethrough_metrics,
      ascent,
    };
    self.build_basis(attrs_list, span_range, basis)
  }

  fn build_basis(
    &mut self,
    attrs_list: &AttrsList,
    span_range: Range<u32>,
    basis: GlyphDecorationData,
  ) -> Result<(), console_core_never::Never> {
    let mut covered_end = span_range.start;
    let Ok(spans) = attrs_list.spans_iter();

    for (range, owned) in spans {
      let start = range.start.max(span_range.start);
      let end = range.end.min(span_range.end);

      match ::core::cmp::PartialOrd::partial_cmp(&(start), &(end)) {
        Some(::core::cmp::Ordering::Less) => {}
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => continue,
      }

      let Ok(()) = self.push_decoration(covered_end..start, basis.clone());
      let Ok(span_attrs) = owned.as_attrs();
      let Ok(()) = self.push_decoration(
        start..end,
        GlyphDecorationData {
          text_decoration: span_attrs.text_decoration,
          ..basis.clone()
        },
      );
      covered_end = end;
    }

    self.push_decoration(covered_end..span_range.end, basis)
  }

  fn push_decoration(
    &mut self,
    range: Range<u32>,
    data: GlyphDecorationData,
  ) -> Result<(), console_core_never::Never> {
    let Ok(decoration) = data.text_decoration.has_decoration();

    match (range.is_empty(), decoration) {
      (false, crate::Decoration::Decorated) => self.decoration_spans.push((range, data)),
      _ => {}
    }

    Ok(())
  }
}

#[derive(Clone, Debug)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "Paragraph direction is independent of optional metrics overrides and the cached ellipsis span; either direction supports every cache and metrics combination."
  )
)]
pub struct ShapeLine {
  pub direction: crate::TextDirection,
  pub spans: Vec<ShapeSpan>,
  pub metrics_opt: Option<Metrics>,
  ellipsis_span: Option<ShapeSpan>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct WordGlyphPos {
  word: u32,
  glyph: u32,
}

impl WordGlyphPos {
  const ZERO: Self = Self { word: 0, glyph: 0 };

  fn new(word: u32, glyph: crate::GlyphIndex) -> Result<Self, console_core_never::Never> {
    let crate::GlyphIndex(glyph_2) = glyph;

    {
      Ok(Self {
        word,
        glyph: glyph_2,
      })
    }
  }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct SpanWordGlyphPos {
  span: u32,
  word: u32,
  glyph: u32,
}

impl SpanWordGlyphPos {
  const ZERO: Self = Self {
    span: 0,
    word: 0,
    glyph: 0,
  };

  fn word_glyph_pos(&self) -> Result<WordGlyphPos, console_core_never::Never> {
    {
      Ok(WordGlyphPos {
        word: self.word,
        glyph: self.glyph,
      })
    }
  }

  fn with_wordglyph(
    span: u32,
    wordglyph: WordGlyphPos,
  ) -> Result<Self, console_core_never::Never> {
    {
      Ok(Self {
        span,
        word: wordglyph.word,
        glyph: wordglyph.glyph,
      })
    }
  }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum LayoutDirection {
  Forward,
  Backward,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct VlRange {
  span: u32,
  start: WordGlyphPos,
  end: WordGlyphPos,
  level: console_core_text_direction::Level,
}

impl Default for VlRange {
  fn default() -> Self {
    Self {
      span: Default::default(),
      start: Default::default(),
      end: Default::default(),
      level: console_core_text_direction::Level::LEFT_TO_RIGHT,
    }
  }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
enum Elision {
  #[default]
  Full,
  Pending,
  Known((u32, u32)),
}

#[derive(Default, Debug)]
struct VisualLine {
  ranges: Vec<VlRange>,
  spaces: u32,
  w: crate::LineWidth,
  elision: Elision,
}

impl VisualLine {
  fn clear(&mut self) -> Result<(), console_core_never::Never> {
    {
      self.ranges.clear();
      self.spaces = 0;
      self.w = crate::LineWidth(0.);
      self.elision = Elision::Full;

      Ok(())
    }
  }
}

impl Default for ShapeLine {
  fn default() -> Self {
    let Ok(line) = Self::empty();

    line
  }
}

impl ShapeLine {
  pub(crate) fn empty() -> Result<Self, console_core_never::Never> {
    {
      Ok(Self {
        direction: crate::TextDirection::LeftToRight,
        spans: Vec::default(),
        metrics_opt: None,
        ellipsis_span: None,
      })
    }
  }

  pub fn new(
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    shaping: Shaping,
    tab_width: u16,
  ) -> Result<Self, console_core_never::Never> {
    {
      let Ok(mut empty) = Self::empty();

      match empty.build(font_system, line, attrs_list, shaping, tab_width) {
        Ok(value) => value,
      };

      Ok(empty)
    }
  }

  pub fn build(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    shaping: Shaping,
    tab_width: u16,
  ) -> Result<(), console_core_never::Never> {
    self.ellipsis_span = None;
    let mut cached_spans = mem::take(&mut font_system.shape_buffer.spans);
    cached_spans.clear();
    cached_spans.extend(self.spans.drain(..).rev());
    let Ok(bidi) = console_core_text_direction::BidiInfo::new(line, None);
    let Ok(paragraphs) = bidi.paragraphs();
    let direction = match paragraphs.first() {
      Some(paragraph) => {
        let Ok(paragraph_direction) = paragraph.level.direction();
        crate::TextDirection::from(paragraph_direction)
      }
      None => crate::TextDirection::LeftToRight,
    };

    console_core_logging::trace!(
      "Line {}: '{}'",
      match direction {
        crate::TextDirection::RightToLeft => "RTL",
        crate::TextDirection::LeftToRight => "LTR",
      },
      line
    );

    for para_info in paragraphs {
      let Ok(paragraph) = console_core_text_direction::Paragraph::new(&bidi, para_info);
      let Ok(()) = self.append_paragraph(
        font_system,
        line,
        attrs_list,
        &mut cached_spans,
        &paragraph,
        shaping,
      );
    }

    let Ok(()) = self.expand_tabs(line, tab_width);
    let Ok(defaults) = attrs_list.defaults();
    self.direction = direction;
    self.metrics_opt = defaults.metrics_opt.map(Into::into);
    let Ok(ellipsis) = Self::ellipsis_for_line(font_system, attrs_list, shaping, direction);
    self.ellipsis_span = Some(ellipsis);
    font_system.shape_buffer.spans = cached_spans;

    Ok(())
  }

  fn append_paragraph(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    cached_spans: &mut Vec<ShapeSpan>,
    paragraph: &console_core_text_direction::Paragraph<'_, '_>,
    shaping: Shaping,
  ) -> Result<(), console_core_never::Never> {
    let Ok((_, info)) = paragraph.details();
    let Ok(direction) = info.level.direction();
    let line_direction = crate::TextDirection::from(direction);
    let Ok(levels) = Self::adjust_levels(paragraph);
    let range = info.range.clone();
    let Ok(first) = console_core_number_conversion::index(range.start);
    let Ok(last) = console_core_number_conversion::index(range.end);
    let paragraph_levels = match levels.get(first..last) {
      Some(present) => present,
      None => return Ok(()),
    };
    let mut changes = paragraph_levels.iter().copied().enumerate();
    let mut level = match changes.next() {
      Some((_, first_2)) => first_2,
      None => return Ok(()),
    };
    let base = range.start;
    let end = range.end;
    let mut start = base;

    for (offset, next_level) in changes {
      match Equality::from(level == next_level) {
        Equality::Unequal => {}
        Equality::Equal => continue,
      }

      let Ok(position) = console_core_number_conversion::fitted::<_, u32>(offset);
      let boundary = base.within_limits_add(position);
      let Ok(()) = self.push_span(
        font_system,
        line,
        attrs_list,
        cached_spans,
        SpanShaping {
          span_range: start..boundary,
          line_direction,
          level,
          shaping,
        },
      );
      start = boundary;
      level = next_level;
    }

    self.push_span(
      font_system,
      line,
      attrs_list,
      cached_spans,
      SpanShaping {
        span_range: start..end,
        line_direction,
        level,
        shaping,
      },
    )
  }

  fn push_span(
    &mut self,
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    cached_spans: &mut Vec<ShapeSpan>,
    options: SpanShaping,
  ) -> Result<(), console_core_never::Never> {
    let mut span = match cached_spans.pop() {
      Some(recycled) => recycled,
      None => {
        let Ok(empty) = ShapeSpan::empty();
        empty
      }
    };
    let Ok(()) = span.build(font_system, line, attrs_list, options);
    self.spans.push(span);
    Ok(())
  }

  fn expand_tabs(&mut self, line: &str, tab_width: u16) -> Result<(), console_core_never::Never> {
    let mut x = 0.0;
    let glyphs = self
      .spans
      .iter_mut()
      .flat_map(|span| &mut span.words)
      .flat_map(|word| &mut word.glyphs);

    for glyph in glyphs {
      let Ok(cluster) = text_range(line, glyph.start..glyph.end);

      match cluster {
        Some("\t") => {
          let step = f32::from(tab_width) * glyph.x_advance;
          let next_stop = ((x / step).floor() + 1.0) * step;
          glyph.x_advance = next_stop - x;
        }
        Some(_) | None => {}
      }

      x += glyph.x_advance;
    }

    Ok(())
  }

  fn ellipsis_for_line(
    font_system: &mut FontSystem,
    attrs_list: &AttrsList,
    shaping: Shaping,
    direction: crate::TextDirection,
  ) -> Result<ShapeSpan, console_core_never::Never> {
    let Ok(attrs) = attrs_list.get_span(0);
    let Ok(mut glyphs) = shape_ellipsis(font_system, &attrs, shaping, direction);
    let level = match direction {
      crate::TextDirection::RightToLeft => {
        glyphs.reverse();
        console_core_text_direction::Level::RIGHT_TO_LEFT
      }
      crate::TextDirection::LeftToRight => console_core_text_direction::Level::LEFT_TO_RIGHT,
    };

    Ok(ShapeSpan {
      level,
      words: vec![ShapeWord {
        whitespace: crate::Whitespace::Text,
        glyphs,
      }],
      decoration_spans: Vec::new(),
    })
  }

  fn adjust_levels(
    para: &console_core_text_direction::Paragraph,
  ) -> Result<Vec<console_core_text_direction::Level>, console_core_never::Never> {
    use console_core_text_direction::BidiClass::{
      AL, AN, B, BN, CS, EN, ES, ET, FSI, L, LRE, LRI, LRO, NSM, ON, PDF, PDI, R, RLE, RLI, RLO,
      S, WS,
    };
    let Ok((info, paragraph)) = para.details();
    let Ok(text) = info.text();
    let Ok(embedding) = info.levels();
    let Ok(line_classes) = info.original_classes();
    let mut levels = embedding.to_vec();
    let line_levels = levels.as_mut_slice();

    let mut reset_from: Option<u32> = Some(0);

    'text_walk_16: for (i, c) in text.char_indices() {
      let class = match line_classes.get(i) {
        Some(value) => value,
        None => continue 'text_walk_16,
      };
      let Ok(position) = console_core_number_conversion::fitted::<_, u32>(i);

      match *class {
        RLE | LRE | RLO | LRO | PDF | BN => {}

        B | S => {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(c.len_utf8());
          let Ok(from) = Self::adjust_levels_for_char_indices(&mut reset_from, position);
          let Ok(start) = console_core_number_conversion::index(from);
          let Ok(end) = console_core_number_conversion::index(position.within_limits_add(length));

          match line_levels.get_mut(start..end) {
            Some(affected) => affected.fill(paragraph.level),
            None => {}
          }
        }

        WS | FSI | LRI | RLI | PDI => {
          let _start = reset_from.get_or_insert(position);
        }
        L | R | AL | EN | ES | ET | AN | CS | NSM | ON => {
          reset_from = None;
        }
      }
    }

    match reset_from {
      Some(from) => {
        for level in &mut (*(match (line_levels).get_mut(
          ({
            let Ok(position) = console_core_number_conversion::index(from);
            position
          })..,
        ) {
          Some(value) => value,
          None => return Ok(Vec::new()),
        })) {
          *level = paragraph.level;
        }
      }
      None => {}
    }

    Ok(levels)
  }

  fn adjust_levels_for_char_indices(
    reset_from: &mut Option<u32>,
    position: u32,
  ) -> Result<u32, console_core_never::Never> {
    Ok(match reset_from.take() {
      Some(whitespace) => whitespace,
      None => position,
    })
  }

  fn reorder(&self, ranges: &[VlRange]) -> Result<Vec<Range<u32>>, console_core_never::Never> {
    let levels: Vec<_> = ranges.iter().map(|range| range.level).collect();
    let Ok(order) = console_core_text_direction::BidiInfo::reorder_visual(&levels);

    Ok(
      order
        .into_iter()
        .map(|start| start..start.within_limits_add(1))
        .collect(),
    )
  }

  pub fn layout(
    &self,
    size: impl Into<crate::FontSize>,
    width_opt: Option<f32>,
    wrap: Wrap,
    align: Option<Align>,
    match_mono_width: Option<f32>,
    hinting: Hinting,
  ) -> Result<Vec<LayoutLine>, console_core_never::Never> {
    let crate::FontSize(font_size) = Into::<crate::FontSize>::into(size);

    {
      let mut lines = Vec::with_capacity(1);
      let mut scratch = ShapeBuffer::default();

      match self.layout_to_buffer(
        &mut scratch,
        BufferLayout {
          font_size,
          width_opt,
          wrap,
          ellipsize: Ellipsize::None,
          align,
          match_mono_width,
          hinting,
        },
        &mut lines,
      ) {
        Ok(value) => value,
      };

      Ok(lines)
    }
  }

  fn get_glyph_start_end(
    word: &ShapeWord,
    start: SpanWordGlyphPos,
    span_index: u32,
    word_idx: crate::WordIndex,
    _direction: LayoutDirection,
    congruence: crate::RunAlignment,
  ) -> Result<(u32, u32), console_core_never::Never> {
    let crate::WordIndex(word_idx_2) = word_idx;

    {
      match Equality::from((span_index, word_idx_2) == (start.span, start.word)) {
        Equality::Unequal => {
          return Ok((
            0,
            (match console_core_number_conversion::fitted::<_, u32>(word.glyphs.len()) {
              Ok(value) => value,
            }),
          ));
        }
        Equality::Equal => {}
      }

      let (start_glyph_pos, end_glyph_pos) = match congruence {
        crate::RunAlignment::Congruent => {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(word.glyphs.len());

          (start.glyph, length)
        }
        crate::RunAlignment::Incongruent => (0, start.glyph),
      };
      Ok((start_glyph_pos, end_glyph_pos))
    }
  }

  fn fit_glyphs(
    word: &ShapeWord,
    options: GlyphFitting,
  ) -> Result<(u32, f32), console_core_never::Never> {
    let Ok((start, end)) = Self::get_glyph_start_end(
      word,
      options.start,
      options.span_index,
      options.word_idx,
      options.direction,
      options.congruence,
    );

    match options.traversal {
      crate::SearchDirection::Forward => {
        Self::fit_glyph_range(word, &options, start..end, crate::GlyphIndex(start))
      }
      crate::SearchDirection::Backward => {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(word.glyphs.len());
        Self::fit_glyph_range(
          word,
          &options,
          (start..end).rev(),
          crate::GlyphIndex(length),
        )
      }
    }
  }

  fn fit_glyph_range(
    word: &ShapeWord,
    options: &GlyphFitting,
    indices: impl Iterator<Item = u32>,
    crate::GlyphIndex(mut boundary): crate::GlyphIndex,
  ) -> Result<(u32, f32), console_core_never::Never> {
    let mut width = 0.0;

    'glyphs: for glyph_index in indices {
      let Ok(index) = console_core_number_conversion::index(glyph_index);
      let glyph = match word.glyphs.get(index) {
        Some(present) => present,
        None => continue 'glyphs,
      };
      let Ok(advance) = glyph.width(options.font_size);

      match ::core::cmp::PartialOrd::partial_cmp(
        &(options.currently_used_width.0 + width + advance),
        &(options.total_available_width.0),
      ) {
        Some(::core::cmp::Ordering::Greater) => break 'glyphs,
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
      }

      width += advance;
      let Ok(()) = Self::fit_glyph_range_for_glyph_index(options, &mut boundary, glyph_index);
    }

    Ok((boundary, width))
  }

  fn fit_glyph_range_for_glyph_index(
    options: &GlyphFitting,
    boundary: &mut u32,
    glyph_index: u32,
  ) -> Result<(), console_core_never::Never> {
    *boundary = match options.traversal {
      crate::SearchDirection::Forward => glyph_index.within_limits_add(1),
      crate::SearchDirection::Backward => glyph_index,
    };
    Ok(())
  }

  fn add_to_visual_line(
    &self,
    vl: &mut VisualLine,
    span_index: u32,
    start: WordGlyphPos,
    end: WordGlyphPos,
    width: impl Into<crate::UsedWidth>,
    number_of_blanks: crate::BlankCount,
  ) -> Result<(), console_core_never::Never> {
    let crate::UsedWidth(added_width) = Into::<crate::UsedWidth>::into(width);
    let crate::BlankCount(number_of_blanks_2) = number_of_blanks;

    {
      match Equality::from(end == start) {
        Equality::Equal => {
          return Ok(());
        }
        Equality::Unequal => {}
      }

      vl.ranges.push(VlRange {
        span: span_index,
        start,
        end,
        level:
          ((match (self.spans).get(match console_core_number_conversion::index(span_index) {
            Ok(position) => position,
          }) {
            Some(value) => value,
            None => return Ok(()),
          })
          .level),
      });
      vl.w.0 += added_width;
      vl.spaces = (vl.spaces).within_limits_add(number_of_blanks_2);

      Ok(())
    }
  }

  fn remaining_content_exceeds(
    spans: &[ShapeSpan],
    options: RemainingContent,
  ) -> Result<crate::Overflow, console_core_never::Never> {
    let RemainingContent {
      font_size: crate::FontSize(font_size),
      span_index,
      word_idx,
      word_count,
      starting_word_index,
      direction,
      congruence,
      start_span,
      span_count,
      threshold,
    } = options;

    let crate::WordIndex(word_idx_2) = word_idx;

    let crate::WordCount(word_count_2) = word_count;

    let crate::FirstWordIndex(starting_word_index_2) = starting_word_index;

    let crate::FirstSpanIndex(start_span_2) = start_span;

    let crate::SpanCount(span_count_2) = span_count;

    let crate::WidthThreshold(threshold_2) = threshold;

    let congruent = congruence == crate::RunAlignment::Congruent;

    {
      let mut acc: f32 = 0.0;

      let word_range: Range<u32> = match (direction, congruent) {
        (LayoutDirection::Forward, true) => u32::within_limits_add(word_idx_2, 1)..word_count_2,
        (LayoutDirection::Forward, false) => 0..word_idx_2,
        (LayoutDirection::Backward, true) => starting_word_index_2..word_idx_2,
        (LayoutDirection::Backward, false) => u32::within_limits_add(word_idx_2, 1)..word_count_2,
      };

      let Ok(current_span_index) = console_core_number_conversion::index(span_index);
      let current_words: &[ShapeWord] = spans
        .get(current_span_index)
        .map_or(&[], |span| span.words.as_slice());

      for wi in word_range {
        let Ok(index) = console_core_number_conversion::index(wi);
        let word = match current_words.get(index) {
          Some(present) => present,
          None => continue,
        };
        let Ok(width) = word.width(font_size);
        acc += width;

        match ::core::cmp::PartialOrd::partial_cmp(&(acc), &(threshold_2)) {
          Some(::core::cmp::Ordering::Greater) => {
            return Ok(crate::Overflow::Exceeds);
          }
          Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
        }
      }

      let span_range: Range<u32> = match direction {
        LayoutDirection::Forward => u32::within_limits_add(span_index, 1)..span_count_2,
        LayoutDirection::Backward => start_span_2..span_index,
      };

      'text_walk_22: for si in span_range {
        for w in &((match (spans).get({
          let Ok(position) = console_core_number_conversion::index(si);
          position
        }) {
          Some(value) => value,
          None => continue 'text_walk_22,
        })
        .words)
        {
          acc += {
            let Ok(value) = w.width(font_size);
            value
          };

          match ::core::cmp::PartialOrd::partial_cmp(&(acc), &(threshold_2)) {
            Some(::core::cmp::Ordering::Greater) => {
              return Ok(crate::Overflow::Exceeds);
            }
            Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
          }
        }
      }

      Ok(crate::Overflow::Within)
    }
  }

  fn layout_spans(
    &self,
    line: &mut VisualLine,
    options: SpanLayout,
    spans: &[ShapeSpan],
  ) -> Result<(), console_core_never::Never> {
    let Ok(span_count) = console_core_number_conversion::fitted::<_, u32>(spans.len());
    let start = options
      .start_opt
      .map_or(SpanWordGlyphPos::ZERO, |position| position);
    let first = start.span.min(span_count);
    let Ok(skip) = console_core_number_conversion::index(first);
    let order = (first..span_count).zip(spans.iter().skip(skip));
    let scan = EllipsisScan {
      options,
      start,
      spans,
      span_count,
    };

    match scan.options.direction {
      LayoutDirection::Forward => {
        let Ok(()) = self.fill_visual_line(line, &scan, order);
      }
      LayoutDirection::Backward => {
        let Ok(()) = self.fill_visual_line(line, &scan, order.rev());
        line.ranges.reverse();
      }
    }

    Ok(())
  }

  fn fill_visual_line<'a>(
    &self,
    line: &mut VisualLine,
    scan: &EllipsisScan<'_>,
    spans: impl Iterator<Item = (u32, &'a ShapeSpan)>,
  ) -> Result<(), console_core_never::Never> {
    let mut total_width = crate::UsedWidth(0.0);

    for (index, span) in spans {
      let Ok(direction) = span.level.direction();
      let congruence = match Equality::from(
        scan.options.text_direction == crate::TextDirection::from(direction),
      ) {
        Equality::Equal => crate::RunAlignment::Congruent,
        Equality::Unequal => crate::RunAlignment::Incongruent,
      };
      let traversal = match (scan.options.direction, congruence) {
        (LayoutDirection::Forward, crate::RunAlignment::Congruent)
        | (LayoutDirection::Backward, crate::RunAlignment::Incongruent) => {
          crate::SearchDirection::Forward
        }
        (LayoutDirection::Forward, crate::RunAlignment::Incongruent)
        | (LayoutDirection::Backward, crate::RunAlignment::Congruent) => {
          crate::SearchDirection::Backward
        }
      };
      let Ok(count) = console_core_number_conversion::fitted::<_, u32>(span.words.len());
      let Ok(word_end) = WordGlyphPos::new(count, crate::GlyphIndex(0));
      let active = EllipsisSpan {
        index,
        words: &span.words,
        count: crate::WordCount(count),
        congruence,
        traversal,
        start: scan
          .options
          .start_opt
          .reject(|position| position.span != index),
        end: word_end,
      };
      let Ok(progress) = self.fill_span(line, scan, &active, &mut total_width);

      match progress {
        SpanProgress::Complete => return Ok(()),
        SpanProgress::Continue => {}
      }
    }

    Ok(())
  }

  fn fill_span(
    &self,
    line: &mut VisualLine,
    scan: &EllipsisScan<'_>,
    span: &EllipsisSpan<'_>,
    total_width: &mut crate::UsedWidth,
  ) -> Result<SpanProgress, console_core_never::Never> {
    let mut width = crate::UsedWidth(0.0);
    let mut blanks = crate::BlankCount(0);
    let Ok(indices) = Self::span_word_indices(
      scan.options.direction,
      span.congruence,
      span.start,
      span.count,
    );

    for index in indices {
      let Ok(offset) = console_core_number_conversion::index(index);
      let word = match span.words.get(offset) {
        Some(shaped) => shaped,
        None => continue,
      };
      let position = SpanWordGlyphPos {
        span: span.index,
        word: index,
        glyph: 0,
      };
      let Ok(word_width) =
        self.span_word_width(word, &scan.options, position, scan.start, span.congruence);
      let used_width = crate::UsedWidth(total_width.0 + width.0);
      let Ok(overflow) = self.ellipsis_overflow(
        scan,
        span,
        crate::WordIndex(index),
        crate::UsedWidth(used_width.0 + word_width),
      );

      match overflow {
        crate::Overflow::Exceeds => {
          let limit = scan
            .options
            .width_opt
            .map_or(f32::INFINITY, |maximum| maximum);
          let fitting = GlyphFitting {
            font_size: scan.options.font_size,
            start: scan.start,
            span_index: span.index,
            word_idx: crate::WordIndex(index),
            direction: scan.options.direction,
            congruence: span.congruence,
            currently_used_width: used_width,
            total_available_width: crate::AvailableWidth(
              (limit - scan.options.ellipsis_w.0).max(0.0),
            ),
            traversal: span.traversal,
          };
          let Ok(()) = self.append_fitted_span(line, word, span, fitting, width, blanks);
          return Ok(SpanProgress::Complete);
        }
        crate::Overflow::Within => {}
      }

      width.0 += word_width;
      blanks.0 = blanks
        .0
        .within_limits_add(u32::from(word.whitespace == crate::Whitespace::Blank));

      let at_start =
        Equality::from((position.span, position.word) == (scan.start.span, scan.start.word));

      match (scan.options.direction, at_start) {
        (LayoutDirection::Backward, Equality::Equal) => {
          let Ok(start) = scan.start.word_glyph_pos();
          let Ok((first, end)) = Self::fill_span_for_backward(span, start);
          let Ok(()) = self.add_to_visual_line(line, span.index, first, end, width, blanks);
          return Ok(SpanProgress::Complete);
        }
        _ => {}
      }
    }

    total_width.0 += width.0;
    let Ok((first, end)) = Self::fill_span_word_glyph_pos(scan, span);
    let Ok(()) = self.add_to_visual_line(line, span.index, first, end, width, blanks);
    Ok(SpanProgress::Continue)
  }

  fn fill_span_for_backward(
    span: &EllipsisSpan<'_>,
    start: WordGlyphPos,
  ) -> Result<(WordGlyphPos, WordGlyphPos), console_core_never::Never> {
    Ok(match span.traversal {
      crate::SearchDirection::Forward => (WordGlyphPos::ZERO, start),
      crate::SearchDirection::Backward => (start, span.end),
    })
  }

  fn fill_span_word_glyph_pos(
    scan: &EllipsisScan<'_>,
    span: &EllipsisSpan<'_>,
  ) -> Result<(WordGlyphPos, WordGlyphPos), console_core_never::Never> {
    let Ok(word_start) = scan.start.word_glyph_pos();
    Ok(match (span.index == scan.start.span, span.congruence) {
      (true, crate::RunAlignment::Congruent) => (word_start, span.end),
      (true, crate::RunAlignment::Incongruent) => (WordGlyphPos::ZERO, word_start),
      (false, crate::RunAlignment::Congruent | crate::RunAlignment::Incongruent) => {
        (WordGlyphPos::ZERO, span.end)
      }
    })
  }

  fn ellipsis_overflow(
    &self,
    scan: &EllipsisScan<'_>,
    span: &EllipsisSpan<'_>,
    word: crate::WordIndex,
    width: crate::UsedWidth,
  ) -> Result<crate::Overflow, console_core_never::Never> {
    let limit = match scan
      .options
      .width_opt
      .reject(|maximum| !maximum.is_finite())
    {
      Some(maximum) => maximum,
      None => return Ok(crate::Overflow::Within),
    };

    match scan.options.ellipsize {
      Ellipsize::Start(_) | Ellipsize::End(_) => {}
      Ellipsize::None | Ellipsize::Middle(_) => return Ok(crate::Overflow::Within),
    }

    match ::core::cmp::PartialOrd::partial_cmp(&(width.0), &(limit)) {
      Some(::core::cmp::Ordering::Greater) => return Ok(crate::Overflow::Exceeds),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    let Ok(remaining) = Self::remaining_content_exceeds(
      scan.spans,
      RemainingContent {
        font_size: scan.options.font_size,
        span_index: span.index,
        word_idx: word,
        word_count: span.count,
        starting_word_index: crate::FirstWordIndex(
          span.start.map_or(0, |position| position.word),
        ),
        direction: scan.options.direction,
        congruence: span.congruence,
        start_span: crate::FirstSpanIndex(scan.start.span),
        span_count: crate::SpanCount(scan.span_count),
        threshold: crate::WidthThreshold(scan.options.ellipsis_w.0),
      },
    );

    Ok(
      match (
        remaining,
        (width.0 + scan.options.ellipsis_w.0).partial_cmp(&limit),
      ) {
        (crate::Overflow::Exceeds, Some(Ordering::Greater)) => crate::Overflow::Exceeds,
        _ => crate::Overflow::Within,
      },
    )
  }

  fn append_fitted_span(
    &self,
    line: &mut VisualLine,
    word: &ShapeWord,
    span: &EllipsisSpan<'_>,
    fitting: GlyphFitting,
    width: crate::UsedWidth,
    blanks: crate::BlankCount,
  ) -> Result<(), console_core_never::Never> {
    let start = fitting.start;
    let word_index = fitting.word_idx;
    let Ok((glyph_end, glyph_width)) = Self::fit_glyphs(word, fitting);
    let Ok(edge) = WordGlyphPos::new(word_index.0, crate::GlyphIndex(glyph_end));
    let Ok(word_start) = start.word_glyph_pos();
    let (first, end) = match (span.traversal, span.index == start.span, span.congruence) {
      (crate::SearchDirection::Forward, true, crate::RunAlignment::Congruent) => {
        (word_start, edge)
      }
      (crate::SearchDirection::Forward, true, crate::RunAlignment::Incongruent)
      | (
        crate::SearchDirection::Forward,
        false,
        crate::RunAlignment::Congruent | crate::RunAlignment::Incongruent,
      ) => (WordGlyphPos::ZERO, edge),
      (crate::SearchDirection::Backward, true, crate::RunAlignment::Incongruent) => {
        (edge, word_start)
      }
      (crate::SearchDirection::Backward, true, crate::RunAlignment::Congruent)
      | (
        crate::SearchDirection::Backward,
        false,
        crate::RunAlignment::Congruent | crate::RunAlignment::Incongruent,
      ) => (edge, span.end),
    };
    let Ok(()) = self.add_to_visual_line(
      line,
      span.index,
      first,
      end,
      crate::UsedWidth(width.0 + glyph_width),
      blanks,
    );
    line.elision = Elision::Pending;
    Ok(())
  }

  fn span_word_indices(
    direction: LayoutDirection,
    congruence: crate::RunAlignment,
    start: Option<SpanWordGlyphPos>,
    crate::WordCount(count): crate::WordCount,
  ) -> Result<Vec<u32>, console_core_never::Never> {
    let indices = match (direction, congruence) {
      (LayoutDirection::Forward, crate::RunAlignment::Congruent) => {
        (start.map_or(0, |position| position.word)..count).collect()
      }
      (LayoutDirection::Forward, crate::RunAlignment::Incongruent) => (0..start
        .map_or(count, |position| position.word))
        .rev()
        .collect(),
      (LayoutDirection::Backward, crate::RunAlignment::Congruent) => {
        (start.map_or(0, |position| position.word)..count)
          .rev()
          .collect()
      }
      (LayoutDirection::Backward, crate::RunAlignment::Incongruent) => {
        (0..start.map_or(count, |position| {
          position
            .word
            .within_limits_add(u32::from(position.glyph > 0))
        }))
          .collect()
      }
    };
    Ok(indices)
  }

  fn span_word_width(
    &self,
    word: &ShapeWord,
    options: &SpanLayout,
    position: SpanWordGlyphPos,
    start: SpanWordGlyphPos,
    congruence: crate::RunAlignment,
  ) -> Result<f32, console_core_never::Never> {
    match Equality::from((position.span, position.word) == (start.span, start.word)) {
      Equality::Equal => {}
      Equality::Unequal => return word.width(options.font_size),
    }

    let Ok((start_glyph, end_glyph)) = Self::get_glyph_start_end(
      word,
      start,
      position.span,
      crate::WordIndex(position.word),
      options.direction,
      congruence,
    );
    let Ok(first) = console_core_number_conversion::index(start_glyph);
    let Ok(last) = console_core_number_conversion::index(end_glyph);
    let mut width = 0.0;

    for glyph in word.glyphs.iter().take(last).skip(first) {
      let Ok(advance) = glyph.width(options.font_size);
      width += advance;
    }

    Ok(width)
  }

  fn layout_middle(
    &self,
    current_visual_line: &mut VisualLine,
    options: MiddleLayout,
    spans: &[ShapeSpan],
  ) -> Result<(), console_core_never::Never> {
    let MiddleLayout {
      font_size: crate::FontSize(font_size),
      start_opt,
      text_direction,
      width,
      ellipsize,
      ellipsis_w,
    } = options;

    let crate::LineWidth(width_2) = width;

    let crate::EllipsisWidth(ellipsis_w_2) = ellipsis_w;

    let rtl = text_direction == crate::TextDirection::RightToLeft;

    {
      match ellipsize {
        Ellipsize::Middle(_) => {}
        Ellipsize::None | Ellipsize::Start(_) | Ellipsize::End(_) => return Ok(()),
      }

      {
        let mut test_line = VisualLine::default();

        let Ok(_) = self.layout_spans(
          &mut test_line,
          SpanLayout {
            font_size: crate::FontSize(font_size),
            start_opt,
            text_direction: crate::TextDirection::from(rtl),
            width_opt: Some(width_2),
            ellipsize: Ellipsize::End(EllipsizeHeightLimit::Lines(1)),
            ellipsis_w: crate::EllipsisWidth(ellipsis_w_2),
            direction: LayoutDirection::Forward,
          },
          spans,
        );

        match (&test_line.elision, test_line.w.0.partial_cmp(&width_2)) {
          (Elision::Full, Some(Ordering::Less | Ordering::Equal)) => {
            *current_visual_line = test_line;
            return Ok(());
          }
          _ => {}
        }
      }

      let mut starting_line = VisualLine::default();

      let Ok(_) = self.layout_spans(
        &mut starting_line,
        SpanLayout {
          font_size: crate::FontSize(font_size),
          start_opt,
          text_direction: crate::TextDirection::from(rtl),
          width_opt: Some(width_2 / 2.0),
          ellipsize: Ellipsize::End(EllipsizeHeightLimit::Lines(1)),
          ellipsis_w: crate::EllipsisWidth(0.),
          direction: LayoutDirection::Forward,
        },
        spans,
      );

      let forward_pass_overflowed = starting_line.elision != Elision::Full;
      let end_range_opt = starting_line.ranges.last();

      match (
        end_range_opt,
        forward_pass_overflowed,
        width_2 > ellipsis_w_2,
      ) {
        (Some(range), true, _) => {
          let congruent = rtl
            == ((match (self.spans).get({
              let Ok(position) = console_core_number_conversion::index(range.span);
              position
            }) {
              Some(value) => value,
              None => return Ok(()),
            })
            .level
            .direction()
              == Ok(console_core_text_direction::Direction::RightToLeft));

          let mut ending_line = VisualLine::default();
          let start = match Equality::from(congruent) {
            Equality::Equal => SpanWordGlyphPos {
              span: range.span,
              word: range.end.word,
              glyph: range.end.glyph,
            },
            Equality::Unequal => SpanWordGlyphPos {
              span: range.span,
              word: range.start.word,
              glyph: range.start.glyph,
            },
          };

          let Ok(_) = self.layout_spans(
            &mut ending_line,
            SpanLayout {
              font_size: crate::FontSize(font_size),
              start_opt: Some(start),
              text_direction: crate::TextDirection::from(rtl),
              width_opt: Some((width_2 - starting_line.w.0 - ellipsis_w_2).max(0.0)),
              ellipsize: Ellipsize::Start(EllipsizeHeightLimit::Lines(1)),
              ellipsis_w: crate::EllipsisWidth(0.),
              direction: LayoutDirection::Backward,
            },
            spans,
          );

          let Ok(ellipsis_level) =
            self.ellipsis_level_between(starting_line.ranges.last(), ending_line.ranges.first());
          starting_line.ranges.push({
            let Ok(value) = self.ellipsis_vlrange(ellipsis_level);
            value
          });
          starting_line.ranges.extend(ending_line.ranges);
          current_visual_line.ranges = starting_line.ranges;
          current_visual_line.elision = Elision::Pending;
          current_visual_line.w.0 = starting_line.w.0 + ending_line.w.0 + ellipsis_w_2;
          current_visual_line.spaces =
            u32::within_limits_add(starting_line.spaces, ending_line.spaces);
        }
        (None, true, true) => {
          let Ok(level) = self.ellipsis_level_between(None, None);
          let Ok(ellipsis) = self.ellipsis_vlrange(level);
          current_visual_line.ranges.push(ellipsis);
          current_visual_line.elision = Elision::Pending;
          current_visual_line.w.0 = ellipsis_w_2;
          current_visual_line.spaces = 0;
        }
        (Some(_), false, _) | (None, false, _) | (None, true, false) => {
          current_visual_line.ranges = starting_line.ranges;
          current_visual_line.w.0 = starting_line.w.0;
          current_visual_line.spaces = starting_line.spaces;
          current_visual_line.elision = Elision::Full;
        }
      };

      Ok(())
    }
  }

  fn get_span_words(&self, span_index: u32) -> Result<&[ShapeWord], console_core_never::Never> {
    {
      Ok(match Equality::from(span_index == ELLIPSIS_SPAN) {
        Equality::Equal => {
          &(match self.ellipsis_span.as_ref() {
            Some(present) => present,
            None => return Ok(&[]),
          })
          .words
        }
        Equality::Unequal => {
          &((match (self.spans).get({
            let Ok(position) = console_core_number_conversion::index(span_index);
            position
          }) {
            Some(value) => value,
            None => return Ok(&[]),
          })
          .words)
        }
      })
    }
  }

  fn byte_range_of_vlrange(
    &self,
    r: &VlRange,
  ) -> Result<Option<(u32, u32)>, console_core_never::Never> {
    {
      match Equality::from(r.span == ELLIPSIS_SPAN) {
        Equality::Equal => return Ok(None),
        Equality::Unequal => {}
      }

      let Ok(words) = self.get_span_words(r.span);
      let mut min_byte = u32::MAX;
      let mut max_byte = 0u32;
      let end_word = u32::within_limits_add(r.end.word, u32::from(r.end.glyph != 0));

      for (i, word) in words
        .iter()
        .enumerate()
        .take({
          let Ok(position) = console_core_number_conversion::index(end_word);
          position
        })
        .skip({
          let Ok(position) = console_core_number_conversion::index(r.start.word);
          position
        })
      {
        let included_glyphs = match (
          i == ({
            let Ok(position) = console_core_number_conversion::index(r.start.word);
            position
          }),
          i == ({
            let Ok(position) = console_core_number_conversion::index(r.end.word);
            position
          }),
        ) {
          (false, false) => match (word.glyphs).get(..) {
            Some(value) => value,
            None => return Ok(None),
          },
          (true, false) => match (word.glyphs).get(
            ({
              let Ok(position) = console_core_number_conversion::index(r.start.glyph);
              position
            })..,
          ) {
            Some(value) => value,
            None => return Ok(None),
          },
          (false, true) => match (word.glyphs).get(
            ..({
              let Ok(position) = console_core_number_conversion::index(r.end.glyph);
              position
            }),
          ) {
            Some(value) => value,
            None => return Ok(None),
          },
          (true, true) => match (word.glyphs).get(
            ({
              let Ok(position) = console_core_number_conversion::index(r.start.glyph);
              position
            })..({
              let Ok(position) = console_core_number_conversion::index(r.end.glyph);
              position
            }),
          ) {
            Some(value) => value,
            None => return Ok(None),
          },
        };

        for glyph in included_glyphs {
          min_byte = min_byte.min(glyph.start);
          max_byte = max_byte.max(glyph.end);
        }
      }

      Ok(
        match ::core::cmp::PartialOrd::partial_cmp(&(min_byte), &(max_byte)) {
          Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
            Some((min_byte, max_byte))
          }
          Some(::core::cmp::Ordering::Greater) | None => None,
        },
      )
    }
  }

  fn compute_elided_byte_range(
    &self,
    visual_line: &VisualLine,
    line_len: u32,
  ) -> Result<Option<(u32, u32)>, console_core_never::Never> {
    {
      match Equality::from(visual_line.elision == Elision::Full) {
        Equality::Equal => {
          return Ok(None);
        }
        Equality::Unequal => {}
      }

      let Ok(ellipsis_idx) = console_core_number_conversion::fitted::<_, u32>(match visual_line
        .ranges
        .iter()
        .position(|r| r.span == ELLIPSIS_SPAN)
      {
        Some(value) => value,
        None => return Ok(None),
      });

      let Ok(before_end) = self.prepare_before_end(visual_line, ellipsis_idx);

      let after_start = match (u32::within_limits_add(
        {
          let Ok(value) = console_core_number_conversion::fitted::<_, u32>(ellipsis_idx);
          value
        },
        1,
      )..({
        let Ok(value) =
          console_core_number_conversion::fitted::<_, u32>(visual_line.ranges.len());
        value
      }))
        .find_map(|i| {
          let Ok(value) = self.byte_range_of_vlrange(
            match (visual_line.ranges).get({
              let Ok(native_position) = console_core_number_conversion::index(i);
              native_position
            }) {
              Some(value) => value,
              None => return None,
            },
          );
          value
        })
        .map(|(start, _)| start)
      {
        Some(present) => present,
        None => line_len,
      };

      Ok(Some((before_end, after_start)))
    }
  }

  fn prepare_before_end(
    &self,
    visual_line: &VisualLine,
    ellipsis_idx: u32,
  ) -> Result<u32, console_core_never::Never> {
    Ok(
      match (0..ellipsis_idx)
        .rev()
        .find_map(|i| {
          let Ok(value) = self.byte_range_of_vlrange(
            match (visual_line.ranges).get({
              let Ok(native_position) = console_core_number_conversion::index(i);
              native_position
            }) {
              Some(value) => value,
              None => return None,
            },
          );
          value
        })
        .map(|(_, end)| end)
      {
        Some(present) => present,
        None => 0,
      },
    )
  }

  fn max_byte_offset(&self) -> Result<u32, console_core_never::Never> {
    {
      Ok(
        match self
          .spans
          .iter()
          .flat_map(|span| span.words.iter())
          .flat_map(|word| word.glyphs.iter())
          .map(|g| g.end)
          .max()
        {
          Some(present) => present,
          None => 0,
        },
      )
    }
  }

  fn ellipsis_w(&self, font_size: crate::FontSize) -> Result<f32, console_core_never::Never> {
    {
      Ok(self.ellipsis_span.as_ref().map_or(0.0, |s| {
        s.words
          .iter()
          .map(|w| match w.width(font_size) {
            Ok(value) => value,
          })
          .sum()
      }))
    }
  }

  fn ellipsis_vlrange(
    &self,
    level: console_core_text_direction::Level,
  ) -> Result<VlRange, console_core_never::Never> {
    {
      Ok(VlRange {
        span: ELLIPSIS_SPAN,
        start: WordGlyphPos::ZERO,
        end: match WordGlyphPos::new(1, crate::GlyphIndex(0)) {
          Ok(value) => value,
        },
        level,
      })
    }
  }

  fn ellipsis_level_between(
    &self,
    before: Option<&VlRange>,
    after: Option<&VlRange>,
  ) -> Result<console_core_text_direction::Level, console_core_never::Never> {
    {
      let fallback = match self.direction {
        crate::TextDirection::RightToLeft => console_core_text_direction::Level::RIGHT_TO_LEFT,
        crate::TextDirection::LeftToRight => console_core_text_direction::Level::LEFT_TO_RIGHT,
      };

      Ok(match (before, after) {
        (Some(a), Some(b)) => match Equality::from(a.level == b.level) {
          Equality::Equal => a.level,
          Equality::Unequal => fallback,
        },
        (Some(a), None) => a.level,
        (None, Some(b)) => b.level,
        (None, None) => fallback,
      })
    }
  }

  fn layout_line(
    &self,
    current_visual_line: &mut VisualLine,
    options: LineLayout,
    spans: &[ShapeSpan],
  ) -> Result<(), console_core_never::Never> {
    let LineLayout {
      font_size: crate::FontSize(font_size),
      start_opt,
      text_direction,
      width_opt,
      ellipsize,
    } = options;

    let Ok(ellipsis_w) = self.ellipsis_w(crate::FontSize(font_size));

    match (ellipsize, width_opt) {
      (Ellipsize::Start(_), Some(_)) => {
        let Ok(_) = self.layout_spans(
          current_visual_line,
          SpanLayout {
            font_size: crate::FontSize(font_size),
            start_opt,
            text_direction,
            width_opt,
            ellipsize,
            ellipsis_w: crate::EllipsisWidth(ellipsis_w),
            direction: LayoutDirection::Backward,
          },
          spans,
        );

        match Equality::from(current_visual_line.elision == Elision::Full) {
          Equality::Unequal => {
            let Ok(level) = self.ellipsis_level_between(None, current_visual_line.ranges.first());
            let Ok(ellipsis_range) = self.ellipsis_vlrange(level);
            current_visual_line.ranges.insert(0, ellipsis_range);
            current_visual_line.w.0 += ellipsis_w;
          }
          Equality::Equal => {}
        }
      }
      (Ellipsize::Middle(_), Some(width)) => {
        let Ok(_) = self.layout_middle(
          current_visual_line,
          MiddleLayout {
            font_size: crate::FontSize(font_size),
            start_opt,
            text_direction,
            width: crate::LineWidth(width),
            ellipsize,
            ellipsis_w: crate::EllipsisWidth(ellipsis_w),
          },
          spans,
        );
      }
      _ => {
        let Ok(_) = self.layout_spans(
          current_visual_line,
          SpanLayout {
            font_size: crate::FontSize(font_size),
            start_opt,
            text_direction,
            width_opt,
            ellipsize,
            ellipsis_w: crate::EllipsisWidth(ellipsis_w),
            direction: LayoutDirection::Forward,
          },
          spans,
        );

        match Equality::from(current_visual_line.elision == Elision::Full) {
          Equality::Unequal => {
            let Ok(level) = self.ellipsis_level_between(current_visual_line.ranges.last(), None);
            let Ok(ellipsis_range) = self.ellipsis_vlrange(level);
            current_visual_line.ranges.push(ellipsis_range);
            current_visual_line.w.0 += ellipsis_w;
          }
          Equality::Equal => {}
        }
      }
    }

    self.layout_line_elision(current_visual_line)
  }

  fn layout_line_elision(
    &self,
    current_visual_line: &mut VisualLine,
  ) -> Result<(), console_core_never::Never> {
    match Equality::from(current_visual_line.elision == Elision::Full) {
      Equality::Unequal => {
        let Ok(line_len) = self.max_byte_offset();
        let Ok(range) = self.compute_elided_byte_range(current_visual_line, line_len);

        current_visual_line.elision =
          range.map_or(Elision::Pending, |range_2| Elision::Known(range_2));
      }
      Equality::Equal => {}
    };

    Ok(())
  }

  fn resolve_alignment(
    &self,
    visual_lines: &[VisualLine],
    width_opt: Option<f32>,
    align: Option<Align>,
  ) -> Result<ResolvedAlignment, console_core_never::Never> {
    let Ok(align_2) = self.resolve_align(align);

    let line_width = match width_opt {
      Some(present) => present,
      None => {
        let mut width: f32 = 0.0;

        for visual_line in visual_lines {
          width = width.max(visual_line.w.0);
        }

        width
      }
    };

    let start_x = match self.direction {
      crate::TextDirection::RightToLeft => line_width,
      crate::TextDirection::LeftToRight => 0.0,
    };

    Ok(ResolvedAlignment {
      align: align_2,
      line_width: crate::LineWidth(line_width),
      start_x: crate::HorizontalPosition(start_x),
    })
  }

  fn resolve_align(&self, align: Option<Align>) -> Result<Align, console_core_never::Never> {
    Ok(match align {
      Some(present) => present,
      None => match self.direction {
        crate::TextDirection::RightToLeft => Align::Right,
        crate::TextDirection::LeftToRight => Align::Left,
      },
    })
  }

  fn place_visual_lines(
    &self,
    visual_lines: &[VisualLine],
    cached_glyph_sets: &mut Vec<Vec<LayoutGlyph>>,
    layout_lines: &mut Vec<LayoutLine>,
    options: GlyphPlacement,
  ) -> Result<(), console_core_never::Never> {
    let Ok(alignment) = self.resolve_alignment(visual_lines, options.width_opt, options.align);
    let Ok(line_count) = console_core_number_conversion::fitted::<_, u32>(visual_lines.len());
    let Ok(last_index) =
      console_core_number_conversion::index(line_count.within_limits_subtract(1));

    for (index, visual_line) in visual_lines.iter().enumerate() {
      match visual_line.ranges.as_slice() {
        [] => continue,
        [_, ..] => {}
      }

      let justification = match (alignment.align, visual_line.spaces, index.cmp(&last_index)) {
        (Align::Justified, 1.., Ordering::Less | Ordering::Greater) => {
          let Ok(spaces) =
            console_core_number_conversion::narrow_f32(f64::from(visual_line.spaces));
          (alignment.line_width.0 - visual_line.w.0) / spaces
        }
        _ => 0.0,
      };
      let glyphs = match cached_glyph_sets.pop() {
        Some(recycled) => recycled,
        None => Vec::with_capacity(1),
      };
      let Ok(line) = self.place_visual_line(
        visual_line,
        glyphs,
        &alignment,
        &options,
        crate::UsedWidth(justification),
      );
      layout_lines.push(line);
    }

    Ok(())
  }

  fn place_visual_line(
    &self,
    visual_line: &VisualLine,
    glyphs: Vec<LayoutGlyph>,
    alignment: &ResolvedAlignment,
    options: &GlyphPlacement,
    justification: crate::UsedWidth,
  ) -> Result<LayoutLine, console_core_never::Never> {
    let Ok(order) = self.reorder(&visual_line.ranges);
    let Ok(mut placement) = LinePosition::new(glyphs, alignment.start_x);
    let free_width = (alignment.line_width.0 - visual_line.w.0).max(0.0);
    let correction = match (alignment.align, self.direction) {
      (Align::Left, crate::TextDirection::RightToLeft)
      | (Align::Right, crate::TextDirection::LeftToRight)
      | (Align::End, _) => free_width,
      (Align::Center, _) => free_width / 2.0,
      (Align::Left, crate::TextDirection::LeftToRight)
      | (Align::Right, crate::TextDirection::RightToLeft)
      | (Align::Justified, _) => 0.0,
    };

    placement.x.0 = match self.direction {
      crate::TextDirection::RightToLeft => placement.x.0 - correction,
      crate::TextDirection::LeftToRight => placement.x.0 + correction,
    };

    match options.hinting {
      Hinting::Enabled => placement.x.0 = placement.x.0.round(),
      Hinting::Disabled => {}
    }

    let boundary = match visual_line.elision {
      Elision::Known((0, end)) => Some(end),
      Elision::Known((start, _)) => Some(start),
      Elision::Full | Elision::Pending => None,
    };
    let range_options = RangePlacement {
      options,
      justification,
      boundary,
    };

    match self.direction {
      crate::TextDirection::RightToLeft => {
        for range in order.into_iter().rev() {
          let Ok(()) =
            self.place_ordered_ranges(visual_line, range, &mut placement, &range_options);
        }
      }
      crate::TextDirection::LeftToRight => {
        for range in order {
          let Ok(()) =
            self.place_ordered_ranges(visual_line, range, &mut placement, &range_options);
        }
      }
    }

    let Ok(line_height_opt) = line_height(&placement.glyphs);
    let w = match (alignment.align, self.direction) {
      (Align::Justified, crate::TextDirection::RightToLeft) => {
        alignment.start_x.0 - placement.x.0
      }
      (Align::Justified, crate::TextDirection::LeftToRight) => placement.x.0,
      _ => visual_line.w.0,
    };

    Ok(LayoutLine {
      w,
      max_ascent: placement.max_ascent.0,
      max_descent: placement.max_descent.0,
      line_height_opt,
      glyphs: placement.glyphs,
      decorations: placement.decorations,
    })
  }

  fn place_ordered_ranges(
    &self,
    line: &VisualLine,
    order: Range<u32>,
    placement: &mut LinePosition,
    options: &RangePlacement<'_>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(first) = console_core_number_conversion::index(order.start);
    let Ok(last) = console_core_number_conversion::index(order.end);
    let ranges = match line.ranges.get(first..last) {
      Some(selected) => selected,
      None => return Ok(()),
    };

    for range in ranges {
      let Ok(()) = self.place_range(range, placement, options);
    }

    Ok(())
  }

  fn place_range(
    &self,
    range: &VlRange,
    placement: &mut LinePosition,
    options: &RangePlacement<'_>,
  ) -> Result<(), console_core_never::Never> {
    let (decorations, boundary): (&[(Range<u32>, GlyphDecorationData)], Option<u32>) =
      match Equality::from(range.span == ELLIPSIS_SPAN) {
        Equality::Equal => (&[], options.boundary),
        Equality::Unequal => {
          let Ok(index) = console_core_number_conversion::index(range.span);
          let span = match self.spans.get(index) {
            Some(shaped) => shaped,
            None => return Ok(()),
          };
          (span.decoration_spans.as_slice(), None)
        }
      };
    let Ok(words) = self.get_span_words(range.span);
    let Ok(start) = console_core_number_conversion::index(range.start.word);
    let Ok(end) = console_core_number_conversion::index(range.end.word);
    let Ok(last) = console_core_number_conversion::index(
      range
        .end
        .word
        .within_limits_add(u32::from(range.end.glyph != 0)),
    );
    let Ok(start_glyph) = console_core_number_conversion::index(range.start.glyph);
    let Ok(end_glyph) = console_core_number_conversion::index(range.end.glyph);

    for (index, word) in words.iter().enumerate().take(last).skip(start) {
      let candidates = match (index == start, index == end) {
        (false, false) => Some(word.glyphs.as_slice()),
        (true, false) => word.glyphs.get(start_glyph..),
        (false, true) => word.glyphs.get(..end_glyph),
        (true, true) => word.glyphs.get(start_glyph..end_glyph),
      };
      let selected = match candidates {
        Some(glyphs) => glyphs,
        None => continue,
      };
      let Ok(expansion) = Self::place_range_for_word(options, word);

      for glyph in selected {
        let Ok(mut layout) =
          self.position_glyph(placement, glyph, options.options, expansion, range.level);

        let Ok(()) = Self::place_range_for_glyph(boundary, &mut layout);

        let Ok(()) = placement.push_glyph(layout, decorations);
      }
    }

    Ok(())
  }

  fn place_range_for_word(
    options: &RangePlacement<'_>,
    word: &ShapeWord,
  ) -> Result<crate::quantities::UsedWidth, console_core_never::Never> {
    Ok(match word.whitespace {
      crate::Whitespace::Blank => options.justification,
      crate::Whitespace::Text => crate::UsedWidth(0.0),
    })
  }

  fn place_range_for_glyph(
    boundary: Option<u32>,
    layout: &mut LayoutGlyph,
  ) -> Result<(), console_core_never::Never> {
    match boundary {
      Some(byte) => {
        layout.start = byte;
        layout.end = byte;
      }
      None => {}
    }

    Ok(())
  }

  fn position_glyph(
    &self,
    placement: &mut LinePosition,
    glyph: &ShapeGlyph,
    options: &GlyphPlacement,
    expansion: crate::UsedWidth,
    level: console_core_text_direction::Level,
  ) -> Result<LayoutGlyph, console_core_never::Never> {
    let size = glyph
      .metrics_opt
      .map_or(options.font_size.0, |metrics| metrics.font_size);
    let mono_em_width = options.match_mono_width.map(|width| width / size);
    let Ok(glyph_size) = glyph.adjusted_font_size(crate::FontSize(size), mono_em_width);
    let mut advance = glyph_size.mul_add(glyph.x_advance, expansion.0);

    match mono_em_width {
      Some(width) => advance = (advance / width).round() * width,
      None => {}
    }

    match options.hinting {
      Hinting::Enabled => advance = advance.round(),
      Hinting::Disabled => {}
    }

    match self.direction {
      crate::TextDirection::RightToLeft => placement.x.0 -= advance,
      crate::TextDirection::LeftToRight => {}
    }

    let Ok(layout) = glyph.layout(
      crate::FontSize(glyph_size),
      glyph.metrics_opt.map(|metrics| metrics.line_height),
      placement.x,
      placement.y,
      crate::GlyphWidth(advance),
      level,
    );

    match self.direction {
      crate::TextDirection::LeftToRight => placement.x.0 += advance,
      crate::TextDirection::RightToLeft => {}
    }

    placement.y.0 += glyph_size * glyph.y_advance;
    placement.max_ascent.0 = placement.max_ascent.0.max(glyph_size * glyph.ascent);
    placement.max_descent.0 = placement.max_descent.0.max(glyph_size * glyph.descent);
    Ok(layout)
  }

  pub fn layout_to_buffer(
    &self,
    scratch: &mut ShapeBuffer,
    options: BufferLayout,
    layout_lines: &mut Vec<LayoutLine>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(LayoutStorage {
      mut visual_lines,
      mut cached_visual_lines,
      mut cached_glyph_sets,
    }) = scratch.recycle_layout(layout_lines);
    let mut current_visual_line = match cached_visual_lines.pop() {
      Some(recycled) => recycled,
      None => VisualLine::default(),
    };

    match options.wrap {
      Wrap::None => {
        let Ok(()) = self.layout_line(
          &mut current_visual_line,
          LineLayout {
            font_size: crate::FontSize(options.font_size),
            start_opt: None,
            text_direction: self.direction,
            width_opt: options.width_opt,
            ellipsize: options.ellipsize,
          },
          &self.spans,
        );
      }
      Wrap::Glyph | Wrap::Word | Wrap::WordOrGlyph => {
        let Ok(()) = self.wrap_visual_lines(
          &mut current_visual_line,
          &mut visual_lines,
          &mut cached_visual_lines,
          &options,
        );
      }
    }

    match current_visual_line.ranges.as_slice() {
      [] => {
        let Ok(()) = current_visual_line.clear();
        cached_visual_lines.push(current_visual_line);
      }
      [_, ..] => visual_lines.push(current_visual_line),
    }

    let Ok(()) = self.place_visual_lines(
      &visual_lines,
      &mut cached_glyph_sets,
      layout_lines,
      GlyphPlacement {
        font_size: crate::FontSize(options.font_size),
        width_opt: options.width_opt,
        align: options.align,
        match_mono_width: options.match_mono_width,
        hinting: options.hinting,
      },
    );

    match layout_lines.as_slice() {
      [] => layout_lines.push(LayoutLine {
        w: 0.0,
        max_ascent: 0.0,
        max_descent: 0.0,
        line_height_opt: self.metrics_opt.map(|metrics| metrics.line_height),
        glyphs: Vec::new(),
        decorations: Vec::new(),
      }),
      [_, ..] => {}
    }

    scratch.visual_lines = visual_lines;
    scratch.visual_lines.append(&mut cached_visual_lines);
    scratch.cached_visual_lines = cached_visual_lines;
    scratch.glyph_sets = cached_glyph_sets;
    Ok(())
  }

  fn wrap_visual_lines(
    &self,
    current: &mut VisualLine,
    completed: &mut Vec<VisualLine>,
    cached: &mut Vec<VisualLine>,
    options: &BufferLayout,
  ) -> Result<(), console_core_never::Never> {
    let limit = match options.ellipsize {
      Ellipsize::Start(height) | Ellipsize::Middle(height) | Ellipsize::End(height) => {
        Some(height)
      }
      Ellipsize::None => None,
    };
    let line_height = crate::LineHeight(
      self
        .metrics_opt
        .map_or(options.font_size, |metrics| metrics.line_height),
    );
    let available = crate::AvailableWidth(options.width_opt.map_or(f32::INFINITY, |width| width));
    let mut lines = WrappingLines {
      current,
      completed,
      cached,
      options,
      line_height,
      limit,
      available,
      total_height: crate::LineHeight(0.0),
      count: 0,
    };
    let Ok(progress) = self.ellipsize_wrapped_line(&mut lines, None);

    match progress {
      WrapProgress::Elided => return Ok(()),
      WrapProgress::Continue => {}
    }

    for (index, span) in self.spans.iter().enumerate() {
      let Ok(span_index) = console_core_number_conversion::fitted::<_, u32>(index);
      let Ok(word_count) = console_core_number_conversion::fitted::<_, u32>(span.words.len());
      let Ok(direction) = span.level.direction();
      let words = (0..word_count).zip(&span.words);
      let (direction_2, start, end) =
        match Equality::from(crate::TextDirection::from(direction) == self.direction) {
          Equality::Equal => (LayoutDirection::Forward, 0, word_count),
          Equality::Unequal => (LayoutDirection::Backward, word_count, 0),
        };
      let mut wrapping_span = WrappingSpan {
        index: span_index,
        direction: direction_2,
        start: WordGlyphPos {
          word: start,
          glyph: 0,
        },
        width: crate::UsedWidth(0.0),
        width_before_blank: crate::UsedWidth(0.0),
        blanks: crate::BlankCount(0),
      };
      let Ok(progress_2) = match direction_2 {
        LayoutDirection::Forward => self.wrap_words(&mut lines, &mut wrapping_span, span, words),
        LayoutDirection::Backward => {
          self.wrap_words(&mut lines, &mut wrapping_span, span, words.rev())
        }
      };

      match progress_2 {
        WrapProgress::Elided => return Ok(()),
        WrapProgress::Continue => {}
      }

      let Ok(()) = self.append_wrap_range(
        lines.current,
        &wrapping_span,
        WordGlyphPos {
          word: end,
          glyph: 0,
        },
      );
    }

    Ok(())
  }

  fn wrap_words<'a>(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &mut WrappingSpan,
    shaped: &ShapeSpan,
    words: impl Iterator<Item = (u32, &'a ShapeWord)>,
  ) -> Result<WrapProgress, console_core_never::Never> {
    for (index, word) in words {
      let Ok(width) = word.width(lines.options.font_size);
      let used = lines.current.w.0 + span.width.0;
      let including_word = lines.current.w.0 + (span.width.0 + width);

      match (
        including_word.partial_cmp(&lines.available.0),
        word.whitespace,
        used.partial_cmp(&lines.available.0),
      ) {
        (Some(Ordering::Less | Ordering::Equal), _, _)
        | (_, crate::Whitespace::Blank, Some(Ordering::Less | Ordering::Equal)) => {
          let Ok(()) = Self::wrap_words_for_word(span, word);

          span.width.0 += width;
          continue;
        }
        _ => {}
      }

      let Ok(progress) = match (lines.options.wrap, width > lines.available.0) {
        (Wrap::Glyph, _) | (Wrap::WordOrGlyph, true) => {
          self.wrap_long_word(lines, span, word, crate::WordIndex(index))
        }
        (Wrap::None | Wrap::Word, _) | (Wrap::WordOrGlyph, false) => self.wrap_word_boundary(
          lines,
          span,
          shaped,
          word,
          crate::WordIndex(index),
          crate::UsedWidth(width),
        ),
      };

      match progress {
        WrapProgress::Elided => return Ok(progress),
        WrapProgress::Continue => {}
      }
    }

    Ok(WrapProgress::Continue)
  }

  fn wrap_words_for_word(
    span: &mut WrappingSpan,
    word: &ShapeWord,
  ) -> Result<(), console_core_never::Never> {
    match word.whitespace {
      crate::Whitespace::Blank => {
        span.blanks.0 = span.blanks.0.within_limits_add(1);
        span.width_before_blank = span.width;
      }
      crate::Whitespace::Text => {}
    }

    Ok(())
  }

  fn wrap_long_word(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &mut WrappingSpan,
    word: &ShapeWord,
    crate::WordIndex(index): crate::WordIndex,
  ) -> Result<WrapProgress, console_core_never::Never> {
    match (span.width.0.partial_cmp(&0.0), lines.options.wrap) {
      (Some(Ordering::Greater), Wrap::WordOrGlyph) => {
        let Ok(before_word) = Self::wrap_long_word_for_word_or_glyph(span, index);
        let boundary = WordGlyphPos {
          word: before_word,
          glyph: 0,
        };
        let Ok(()) = self.append_wrap_range(lines.current, span, boundary);
        span.start = boundary;
        span.width = crate::UsedWidth(0.0);
        span.blanks = crate::BlankCount(0);
        let Ok(progress) = self.advance_wrap_line(lines, span);

        match progress {
          WrapProgress::Elided => return Ok(progress),
          WrapProgress::Continue => {}
        }
      }
      _ => {}
    }

    let Ok(glyph_count) = console_core_number_conversion::fitted::<_, u32>(word.glyphs.len());
    let glyphs = (0..glyph_count).zip(&word.glyphs);
    let word_index = crate::WordIndex(index);

    self.wrap_long_word_with_word_index(lines, span, glyphs, word_index)
  }

  fn wrap_long_word_for_word_or_glyph(
    span: &mut WrappingSpan,
    index: u32,
  ) -> Result<u32, console_core_never::Never> {
    Ok(match span.direction {
      LayoutDirection::Forward => index,
      LayoutDirection::Backward => index.within_limits_add(1),
    })
  }

  fn wrap_long_word_with_word_index(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &mut WrappingSpan,
    glyphs: std::iter::Zip<Range<u32>, std::slice::Iter<'_, ShapeGlyph>>,
    word_index: crate::quantities::WordIndex,
  ) -> Result<WrapProgress, console_core_never::Never> {
    match span.direction {
      LayoutDirection::Forward => self.wrap_glyphs(lines, span, word_index, glyphs),
      LayoutDirection::Backward => self.wrap_glyphs(lines, span, word_index, glyphs.rev()),
    }
  }

  fn wrap_glyphs<'a>(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &mut WrappingSpan,
    crate::WordIndex(word): crate::WordIndex,
    glyphs: impl Iterator<Item = (u32, &'a ShapeGlyph)>,
  ) -> Result<WrapProgress, console_core_never::Never> {
    for (glyph_index, shaped) in glyphs {
      let Ok(width) = shaped.width(lines.options.font_size);

      match ::core::cmp::PartialOrd::partial_cmp(
        &(lines.current.w.0 + (span.width.0 + width)),
        &(lines.available.0),
      ) {
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
          span.width.0 += width;
          continue;
        }
        Some(::core::cmp::Ordering::Greater) | None => {}
      }

      let Ok(glyph) = Self::wrap_glyphs_for_shaped(span, glyph_index);
      let boundary = WordGlyphPos { word, glyph };
      let Ok(()) = self.append_wrap_range(lines.current, span, boundary);
      span.start = boundary;
      span.width = crate::UsedWidth(width);
      span.blanks = crate::BlankCount(0);
      let Ok(progress) = self.advance_wrap_line(lines, span);

      match progress {
        WrapProgress::Elided => return Ok(progress),
        WrapProgress::Continue => {}
      }
    }

    Ok(WrapProgress::Continue)
  }

  fn wrap_glyphs_for_shaped(
    span: &mut WrappingSpan,
    glyph_index: u32,
  ) -> Result<u32, console_core_never::Never> {
    Ok(match span.direction {
      LayoutDirection::Forward => glyph_index,
      LayoutDirection::Backward => glyph_index.within_limits_add(1),
    })
  }

  fn wrap_word_boundary(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &mut WrappingSpan,
    shaped: &ShapeSpan,
    word: &ShapeWord,
    crate::WordIndex(index): crate::WordIndex,
    word_width: crate::UsedWidth,
  ) -> Result<WrapProgress, console_core_never::Never> {
    let Ok((before_word, previous_index)) = Self::wrap_word_boundary_before_word(span, index);
    let trailing_space = previous_index.and_then(|previous| {
      let Ok(position) = console_core_number_conversion::index(previous);
      shaped
        .words
        .get(position)
        .map(|previous_word| previous_word.whitespace)
    });
    let Ok(range_end) = Self::wrap_word_boundary_range_end(span, before_word, trailing_space);

    match ::core::cmp::PartialOrd::partial_cmp(&(span.width.0), &(0.0)) {
      Some(::core::cmp::Ordering::Greater) => {
        let Ok(()) = Self::wrap_word_boundary_trailing_space(span, trailing_space);

        let Ok(()) = self.append_wrap_range(
          lines.current,
          span,
          WordGlyphPos {
            word: range_end,
            glyph: 0,
          },
        );
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    let (next_word, next_width) = match (span.direction, word.whitespace) {
      (LayoutDirection::Forward, crate::Whitespace::Blank) => {
        (index.within_limits_add(1), crate::UsedWidth(0.0))
      }
      (LayoutDirection::Backward, crate::Whitespace::Blank) => (index, crate::UsedWidth(0.0)),
      (LayoutDirection::Forward | LayoutDirection::Backward, crate::Whitespace::Text) => {
        (before_word, word_width)
      }
    };
    span.start = WordGlyphPos {
      word: next_word,
      glyph: 0,
    };
    span.width = next_width;

    match lines.current.ranges.as_slice() {
      [] => Ok(WrapProgress::Continue),
      [_, ..] => {
        span.blanks = crate::BlankCount(0);
        let ellipsis_word = match span.direction {
          LayoutDirection::Forward => range_end,
          LayoutDirection::Backward => next_word,
        };
        let next = SpanWordGlyphPos {
          span: span.index,
          word: ellipsis_word,
          glyph: 0,
        };
        let Ok(()) = lines.advance();
        self.ellipsize_wrapped_line(lines, Some(next))
      }
    }
  }

  fn wrap_word_boundary_before_word(
    span: &mut WrappingSpan,
    index: u32,
  ) -> Result<(u32, Option<u32>), console_core_never::Never> {
    Ok(match span.direction {
      LayoutDirection::Forward => (index, index.checked_sub(1)),
      LayoutDirection::Backward => (index.within_limits_add(1), Some(index.within_limits_add(1))),
    })
  }

  fn wrap_word_boundary_range_end(
    span: &mut WrappingSpan,
    before_word: u32,
    trailing_space: Option<crate::choices::Whitespace>,
  ) -> Result<u32, console_core_never::Never> {
    Ok(match (span.direction, trailing_space) {
      (LayoutDirection::Forward, Some(crate::Whitespace::Blank)) => {
        before_word.within_limits_subtract(1)
      }
      (LayoutDirection::Backward, Some(crate::Whitespace::Blank)) => {
        before_word.within_limits_add(1)
      }
      (_, Some(crate::Whitespace::Text) | None) => before_word,
    })
  }

  fn wrap_word_boundary_trailing_space(
    span: &mut WrappingSpan,
    trailing_space: Option<crate::choices::Whitespace>,
  ) -> Result<(), console_core_never::Never> {
    match trailing_space {
      Some(crate::Whitespace::Blank) => {
        span.blanks.0 = span.blanks.0.within_limits_subtract(1);
        span.width = span.width_before_blank;
      }
      Some(crate::Whitespace::Text) | None => {}
    }

    Ok(())
  }

  fn append_wrap_range(
    &self,
    line: &mut VisualLine,
    span: &WrappingSpan,
    end: WordGlyphPos,
  ) -> Result<(), console_core_never::Never> {
    let (first, last) = match span.direction {
      LayoutDirection::Forward => (span.start, end),
      LayoutDirection::Backward => (end, span.start),
    };
    self.add_to_visual_line(line, span.index, first, last, span.width, span.blanks)
  }

  fn advance_wrap_line(
    &self,
    lines: &mut WrappingLines<'_>,
    span: &WrappingSpan,
  ) -> Result<WrapProgress, console_core_never::Never> {
    let Ok(()) = lines.advance();
    let Ok(next) = SpanWordGlyphPos::with_wordglyph(span.index, span.start);
    self.ellipsize_wrapped_line(lines, Some(next))
  }

  fn ellipsize_wrapped_line(
    &self,
    lines: &mut WrappingLines<'_>,
    start: Option<SpanWordGlyphPos>,
  ) -> Result<WrapProgress, console_core_never::Never> {
    let last_line = match lines.limit {
      Some(EllipsizeHeightLimit::Lines(maximum)) => maximum == lines.count.within_limits_add(1),
      Some(EllipsizeHeightLimit::Height(maximum)) => {
        lines.total_height.0 + lines.line_height.0 * 2.0 > maximum
      }
      None => false,
    };

    match Equality::from(last_line) {
      Equality::Equal => {
        let Ok(()) = self.layout_line(
          lines.current,
          LineLayout {
            font_size: crate::FontSize(lines.options.font_size),
            start_opt: start,
            text_direction: self.direction,
            width_opt: lines.options.width_opt,
            ellipsize: lines.options.ellipsize,
          },
          &self.spans,
        );
        Ok(WrapProgress::Elided)
      }
      Equality::Unequal => Ok(WrapProgress::Continue),
    }
  }
}

#[derive(Debug, Clone, Copy)]
enum WrapProgress {
  Continue,
  Elided,
}

struct WrappingLines<'a> {
  current: &'a mut VisualLine,
  completed: &'a mut Vec<VisualLine>,
  cached: &'a mut Vec<VisualLine>,
  options: &'a BufferLayout,
  line_height: crate::LineHeight,
  limit: Option<EllipsizeHeightLimit>,
  available: crate::AvailableWidth,
  total_height: crate::LineHeight,
  count: u32,
}

impl WrappingLines<'_> {
  fn advance(&mut self) -> Result<(), console_core_never::Never> {
    let next = match self.cached.pop() {
      Some(recycled) => recycled,
      None => VisualLine::default(),
    };
    self.completed.push(mem::replace(self.current, next));
    self.count = self.count.within_limits_add(1);
    self.total_height.0 += self.line_height.0;
    Ok(())
  }
}

struct WrappingSpan {
  index: u32,
  direction: LayoutDirection,
  start: WordGlyphPos,
  width: crate::UsedWidth,
  width_before_blank: crate::UsedWidth,
  blanks: crate::BlankCount,
}

#[derive(Debug)]
struct RunShaping {
  start_run: u32,
  end_run: crate::RunEnd,
  span_direction: crate::TextDirection,
}

#[derive(Clone, Copy, Debug)]
struct FallbackShaping {
  start_run: u32,
  end_run: crate::RunEnd,
  span_direction: crate::TextDirection,
}

#[derive(Debug)]
pub struct WordShaping {
  pub word_range: Range<u32>,
  pub level: console_core_text_direction::Level,
  pub whitespace: crate::Whitespace,
  pub shaping: Shaping,
}

#[derive(Debug)]
pub struct SpanShaping {
  pub span_range: Range<u32>,
  pub line_direction: crate::TextDirection,
  pub level: console_core_text_direction::Level,
  pub shaping: Shaping,
}

#[derive(Debug)]
struct GlyphFitting {
  font_size: crate::FontSize,
  start: SpanWordGlyphPos,
  span_index: u32,
  word_idx: crate::WordIndex,
  direction: LayoutDirection,
  congruence: crate::RunAlignment,
  currently_used_width: crate::UsedWidth,
  total_available_width: crate::AvailableWidth,
  traversal: crate::SearchDirection,
}

#[derive(Debug)]
struct RemainingContent {
  font_size: crate::FontSize,
  span_index: u32,
  word_idx: crate::WordIndex,
  word_count: crate::WordCount,
  starting_word_index: crate::FirstWordIndex,
  direction: LayoutDirection,
  congruence: crate::RunAlignment,
  start_span: crate::FirstSpanIndex,
  span_count: crate::SpanCount,
  threshold: crate::WidthThreshold,
}

enum SpanProgress {
  Continue,
  Complete,
}

struct EllipsisScan<'a> {
  options: SpanLayout,
  start: SpanWordGlyphPos,
  spans: &'a [ShapeSpan],
  span_count: u32,
}

struct EllipsisSpan<'a> {
  index: u32,
  words: &'a [ShapeWord],
  count: crate::WordCount,
  congruence: crate::RunAlignment,
  traversal: crate::SearchDirection,
  start: Option<SpanWordGlyphPos>,
  end: WordGlyphPos,
}

#[derive(Debug)]
struct SpanLayout {
  font_size: crate::FontSize,
  start_opt: Option<SpanWordGlyphPos>,
  text_direction: crate::TextDirection,
  width_opt: Option<f32>,
  ellipsize: Ellipsize,
  ellipsis_w: crate::EllipsisWidth,
  direction: LayoutDirection,
}

#[derive(Debug)]
struct MiddleLayout {
  font_size: crate::FontSize,
  start_opt: Option<SpanWordGlyphPos>,
  text_direction: crate::TextDirection,
  width: crate::LineWidth,
  ellipsize: Ellipsize,
  ellipsis_w: crate::EllipsisWidth,
}

#[derive(Debug)]
struct LineLayout {
  font_size: crate::FontSize,
  start_opt: Option<SpanWordGlyphPos>,
  text_direction: crate::TextDirection,
  width_opt: Option<f32>,
  ellipsize: Ellipsize,
}

#[derive(Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the public buffer layout request takes its font size in fractional layout pixels"
  )
)]
pub struct BufferLayout {
  pub font_size: f32,
  pub width_opt: Option<f32>,
  pub wrap: Wrap,
  pub ellipsize: Ellipsize,
  pub align: Option<Align>,
  pub match_mono_width: Option<f32>,
  pub hinting: Hinting,
}

#[derive(Debug)]
struct GlyphPlacement {
  font_size: crate::FontSize,
  width_opt: Option<f32>,
  align: Option<Align>,
  match_mono_width: Option<f32>,
  hinting: Hinting,
}

struct RangePlacement<'a> {
  options: &'a GlyphPlacement,
  justification: crate::UsedWidth,
  boundary: Option<u32>,
}

#[derive(Debug)]
struct LinePosition {
  glyphs: Vec<LayoutGlyph>,
  decorations: Vec<DecorationSpan>,
  x: crate::HorizontalPosition,
  y: crate::VerticalPosition,
  max_ascent: crate::LineHeight,
  max_descent: crate::LineHeight,
}

impl LinePosition {
  fn new(
    glyphs: Vec<LayoutGlyph>,
    x: crate::HorizontalPosition,
  ) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      glyphs,
      decorations: Vec::new(),
      x,
      y: crate::VerticalPosition(0.0),
      max_ascent: crate::LineHeight(0.0),
      max_descent: crate::LineHeight(0.0),
    })
  }

  fn push_glyph(
    &mut self,
    glyph: LayoutGlyph,
    decorations: &[(Range<u32>, GlyphDecorationData)],
  ) -> Result<(), console_core_never::Never> {
    let Ok(position) = console_core_number_conversion::fitted::<_, u32>(
      decorations.partition_point(|(range, _)| range.end <= glyph.start),
    );
    let Ok(boundary) = console_core_number_conversion::index(position);
    let decoration = decorations
      .get(boundary)
      .reject(|(range, _)| glyph.start < range.start);
    let Ok(index) = console_core_number_conversion::fitted::<_, u32>(self.glyphs.len());
    let end = index.within_limits_add(1);

    match (self.decorations.last_mut(), decoration) {
      (Some(last), Some((_, data))) => match Equality::from(last.data == *data) {
        Equality::Equal => last.glyph_range.end = end,
        Equality::Unequal => self.decorations.push(DecorationSpan {
          glyph_range: index..end,
          data: data.clone(),
          color_opt: glyph.color_opt,
          font_size: glyph.font_size,
        }),
      },
      (None, Some((_, data))) => self.decorations.push(DecorationSpan {
        glyph_range: index..end,
        data: data.clone(),
        color_opt: glyph.color_opt,
        font_size: glyph.font_size,
      }),
      (Some(_), None) | (None, None) => {}
    }

    self.glyphs.push(glyph);
    Ok(())
  }
}

fn line_height(glyphs: &[LayoutGlyph]) -> Result<Option<f32>, console_core_never::Never> {
  Ok(
    glyphs
      .iter()
      .flat_map(|glyph| glyph.line_height_opt)
      .reduce(f32::max),
  )
}

#[derive(Debug)]
struct ResolvedAlignment {
  align: Align,
  line_width: crate::LineWidth,
  start_x: crate::HorizontalPosition,
}

#[cfg(test)]
#[path = "word_tests.rs"]
mod word_tests;
