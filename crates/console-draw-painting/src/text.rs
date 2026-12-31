//! Text laid out in logical pixels and rasterized at the surface's resolution.
//!
//! Measuring and painting share the same unhinted layout. Only the glyph
//! images depend on the device scale, so a word cannot acquire another line
//! when it moves between displays. The path rasterizer composites those images in the same
//! order and under the same clip as every other shape.
//!
//! The font database and glyph cache live on the drawing thread. A host with
//! several drawing threads can discover installed faces once and pass each
//! thread a copy of that catalogue. The thread owns its layout and glyph caches.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use console_core_schema::{Identity, Schema};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::marker::PhantomData;

use console_core_path_rasterizer::{
  Color, ColorU8, FilterQuality, FloatRectangle, Pixmap, PixmapPaint, Transform,
  over_premultiplied,
};

use crate::raster::Canvas;
use console_core_fonts::ICONS;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, narrow_f32, toward_zero_u32};
use console_core_shapes::{Font, Text, Weight};
use console_core_single_instruction_multiple_data::Simd;
use console_core_text_layout::console_core_font_database::{Database, Query};
use console_core_text_layout::{
  Attrs, Buffer, CacheKey, Family, FontSystem, GlyphCache, GlyphContent, GlyphStretch, Hinting,
  LayoutGlyph, LayoutRun, Metrics, PhysicalGlyph, ScaleFactor, Shaping, Wrap,
};
pub use console_core_text_layout::{Effect, FontEnvironment, LocalFontEnvironment};

use crate::{Cannot, Run};

const LAYOUT_SLOTS: u16 = 256;
const CACHEABLE_TEXT_BYTES: u16 = 256;
const CACHED_RASTER_SCALES: u8 = 8;
const IMAGE_GENERATION_BYTES: u64 = 1024 * 1024;
const INK_GENERATION_BYTES: u64 = 128 * 1024;
const RASTER_ENTRY_BYTES: u64 = 128;

type GlyphKey = (CacheKey, GlyphStretch);
type InkBounds = (i32, i32);

struct TextSystem {
  fonts: FontSystem,
  icon_family: String,
  glyphs: GlyphCache,
  surfaces: Recent<GlyphKey, Option<Glyph>>,
  ink_bounds: Recent<CacheKey, Option<InkBounds>>,
  raster_scales: Vec<Size<u32>>,
  layouts: Vec<Option<CachedLayout>>,
  metrics: Vec<FaceMetrics>,
  #[cfg(test)]
  layout_builds: u32,
}

thread_local! {
    static TEXT: RefCell<Option<TextSystem>> = const { RefCell::new(None) };
}

pub struct Layout(Buffer, PhantomData<*const ()>);

#[doc = "Only normal style is cached. Styled and owned layouts go through build_layout."]
#[doc = "Device scale affects glyphs, so it is absent from the logical layout key."]
#[derive(Clone, Copy, PartialEq)]
struct LayoutRequest<'a> {
  run: Run<'a>,
  font: &'a Font,
}

impl LayoutRequest<'_> {
  fn slot(self) -> Result<Option<u16>, Never> {
    let Ok(bytes) = fitted::<_, u64>(self.run.said.len());

    match bytes.cmp(&u64::from(CACHEABLE_TEXT_BYTES)) {
      std::cmp::Ordering::Greater => return Ok(None),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Less => {}
    }

    let mut hash = DefaultHasher::new();
    self.run.said.hash(&mut hash);
    self.font.family.hash(&mut hash);
    self.font.height.hash(&mut hash);
    self.run.width.hash(&mut hash);
    std::mem::discriminant(&self.run.weight).hash(&mut hash);
    let Ok(slot) = fitted(hash.finish() & u64::from(LAYOUT_SLOTS.within_limits_subtract(1)));
    Ok(Some(slot))
  }
}

struct CachedLayout {
  said: String,
  font: Font,
  weight: Weight,
  width: u32,
  layout: Layout,
}

impl CachedLayout {
  fn request(&self) -> Result<LayoutRequest<'_>, Never> {
    Ok(LayoutRequest {
      run: Run {
        said: &self.said,
        weight: self.weight,
        width: self.width,
      },
      font: &self.font,
    })
  }
}

impl TextSystem {
  #[doc = "Temporarily taking the layout out lets measurement and paint use it"]
  #[doc = "while updating glyph caches without borrowing the text system twice."]
  fn with_layout<Context, Value, Error>(
    &mut self,
    request: LayoutRequest<'_>,
    context: Context,
    use_layout: impl FnOnce(Context, &Layout, &mut Self) -> Result<Value, Error>,
  ) -> Result<Value, Error> {
    let LayoutRequest { run, font } = request;
    let Ok(slot) = request.slot();
    let at = match slot {
      None => {
        let Ok(layout) = build_layout(self, run, font, Style::Normal);
        return use_layout(context, &layout, self);
      }
      Some(slot_number) => slot_number,
    };
    let Ok(position) = index(at);
    let cached = self.layouts.get_mut(position).and_then(Option::take);
    let Ok(entry) = self.reuse_or_build(cached, request);
    let result = use_layout(context, &entry.layout, self);

    match self.layouts.get_mut(position) {
      Some(cell) => *cell = Some(entry),
      None => {}
    }

    result
  }

  fn reuse_or_build(
    &mut self,
    cached: Option<CachedLayout>,
    request: LayoutRequest<'_>,
  ) -> Result<CachedLayout, Never> {
    let entry = match cached.reject(|entry| {
      let Ok(previous) = entry.request();
      previous != request
    }) {
      Some(hit) => hit,
      None => {
        let LayoutRequest { run, font } = request;
        let Ok(layout) = build_layout(self, run, font, Style::Normal);
        CachedLayout {
          said: run.said.to_owned(),
          font: font.clone(),
          weight: run.weight,
          width: run.width,
          layout,
        }
      }
    };
    Ok(entry)
  }
}

#[cfg_attr(
  dylint_lib = "explicit047_no_captured_permission",
  allow(
    explicit047_no_captured_permission,
    reason = "the canvas is lent to the synchronous draw while the owning thread lends its text cache"
  )
)]
pub(super) fn paint(canvas: &mut Canvas<'_>, words: &Text, ink: Color) -> Result<(), Cannot> {
  let at = Point {
    x: f64::from(words.at.x),
    y: f64::from(words.at.y),
  };
  TEXT.with(|cache| {
    let mut held = cache.try_borrow_mut().map_err(|_| Cannot::TextBusy)?;
    let system = held.get_or_insert_with(|| {
      let Ok(system) = TextSystem::new();
      system
    });
    let request = LayoutRequest {
      run: Run {
        said: &words.said,
        weight: words.weight,
        width: words.width,
      },
      font: &words.font,
    };
    system.with_layout(
      request,
      (canvas, at, ink),
      |(target, origin, color), layout, drawing| layout.draw_in(drawing, target, origin, color),
    )
  })
}

pub struct FontCatalogue(FontSystem);

impl FontCatalogue {
  #[must_use = "this effect does nothing until it is run"]
  pub fn discover<Dependency: FontEnvironment>(
    prepare: impl FnOnce(),
  ) -> impl Effect<Self, Never, Dependency> {
    move |environment: &mut Dependency| {
      let Ok((catalogue, ())) = Self::discover_with(prepare).run(environment);

      Ok(catalogue)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn discover_with<Prepared, Dependency: FontEnvironment>(
    prepare: impl FnOnce() -> Prepared,
  ) -> impl Effect<(Self, Prepared), Never, Dependency> {
    move |environment: &mut Dependency| Self::discover_using(prepare, environment)
  }

  fn discover_using<Prepared>(
    prepare: impl FnOnce() -> Prepared,
    environment: &mut impl FontEnvironment,
  ) -> Result<(Self, Prepared), Never> {
    let Ok(system) = TextSystem::new_with(environment);
    let former = TEXT.replace(Some(system));
    let value = prepare();
    let prepared = TEXT.replace(former);
    let catalogue = match prepared {
      Some(system_2) => Self(system_2.fonts),
      None => {
        let Ok(fonts) = FontSystem::new().run(environment);

        Self(fonts)
      }
    };

    Ok((catalogue, value))
  }

  pub fn for_draw_thread(&self) -> Result<Self, Never> {
    let Ok(fonts) = self.0.with_prepared_platform_fonts();

    Ok(Self(fonts))
  }

  #[doc = "Pass the current thread's discovered faces and prepared fonts to another drawing thread."]
  #[cfg_attr(
    dylint_lib = "explicit056_no_hidden_panic_api",
    expect(
      explicit056_no_hidden_panic_api,
      reason = "drawing threads hand off their fonts between text operations, outside the current thread's cache borrow"
    )
  )]
  #[must_use = "this effect does nothing until it is run"]
  pub fn for_another_draw_thread<Dependency: FontEnvironment>()
  -> impl Effect<Self, Never, Dependency> {
    |environment: &mut Dependency| {
      TEXT.with(move |held| {
        let mut cached = held.borrow_mut();
        let system = cached.get_or_insert_with(move || {
          let Ok(system) = TextSystem::new_with(environment);

          system
        });
        let Ok(fonts) = system.fonts.with_prepared_platform_fonts();

        Ok(Self(fonts))
      })
    }
  }

  pub fn use_on_draw_thread(self) -> Result<(), Never> {
    let Ok(system) = TextSystem::with_fonts(self.0);
    TEXT.set(Some(system));

    Ok(())
  }
}

enum GlyphRaster {
  Mask { coverage: Vec<u8>, size: Size<u32> },
  Color { surface: Pixmap },
}

struct Glyph {
  raster: GlyphRaster,
  at: Point<i32>,
}

#[derive(Clone, Copy)]
struct InkTint {
  color: ColorU8,
  alpha: u8,
  opaque_pixel: [u8; 4],
}

impl InkTint {
  fn of(ink: Color) -> Result<Self, Never> {
    let Ok(color) = ink.to_color_u8();
    let Ok(red) = color.red();
    let Ok(green) = color.green();
    let Ok(blue) = color.blue();
    let Ok(alpha) = color.alpha();
    let Ok(opaque) = ColorU8::from_rgba(red, green, blue, 255);
    let Ok(opaque_pixel) = crate::raster::buffer_pixel(opaque);

    Ok(Self {
      color,
      alpha,
      opaque_pixel,
    })
  }
}

struct Recent<Key, Value> {
  current: HashMap<Key, Value>,
  previous: HashMap<Key, Value>,
  transient: Value,
  used: u64,
  limit: u64,
}

impl<Key: Eq + Hash, Value: Default> Recent<Key, Value> {
  fn new(limit: u64) -> Result<Self, Never> {
    Ok(Self {
      current: HashMap::new(),
      previous: HashMap::new(),
      transient: Value::default(),
      used: 0,
      limit,
    })
  }

  fn get(&self, key: &Key) -> Result<Option<&Value>, Never> {
    Ok(self.current.get(key))
  }

  fn insert_miss<Context, Error>(
    &mut self,
    key: Key,
    context: Context,
    generate: impl FnOnce(Context) -> Result<Value, Error>,
    cost: impl FnOnce(&Value) -> Result<u64, Never>,
  ) -> Result<&Value, Error> {
    self.transient = Value::default();

    let value = match self.previous.remove(&key) {
      Some(value) => value,
      None => generate(context)?,
    };
    let Ok(bytes) = cost(&value);

    match ::core::cmp::PartialOrd::partial_cmp(&(bytes), &(self.limit)) {
      Some(::core::cmp::Ordering::Greater) => {
        self.transient = value;

        return Ok(&self.transient);
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    let Ok(()) = self.insert_miss_partial_cmp(bytes);

    self.used = self.used.within_limits_add(bytes);

    Ok(self.current.entry(key).or_insert(value))
  }

  fn insert_miss_partial_cmp(&mut self, bytes: u64) -> core::result::Result<(), Never> {
    match ::core::cmp::PartialOrd::partial_cmp(
      &(self.used.within_limits_add(bytes)),
      &(self.limit),
    ) {
      Some(::core::cmp::Ordering::Greater) => {
        self.previous = core::mem::take(&mut self.current);
        self.used = 0;
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    Ok(())
  }
}

pub use console_core_text_layout::Style;

pub fn layout(said: &str, font: &Font, weight: Weight, width: u32) -> Result<Layout, Never> {
  styled_layout(said, font, weight, width, Style::Normal)
}

pub fn styled_layout(
  said: &str,
  font: &Font,
  weight: Weight,
  width: u32,
  style: Style,
) -> Result<Layout, Never> {
  with_system(
    (
      Run {
        said,
        weight,
        width,
      },
      font,
      style,
    ),
    |(run, face, variant), system| build_layout(system, run, face, variant),
  )
}

pub fn measure_text(run: Run<'_>, font: &Font) -> Result<Size<u32>, Never> {
  with_system(LayoutRequest { run, font }, |request, system| {
    system.with_layout(request, (), |(), layout, _| layout.measured())
  })
}

#[doc = "Use the same glyph clusters and trailing whitespace rule as wrapped, copying only the first line."]
pub fn first_line(run: Run<'_>, font: &Font) -> Result<Option<String>, Never> {
  with_system(LayoutRequest { run, font }, |request, system| {
    system.with_layout(request, (), |(), layout, _| {
      let Ok(mut runs) = layout.0.layout_runs();
      Ok(runs.next().map(|line| {
        let Ok(text) = Layout::line_text(line);
        text.to_owned()
      }))
    })
  })
}

pub fn wrapped(run: Run<'_>, font: &Font) -> Result<Vec<String>, Never> {
  with_system(LayoutRequest { run, font }, |request, system| {
    system.with_layout(request, (), |(), layout, _| layout.wrapped())
  })
}

#[doc = "Measure the logical size and visible ink in one pass for vertical centering."]
pub fn measure_with_ink(
  run: Run<'_>,
  font: &Font,
) -> Result<(Size<u32>, Option<InkBounds>), Never> {
  with_system(LayoutRequest { run, font }, |request, system| {
    system.with_layout(request, (), |(), layout, drawing| {
      let Ok(size) = layout.measured();
      let Ok(ink) = layout.ink_in(drawing);
      Ok((size, ink))
    })
  })
}

fn with_system<Context, Value>(
  context: Context,
  inspect: impl FnOnce(Context, &mut TextSystem) -> Result<Value, Never>,
) -> Result<Value, Never> {
  Ok(TEXT.with(|held| {
    #[cfg_attr(
      dylint_lib = "explicit056_no_hidden_panic_api",
      expect(
        explicit056_no_hidden_panic_api,
        reason = "the infallible layout API shapes synchronously against its own thread's font database and has no cache reentry in its call path"
      )
    )]
    let mut held_2 = held.borrow_mut();
    let system = held_2.get_or_insert_with(|| {
      let Ok(system) = TextSystem::new();

      system
    });
    let Ok(value) = inspect(context, system);
    value
  }))
}

struct FaceMetrics {
  family: String,
  height: u32,
  weight: console_core_text_layout::Weight,
  style: Style,
  metrics: Metrics,
}

impl FaceMetrics {
  fn lookup(
    recent: &mut Vec<Self>,
    fonts: &mut FontSystem,
    name: &str,
    height: u32,
    (weight, style): (console_core_text_layout::Weight, Style),
  ) -> Result<Metrics, Never> {
    let key = (name, height, weight, style);
    let Ok(found) = Identity::<_>::SCHEMA
      .first_by_key(recent, &key, |entry| {
        (
          entry.family.as_str(),
          entry.height,
          entry.weight,
          entry.style,
        )
      })
      .run(&mut ());

    match found {
      Some(entry) => return Ok(entry.metrics),
      None => {}
    }

    let Ok(metrics) = Self::measure(fonts, Family::Name(name), height, weight, style);

    let Ok(()) = Self::remember(recent, name, height, (weight, style), metrics);
    Ok(metrics)
  }

  fn remember(
    recent: &mut Vec<Self>,
    name: &str,
    height: u32,
    (weight, style): (console_core_text_layout::Weight, Style),
    metrics: Metrics,
  ) -> Result<(), Never> {
    match name.len() {
      0..=128 => {}
      129.. => return Ok(()),
    }

    match recent.len() {
      0..=7 => {}
      8.. => {
        recent.drain(..1);
      }
    }

    recent.push(Self {
      family: name.to_owned(),
      height,
      weight,
      style,
      metrics,
    });

    Ok(())
  }

  fn measure(
    fonts: &mut FontSystem,
    family: Family<'_>,
    height: u32,
    weight: console_core_text_layout::Weight,
    style: Style,
  ) -> Result<Metrics, Never> {
    let Ok(logical) = fitted::<u32, u16>(height.max(1));
    let pixels = f32::from(logical);
    let Ok(database) = fonts.db();
    let Ok(face) = database.query(&Query {
      families: &[family],
      weight,
      style,
      ..Query::default()
    });
    let selected = match face {
      Some(id) => {
        let Ok(found) = fonts.get_font(id, weight);
        found
      }
      None => None,
    };
    let line_height = match selected {
      Some(font) => {
        let Ok(metrics) = font.metrics();

        pixels * (metrics.ascent.0 - metrics.descent.0 + metrics.leading.0)
          / f32::from(metrics.units_per_em.max(1))
      }
      None => pixels * 1.4,
    };
    Metrics::new(
      pixels,
      console_core_text_layout::LineHeight(line_height.max(pixels)),
    )
  }
}

fn logical_width(width: u32) -> Result<Option<f32>, Never> {
  Ok(match width {
    u32::MAX => None,
    width_2 => {
      let Ok(upper) = fitted::<u32, u16>(width_2.wrapping_shr(16));
      let Ok(lower) = fitted::<u32, u16>(width_2 & 0xffff);

      Some(f32::from(upper).mul_add(65536.0, f32::from(lower)))
    }
  })
}

fn build_layout(
  system: &mut TextSystem,
  crate::Run {
    said,
    weight,
    width,
  }: crate::Run<'_>,
  font: &Font,
  style: Style,
) -> Result<Layout, Never> {
  #[cfg(test)]
  {
    system.layout_builds = system.layout_builds.within_limits_add(1);
  }

  let Ok(width_3) = logical_width(width);
  let weight_2 = match weight {
    Weight::Plain => console_core_text_layout::Weight::NORMAL,
    Weight::Bold => console_core_text_layout::Weight::BOLD,
  };

  let name = match font.family.as_str() {
    ICONS => system.icon_family.as_str(),
    requested => requested,
  };
  let family = Family::Name(name);
  let Ok(metrics) = FaceMetrics::lookup(
    &mut system.metrics,
    &mut system.fonts,
    name,
    font.height,
    (weight_2, style),
  );
  let Ok(mut buffer) = Buffer::new_empty(metrics);
  let Ok(attrs) = Attrs::new();
  let Ok(attrs_2) = attrs.family(family);
  let Ok(attrs_3) = attrs_2.weight(weight_2);
  let Ok(attrs_4) = attrs_3.style(style);

  let Ok(()) = buffer.set_hinting(Hinting::Disabled);
  let Ok(()) = buffer.set_wrap(Wrap::WordOrGlyph);
  let Ok(()) = buffer.set_size(width_3, None);
  let Ok(()) = buffer.set_text(said, &attrs_4, Shaping::Advanced, None);
  let Ok(()) = buffer.shape_until_scroll(
    &mut system.fonts,
    console_core_text_layout::Pruning::Preserve,
  );

  Ok(Layout(buffer, PhantomData))
}

impl Layout {
  pub fn vertical_ink_bounds(&self) -> Result<Option<(i32, i32)>, Cannot> {
    TEXT.with(|held| {
      let mut cache = held.try_borrow_mut().map_err(|_in_use| Cannot::TextBusy)?;
      let system = match cache.as_mut() {
        Some(system) => system,
        None => return Ok(None),
      };
      let Ok(bounds) = self.ink_in(system);
      Ok(bounds)
    })
  }

  fn ink_in(&self, system: &mut TextSystem) -> Result<Option<InkBounds>, Never> {
    let Ok(runs) = self.0.layout_runs();
    let mut bounds: Option<(i32, i32)> = None;

    for run in runs {
      for glyph in run.glyphs {
        let Ok(physical) = glyph.physical_on_device(
          Point {
            x: 0.0,
            y: run.line_y,
          },
          Size {
            width: ScaleFactor(1.0),
            height: ScaleFactor(1.0),
          },
        );
        let Ok(ink) = system.ink_bounds(physical.cache_key);

        match ink {
          Some((above, height)) => {
            let top = physical.y.within_limits_subtract(above);
            let bottom = top.within_limits_add(height);
            bounds = Some(bounds.map_or((top, bottom), |(first, last)| {
              (first.min(top), last.max(bottom))
            }));
          }
          None => {}
        }
      }
    }

    Ok(bounds)
  }

  pub fn measured(&self) -> Result<Size<u32>, Never> {
    let mut width = 0.0_f32;
    let mut height = 0.0_f32;

    let Ok(runs) = self.0.layout_runs();

    for run in runs {
      width = width.max(run.line_w);
      height = height.max(run.line_top + run.line_height);
    }

    let Ok(width_2) = toward_zero_u32(f64::from(width).ceil());
    let Ok(height_2) = toward_zero_u32(f64::from(height).ceil());

    Ok(Size {
      width: width_2,
      height: height_2,
    })
  }

  fn line_text(run: LayoutRun<'_>) -> Result<&str, Never> {
    let mut glyphs = run.glyphs.iter();
    let first = match glyphs.next() {
      Some(glyph) => glyph,
      None => return Ok(""),
    };
    let (from, past) = glyphs.fold((first.start, first.end), |(start, end), glyph| {
      (start.min(glyph.start), end.max(glyph.end))
    });
    let Ok(start) = index(from);
    let Ok(end) = index(past);
    Ok(match run.text.get(start..end) {
      Some(said) => said.trim_end(),
      None => "",
    })
  }

  pub fn wrapped(&self) -> Result<Vec<String>, Never> {
    let Ok(runs) = self.0.layout_runs();
    Ok(
      runs
        .map(|run| {
          let Ok(said) = Self::line_text(run);
          said.to_owned()
        })
        .collect(),
    )
  }

  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    allow(
      explicit047_no_captured_permission,
      reason = "thread_local::with only supplies its storage to the callback; the canvas stays exclusively borrowed for the synchronous drawing call"
    )
  )]
  pub fn draw(&self, canvas: &mut Canvas<'_>, at: Point<f64>, ink: Color) -> Result<(), Cannot> {
    TEXT.with(|held| {
      let mut held_2 = held
        .try_borrow_mut()
        .map_err(|_text_cache_in_use| Cannot::TextBusy)?;
      let system = held_2.get_or_insert_with(|| {
        let Ok(system) = TextSystem::new();

        system
      });
      self.draw_in(system, canvas, at, ink)
    })
  }

  fn draw_in(
    &self,
    system: &mut TextSystem,
    canvas: &mut Canvas<'_>,
    at: Point<f64>,
    ink: Color,
  ) -> Result<(), Cannot> {
    let Ok(grid) = RasterGrid::new(canvas.transform, at);
    let Ok(()) = system.prepare_grid(&grid);
    let Ok(stretch) = grid.stretch();
    let Ok(paint) = grid.paint();
    let Ok(direct_clip) = device_clip_bounds(&grid, canvas);
    let Ok(tint) = InkTint::of(ink);
    let Ok(simd) = Simd::detected();
    let context = GlyphDrawContext {
      grid: &grid,
      direct_clip,
      paint: &paint,
      tint,
      simd,
    };
    let Ok(runs) = self.0.layout_runs();

    for run in runs {
      'glyphs: for glyph in run.glyphs {
        let Ok(physical) = grid.place(&run, glyph);
        let glyph_origin = Point {
          x: physical.x,
          y: physical.y,
        };
        let key = (physical.cache_key, stretch);

        match system.surfaces.get(&key) {
          Ok(Some(cached)) => {
            draw_cached_glyph(cached.as_ref(), glyph_origin, &context, canvas)?;
            continue 'glyphs;
          }
          Ok(None) => {}
        }

        let painted = system.load_image(physical.cache_key, stretch)?;
        draw_cached_glyph(painted, glyph_origin, &context, canvas)?;
      }
    }

    Ok(())
  }
}

struct GlyphDrawContext<'a> {
  grid: &'a RasterGrid,
  direct_clip: Option<crate::raster::ClipBounds>,
  paint: &'a PixmapPaint,
  tint: InkTint,
  simd: Simd,
}

fn draw_cached_glyph(
  painted: Option<&Glyph>,
  glyph_origin: Point<i32>,
  context: &GlyphDrawContext<'_>,
  canvas: &mut Canvas<'_>,
) -> Result<(), Cannot> {
  let image = match painted {
    Some(image) => image,
    None => return Ok(()),
  };
  let position = Point {
    x: glyph_origin.x.within_limits_add(image.at.x),
    y: glyph_origin.y.within_limits_subtract(image.at.y),
  };

  match context.direct_clip {
    Some(clip) => {
      let Ok(()) = image.blit_device(context.simd, canvas, position, clip, context.tint);
      Ok(())
    }
    None => {
      let Ok(transform) = context.grid.bitmap_transform(position);
      image.draw(canvas, transform, context.paint, context.tint)
    }
  }
}

enum RasterGrid {
  Device {
    origin: Point<f32>,
    scale: Size<ScaleFactor>,
  },
  Affine {
    origin: Transform,
    scale: ScaleFactor,
  },
}

impl RasterGrid {
  fn new(transform: Transform, at: Point<f64>) -> Result<Self, Never> {
    let Ok(x) = narrow_f32(at.x);
    let Ok(y) = narrow_f32(at.y);
    let Ok(skew) = transform.has_skew();

    Ok(match skew {
      console_core_paths::HasSkewAnswer::No => {
        let mut origin = console_core_paths::Point { x, y };
        let Ok(()) = transform.map_point(&mut origin);

        Self::Device {
          origin: Point {
            x: origin.x,
            y: origin.y,
          },
          scale: Size {
            width: ScaleFactor(transform.sx),
            height: ScaleFactor(transform.sy),
          },
        }
      }
      console_core_paths::HasSkewAnswer::Yes => {
        let Ok(origin) = transform.pre_translate_by(console_core_paths::Point { x, y });
        let scale = transform.kx.hypot(transform.sy).ceil().max(1.0);

        Self::Affine {
          origin,
          scale: ScaleFactor(scale),
        }
      }
    })
  }

  fn place(&self, run: &LayoutRun<'_>, glyph: &LayoutGlyph) -> Result<PhysicalGlyph, Never> {
    match *self {
      Self::Device { origin, scale } => glyph.physical_on_device(
        Point {
          x: origin.x,
          y: run.line_y.mul_add(scale.height.0, origin.y),
        },
        scale,
      ),
      Self::Affine { scale, .. } => glyph.physical((0.0, run.line_y * scale.0), scale),
    }
  }

  fn stretch(&self) -> Result<GlyphStretch, Never> {
    match *self {
      Self::Device { scale, .. } => GlyphStretch::from_device_scale(scale),
      Self::Affine { .. } => Ok(GlyphStretch::ONE),
    }
  }

  fn scale_key(&self) -> Result<Size<u32>, Never> {
    let scale = match *self {
      Self::Device { scale, .. } => scale,
      Self::Affine { scale, .. } => Size {
        width: scale,
        height: scale,
      },
    };

    Ok(Size {
      width: scale.width.0.to_bits(),
      height: scale.height.0.to_bits(),
    })
  }

  fn paint(&self) -> Result<PixmapPaint, Never> {
    Ok(match self {
      Self::Device { .. } => PixmapPaint::default(),
      Self::Affine { .. } => PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
      },
    })
  }

  fn bitmap_transform(&self, at: Point<i32>) -> Result<Transform, Never> {
    match *self {
      Self::Device { .. } => {
        let Ok(x) = narrow_f32(f64::from(at.x));
        let Ok(y) = narrow_f32(f64::from(at.y));

        Transform::from_translation(console_core_paths::Point { x, y })
      }
      Self::Affine { origin, scale } => {
        let inverse = 1.0 / scale.0;
        let Ok(x) = narrow_f32(f64::from(at.x) / f64::from(scale.0));
        let Ok(y) = narrow_f32(f64::from(at.y) / f64::from(scale.0));
        let Ok(translated) = origin.pre_translate_by(console_core_paths::Point { x, y });

        translated.pre_scale_by(console_core_paths::ScaleFactors {
          x: inverse,
          y: inverse,
        })
      }
    }
  }
}

fn device_clip_bounds(
  grid: &RasterGrid,
  canvas: &Canvas<'_>,
) -> Result<Option<crate::raster::ClipBounds>, Never> {
  match grid {
    RasterGrid::Device { .. } => {}
    RasterGrid::Affine { .. } => return Ok(None),
  }

  match canvas.clip.as_ref() {
    Some(clip) => clip.exact_bounds(),
    None => {
      let Ok(width) = canvas.pixels.width();
      let Ok(height) = canvas.pixels.height();

      Ok(Some(crate::raster::ClipBounds {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
      }))
    }
  }
}

fn div_255(value: u16) -> Result<u8, Never> {
  let rounded = value.within_limits_add(128);
  let shifted = rounded
    .within_limits_add(rounded.wrapping_shr(8))
    .wrapping_shr(8);

  fitted::<u16, u8>(shifted)
}

fn blend_mask_pixel(
  destination: &mut [u8; 4],
  alpha: u8,
  opaque_tint: [u8; 4],
) -> Result<(), Never> {
  match alpha {
    0 => {}
    255 => *destination = opaque_tint,
    value => {
      let a = u16::from(value);
      let uncovered = 255_u16.within_limits_subtract(a);

      for (dst, src) in destination.iter_mut().zip(opaque_tint) {
        let Ok(s) = div_255(u16::from(src).within_limits_multiply(a));
        let Ok(d) = div_255(u16::from(*dst).within_limits_multiply(uncovered));
        *dst = s.within_limits_add(d);
      }
    }
  }

  Ok(())
}

fn tinted_mask_pixmap(coverage: &[u8], size: Size<u32>, tint: InkTint) -> Result<Pixmap, Cannot> {
  let Ok(bytes) = fitted::<_, u64>(coverage.len());
  let Ok(pixmap) = Pixmap::new(size.width, size.height);
  let mut surface = pixmap.ok_or(Cannot::Buffer {
    device: size,
    bytes,
  })?;
  let Ok(red) = tint.color.red();
  let Ok(green) = tint.color.green();
  let Ok(blue) = tint.color.blue();

  for (alpha, target) in coverage.iter().zip(
    ({
      let Ok(value) = surface.data_mut();
      value
    })
    .as_chunks_mut::<4>()
    .0,
  ) {
    let alpha_2 = u16::from(*alpha)
      .within_limits_multiply(u16::from(tint.alpha))
      .within_limits_add(127)
      .within_limits_divide(255);
    let Ok(alpha_3) = fitted::<_, u8>(alpha_2);
    let Ok(color_u8) = ColorU8::from_rgba(red, green, blue, alpha_3);
    let Ok(pixel) = crate::raster::buffer_pixel(color_u8);

    *target = pixel;
  }

  Ok(surface)
}

struct BlitBox {
  source_width: u32,
  src_x: u32,
  src_y: u32,
  dst_x: u32,
  dst_y: u32,
  copy_width: u32,
  copy_height: u32,
}

fn clip_blit_box(
  source_size: Size<u32>,
  at: Point<i32>,
  clip: crate::raster::ClipBounds,
) -> Result<Option<BlitBox>, Never> {
  let x0 = i64::from(at.x);
  let y0 = i64::from(at.y);
  let x1 = x0.within_limits_add(i64::from(source_size.width));
  let y1 = y0.within_limits_add(i64::from(source_size.height));
  let visible_left = x0.max(i64::from(clip.left));
  let visible_top = y0.max(i64::from(clip.top));
  let visible_right = x1.min(i64::from(clip.right));
  let visible_bottom = y1.min(i64::from(clip.bottom));

  match (
    visible_left.cmp(&visible_right),
    visible_top.cmp(&visible_bottom),
  ) {
    (std::cmp::Ordering::Less, std::cmp::Ordering::Less) => {}
    _ => return Ok(None),
  }

  let Ok(src_x) = fitted::<i64, u32>(visible_left.within_limits_subtract(x0));
  let Ok(src_y) = fitted::<i64, u32>(visible_top.within_limits_subtract(y0));
  let Ok(dst_x) = fitted::<i64, u32>(visible_left);
  let Ok(dst_y) = fitted::<i64, u32>(visible_top);
  let Ok(copy_width) = fitted::<i64, u32>(visible_right.within_limits_subtract(visible_left));
  let Ok(copy_height) = fitted::<i64, u32>(visible_bottom.within_limits_subtract(visible_top));

  Ok(Some(BlitBox {
    source_width: source_size.width,
    src_x,
    src_y,
    dst_x,
    dst_y,
    copy_width,
    copy_height,
  }))
}

fn blit_mask_span(
  simd: Simd,
  cov_span: &[u8],
  dst_span: &mut [[u8; 4]],
  tint: InkTint,
) -> Result<(), Never> {
  match tint.alpha {
    255 => {
      let Ok(()) = blit_mask_span_source_over_mask_bgra(simd, cov_span, dst_span, tint);
    }
    0 => {}
    tint_alpha => {
      for (dst, &cov) in dst_span.iter_mut().zip(cov_span) {
        let scaled = u16::from(cov)
          .within_limits_multiply(u16::from(tint_alpha))
          .within_limits_add(127)
          .within_limits_divide(255);
        let Ok(alpha) = fitted::<u16, u8>(scaled);
        let Ok(()) = blend_mask_pixel(dst, alpha, tint.opaque_pixel);
      }
    }
  }

  Ok(())
}

fn blit_mask_span_source_over_mask_bgra(
  simd: Simd,
  cov_span: &[u8],
  dst_span: &mut [[u8; 4]],
  tint: InkTint,
) -> Result<(), Never> {
  let Ok(written) = simd.source_over_mask_bgra(cov_span, tint.opaque_pixel, dst_span);
  let Ok(tail_at) = index(written);

  match (cov_span.get(tail_at..), dst_span.get_mut(tail_at..)) {
    (Some(cov_tail), Some(dst_tail)) => {
      for (dst, &alpha) in dst_tail.iter_mut().zip(cov_tail) {
        let Ok(()) = blend_mask_pixel(dst, alpha, tint.opaque_pixel);
      }
    }
    _ => {}
  }

  Ok(())
}

fn blit_mask_rows(
  simd: Simd,
  coverage: &[u8],
  region: &BlitBox,
  target_width: u32,
  dst_pixels: &mut [[u8; 4]],
  tint: InkTint,
) -> Result<(), Never> {
  for row in 0..region.copy_height {
    let src_start = u64::from(region.src_y.within_limits_add(row))
      .within_limits_multiply(u64::from(region.source_width))
      .within_limits_add(u64::from(region.src_x));
    let dst_start = u64::from(region.dst_y.within_limits_add(row))
      .within_limits_multiply(u64::from(target_width))
      .within_limits_add(u64::from(region.dst_x));
    let Ok(src_from) = index(src_start);
    let Ok(src_to) = index(src_start.within_limits_add(u64::from(region.copy_width)));
    let Ok(dst_from) = index(dst_start);
    let Ok(dst_to) = index(dst_start.within_limits_add(u64::from(region.copy_width)));

    match (
      coverage.get(src_from..src_to),
      dst_pixels.get_mut(dst_from..dst_to),
    ) {
      (Some(cov_span), Some(dst_span)) => {
        let Ok(()) = blit_mask_span(simd, cov_span, dst_span, tint);
      }
      _ => {}
    }
  }

  Ok(())
}

fn blit_color_rows(
  src_pixels: &[[u8; 4]],
  region: &BlitBox,
  target_width: u32,
  dst_pixels: &mut [[u8; 4]],
) -> Result<(), Never> {
  for row in 0..region.copy_height {
    let src_start = u64::from(region.src_y.within_limits_add(row))
      .within_limits_multiply(u64::from(region.source_width))
      .within_limits_add(u64::from(region.src_x));
    let dst_start = u64::from(region.dst_y.within_limits_add(row))
      .within_limits_multiply(u64::from(target_width))
      .within_limits_add(u64::from(region.dst_x));
    let Ok(src_from) = index(src_start);
    let Ok(src_to) = index(src_start.within_limits_add(u64::from(region.copy_width)));
    let Ok(dst_from) = index(dst_start);
    let Ok(dst_to) = index(dst_start.within_limits_add(u64::from(region.copy_width)));

    match (
      src_pixels.get(src_from..src_to),
      dst_pixels.get_mut(dst_from..dst_to),
    ) {
      (Some(src_span), Some(dst_span)) => {
        for (dst, src) in dst_span.iter_mut().zip(src_span) {
          let Ok(()) = over_premultiplied(dst, *src);
        }
      }
      _ => {}
    }
  }

  Ok(())
}

impl Glyph {
  fn blit_device(
    &self,
    simd: Simd,
    canvas: &mut Canvas<'_>,
    at: Point<i32>,
    clip: crate::raster::ClipBounds,
    tint: InkTint,
  ) -> Result<(), Never> {
    let Ok(target_width) = canvas.pixels.width();

    match &self.raster {
      GlyphRaster::Mask { coverage, size } => {
        let Ok(visible) = clip_blit_box(*size, at, clip);
        let region = match visible {
          Some(region) => region,
          None => return Ok(()),
        };
        let Ok(dst_bytes) = canvas.pixels.data_mut();
        let dst_pixels = dst_bytes.as_chunks_mut::<4>().0;

        blit_mask_rows(simd, coverage, &region, target_width, dst_pixels, tint)
      }
      GlyphRaster::Color { surface } => {
        let Ok(source_width) = surface.width();
        let Ok(source_height) = surface.height();
        let Ok(visible) = clip_blit_box(
          Size {
            width: source_width,
            height: source_height,
          },
          at,
          clip,
        );
        Self::blit_device_for_color(canvas, target_width, surface, visible)
      }
    }
  }

  fn blit_device_for_color(
    canvas: &mut Canvas<'_>,
    target_width: u32,
    surface: &Pixmap,
    visible: Option<BlitBox>,
  ) -> Result<(), Never> {
    let region = match visible {
      Some(region) => region,
      None => return Ok(()),
    };
    let Ok(src_bytes) = surface.data();
    let Ok(dst_bytes) = canvas.pixels.data_mut();
    let src_pixels = src_bytes.as_chunks::<4>().0;
    let dst_pixels = dst_bytes.as_chunks_mut::<4>().0;

    blit_color_rows(src_pixels, &region, target_width, dst_pixels)
  }

  fn draw(
    &self,
    canvas: &mut Canvas<'_>,
    transform: Transform,
    paint: &PixmapPaint,
    tint: InkTint,
  ) -> Result<(), Cannot> {
    match &self.raster {
      GlyphRaster::Mask { coverage, size } => {
        let surface = tinted_mask_pixmap(coverage, *size, tint)?;
        let Ok(()) = draw_pixmap_clipped(&surface, canvas, transform, paint);

        Ok(())
      }
      GlyphRaster::Color { surface } => {
        let Ok(()) = draw_pixmap_clipped(surface, canvas, transform, paint);

        Ok(())
      }
    }
  }
}

enum DrawClipAction<'a> {
  Draw(Option<&'a console_core_path_rasterizer::Mask>),
  Skip,
}

fn clip_mask_for_surface<'a>(
  clip: &'a mut crate::raster::ClipMask,
  surface: console_core_path_rasterizer::PixmapRef<'_>,
  transform: Transform,
) -> Result<DrawClipAction<'a>, Never> {
  let Ok(wide) = surface.width();
  let Ok(tall) = surface.height();
  let Ok(width) = narrow_f32(f64::from(wide));
  let Ok(height) = narrow_f32(f64::from(tall));
  let Ok(rectangle) = FloatRectangle::from_xywh(0.0, 0.0, width, height);

  match rectangle {
    Some(bounds) => {
      let Ok(coverage) = clip.coverage_for(bounds, transform);

      match coverage {
        crate::raster::ClipCoverage::WithinOpaque => Ok(DrawClipAction::Draw(None)),
        crate::raster::ClipCoverage::Outside => Ok(DrawClipAction::Skip),
        crate::raster::ClipCoverage::NeedsMask => {
          let Ok(built) = clip.ensure_mask();

          Ok(DrawClipAction::Draw(built))
        }
      }
    }
    None => {
      let Ok(built) = clip.ensure_mask();

      Ok(DrawClipAction::Draw(built))
    }
  }
}

fn draw_pixmap_clipped(
  pixmap: &Pixmap,
  canvas: &mut Canvas<'_>,
  transform: Transform,
  paint: &PixmapPaint,
) -> Result<(), Never> {
  let Ok(surface) = pixmap.as_ref();
  let mask = match canvas.clip.as_mut() {
    Some(clip) => {
      let Ok(action) = clip_mask_for_surface(clip, surface, transform);

      match action {
        DrawClipAction::Draw(mask) => mask,
        DrawClipAction::Skip => return Ok(()),
      }
    }
    None => None,
  };

  canvas
    .pixels
    .draw_pixmap(0, 0, surface, paint, transform, mask)
}

fn icon_family(db: &Database) -> Result<String, Never> {
  let Ok(faces) = db.faces();
  let best = faces
    .flat_map(|face| face.families.iter())
    .flat_map(|(name, _language)| {
      let priority = match name.as_str() {
        ICONS => Some(0_u8),
        "Symbols Nerd Font Mono" => Some(1),
        other => match (
          other.ends_with(" Nerd Font Mono"),
          other.ends_with(" Nerd Font"),
        ) {
          (true, _) => Some(2),
          (false, true) => Some(3),
          (false, false) => None,
        },
      };

      priority.map(|rank| (rank, name))
    })
    .min();

  icon_family_with_best(best)
}

fn icon_family_with_best(best: Option<(u8, &String)>) -> Result<String, Never> {
  Ok(match best {
    Some((_rank, family)) => family.clone(),
    None => ICONS.to_owned(),
  })
}

impl TextSystem {
  fn new() -> Result<Self, Never> {
    LocalFontEnvironment::run(|environment: &mut LocalFontEnvironment| {
      Self::new_with(environment)
    })
  }

  fn new_with(environment: &mut impl FontEnvironment) -> Result<Self, Never> {
    let Ok(fonts) = FontSystem::new().run(environment);

    Self::with_fonts(fonts)
  }

  fn with_fonts(mut fonts: FontSystem) -> Result<Self, Never> {
    let Ok(()) = fonts.reuse_shaped_words();
    let Ok(glyphs) = GlyphCache::new();
    let Ok(db) = fonts.db();
    let Ok(icon_family) = icon_family(db);
    let layouts = (0..LAYOUT_SLOTS).map(|_| None).collect();
    let Ok(surfaces) = Recent::new(IMAGE_GENERATION_BYTES);
    let Ok(ink_bounds) = Recent::new(INK_GENERATION_BYTES);

    Ok(Self {
      fonts,
      icon_family,
      glyphs,
      surfaces,
      ink_bounds,
      raster_scales: Vec::new(),
      layouts,
      metrics: Vec::new(),
      #[cfg(test)]
      layout_builds: 0,
    })
  }

  fn prepare_grid(&mut self, grid: &RasterGrid) -> Result<(), Never> {
    let Ok(key) = grid.scale_key();

    match console_core_computer_concepts::Membership::from(self.raster_scales.contains(&key)) {
      console_core_computer_concepts::Membership::Included => return Ok(()),
      console_core_computer_concepts::Membership::Excluded => {}
    }

    let Ok(count) = fitted::<_, u8>(self.raster_scales.len());

    match count.cmp(&CACHED_RASTER_SCALES) {
      std::cmp::Ordering::Less => {
        self.raster_scales.push(key);
        self.raster_scales.sort_unstable();
      }
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => {
        let Ok(glyphs) = GlyphCache::new();
        let Ok(surfaces) = Recent::new(IMAGE_GENERATION_BYTES);
        self.glyphs = glyphs;
        self.surfaces = surfaces;
        self.raster_scales.clear();
        self.raster_scales.push(key);
      }
    }

    Ok(())
  }

  fn load_image(
    &mut self,
    key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<&Glyph>, Cannot> {
    let cached = self.surfaces.insert_miss(
      (key, stretch),
      (&mut self.glyphs, &mut self.fonts),
      |(glyphs, fonts)| {
        let Ok(image) = glyphs.get_stretched_image_uncached(fonts, key, stretch);

        raster_image(image)
      },
      image_cost,
    )?;

    Ok(cached.as_ref())
  }

  fn ink_bounds(&mut self, key: CacheKey) -> Result<Option<InkBounds>, Never> {
    match self.ink_bounds.get(&key) {
      Ok(Some(bounds)) => return Ok(*bounds),
      Ok(None) => {}
    }

    let Ok(bounds) = self.ink_bounds.insert_miss::<_, Never>(
      key,
      (&mut self.glyphs, &mut self.fonts),
      |(glyphs, fonts)| {
        let Ok(image) = glyphs.get_image_uncached(fonts, key);

        Ok(image.map(|glyph| {
          let Ok(height) = fitted::<u32, i32>(glyph.placement.height);

          (glyph.placement.top, height)
        }))
      },
      |_| Ok(RASTER_ENTRY_BYTES),
    );

    Ok(*bounds)
  }
}

fn image_cost(value: &Option<Glyph>) -> Result<u64, Never> {
  let pixels = match value {
    Some(glyph) => match &glyph.raster {
      GlyphRaster::Mask { coverage, .. } => {
        let Ok(bytes) = fitted::<_, u64>(coverage.len());

        bytes
      }
      GlyphRaster::Color { surface } => {
        let Ok(data) = surface.data();
        let Ok(bytes) = fitted::<_, u64>(data.len());

        bytes
      }
    },
    None => 0,
  };

  Ok(RASTER_ENTRY_BYTES.within_limits_add(pixels))
}

fn raster_image(
  image: Option<console_core_text_layout::GlyphImage>,
) -> Result<Option<Glyph>, Cannot> {
  let image_3 = match image {
    Some(image_2) => image_2,
    None => return Ok(None),
  };

  match (image_3.placement.width, image_3.placement.height) {
    (0, _) | (_, 0) => return Ok(None),
    (1.., 1..) => {}
  }

  let at = Point {
    x: image_3.placement.left,
    y: image_3.placement.top,
  };

  match image_3.content {
    GlyphContent::Mask => Ok(Some(Glyph {
      raster: GlyphRaster::Mask {
        coverage: image_3.data,
        size: Size {
          width: image_3.placement.width,
          height: image_3.placement.height,
        },
      },
      at,
    })),
    GlyphContent::Color => {
      let Ok(bytes) = fitted::<_, u64>(image_3.data.len());
      let Ok(pixmap) = Pixmap::new(image_3.placement.width, image_3.placement.height);
      let mut surface = pixmap.ok_or(Cannot::Buffer {
        device: Size {
          width: image_3.placement.width,
          height: image_3.placement.height,
        },
        bytes,
      })?;

      for (source, target) in image_3.data.as_chunks::<4>().0.iter().zip(
        ({
          let Ok(value) = surface.data_mut();
          value
        })
        .as_chunks_mut::<4>()
        .0,
      ) {
        let [red, green, blue, alpha] = *source;
        let Ok(color_u8) = ColorU8::from_rgba(red, green, blue, alpha);
        let Ok(pixel) = crate::raster::buffer_pixel(color_u8);

        *target = pixel;
      }

      Ok(Some(Glyph {
        raster: GlyphRaster::Color { surface },
        at,
      }))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
  use console_core_path_rasterizer::Transform;

  struct CacheProbe {
    key: u32,
    fallback: u32,
  }

  fn fetch_value(cache: &mut Recent<u32, u32>, probe: CacheProbe) -> Result<u32, Never> {
    match cache.get(&probe.key) {
      Ok(Some(found)) => Ok(*found),
      Ok(None) => {
        let Ok(inserted) =
          cache.insert_miss::<_, Never>(probe.key, probe.fallback, Ok, |_: &u32| Ok(1));

        Ok(*inserted)
      }
    }
  }

  #[test]
  fn the_raster_cache_keeps_reused_entries_and_discards_old_ones() {
    let Ok(mut cache) = Recent::new(2);

    for key in [1, 2, 3] {
      let Ok(_entry) = fetch_value(&mut cache, CacheProbe { key, fallback: key });
    }

    let Ok(reused) = fetch_value(
      &mut cache,
      CacheProbe {
        key: 1,
        fallback: 100,
      },
    );
    assert_eq!(reused, 1);
    let Ok(_entry) = fetch_value(
      &mut cache,
      CacheProbe {
        key: 4,
        fallback: 4,
      },
    );
    let Ok(expired) = fetch_value(
      &mut cache,
      CacheProbe {
        key: 2,
        fallback: 200,
      },
    );
    assert_eq!(expired, 200);
    let Ok(reused_again) = fetch_value(
      &mut cache,
      CacheProbe {
        key: 1,
        fallback: 100,
      },
    );
    assert_eq!(reused_again, 1);
  }

  fn fixture_fonts() -> Result<FontCatalogue, Never> {
    let Ok(mut database) = Database::new();
    let Ok(()) = database.load_font_data(
      include_bytes!("../../console-core-text-layout/fonts/NotoSans-Regular.ttf").to_vec(),
    );
    let Ok(fonts) = FontSystem::new_with_locale_and_db(String::from("en-US"), database);
    Ok(FontCatalogue(fonts))
  }

  #[test]
  fn first_line_matches_wrapping_at_cluster_and_paragraph_boundaries() {
    let Ok(catalogue) = fixture_fonts();
    let Ok(()) = catalogue.use_on_draw_thread();
    let font = Font {
      family: "Noto Sans".to_owned(),
      height: 15,
    };

    for said in [
      "",
      "  ",
      "office  file",
      "áb    c",
      "مرحبا 123",
      "First\r\nSecond",
      "\nNext",
    ] {
      for width in [1, 21, 60, u32::MAX] {
        let run = Run {
          said,
          weight: Weight::Plain,
          width,
        };
        let Ok(lines) = wrapped(run, &font);
        let Ok(first) = first_line(run, &font);
        assert_eq!(first, lines.into_iter().next(), "{said:?} at {width}");
      }
    }
  }

  #[test]
  fn metrics_match_fresh_queries_across_fonts_sizes_styles_and_eviction() {
    let Ok(catalogue) = fixture_fonts();
    let mut fonts = catalogue.0;
    let mut recent = Vec::new();

    for name in ["Noto Sans", "Missing family"] {
      for height in [0, 13, 22, 16, 13] {
        for style in [Style::Normal, Style::Italic] {
          for weight in [
            console_core_text_layout::Weight::NORMAL,
            console_core_text_layout::Weight::BOLD,
          ] {
            let Ok(reference) =
              FaceMetrics::measure(&mut fonts, Family::Name(name), height, weight, style);
            let Ok(current) =
              FaceMetrics::lookup(&mut recent, &mut fonts, name, height, (weight, style));
            assert_eq!(current, reference);
            assert!(matches!(recent.len(), 1..=8));
          }
        }
      }
    }
  }

  #[test]
  fn measurement_and_paint_share_one_shape_until_the_catalogue_changes()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(catalogue) = fixture_fonts();
    let Ok(()) = catalogue.use_on_draw_thread();
    let font = Font {
      family: String::from("Noto Sans"),
      height: 13,
    };
    let words = Text {
      at: Point { x: 4, y: 1 },
      width: 96,
      said: String::from("Settings"),
      weight: Weight::Plain,
      font: font.clone(),
      ink: console_core_color::Oklch::WHITE,
    };
    let run = Run {
      said: &words.said,
      weight: words.weight,
      width: words.width,
    };
    let Ok(first) = layout(&words.said, &font, words.weight, words.width);
    let ink = first.vertical_ink_bounds()?;
    let Ok(measured) = first.measured();
    assert_eq!(measure_text(run, &font), Ok(measured));
    assert_eq!(wrapped(run, &font), first.wrapped());
    assert_eq!(measure_with_ink(run, &font), Ok((measured, ink)));
    let Ok(transform) = Transform::identity();
    let size = Size {
      width: 100,
      height: 24,
    };
    let mut pixels = [0; 100 * 24 * 4];
    let mut canvas = Canvas::new(&mut pixels, size, transform)?;
    paint(&mut canvas, &words, Color::BLACK)?;
    drop(canvas);
    let mut reference = [0; 100 * 24 * 4];
    let mut direct = Canvas::new(&mut reference, size, transform)?;
    first.draw(&mut direct, Point { x: 4.0, y: 1.0 }, Color::BLACK)?;
    drop(direct);
    assert_eq!(pixels, reference);
    assert!(pixels.iter().any(|byte| *byte != 0));
    let Ok(builds) = with_system((), |(), system| Ok(system.layout_builds));
    assert_eq!(builds, 2, "one reference and one shared layout");

    let Ok(replacement) = fixture_fonts();
    let Ok(()) = replacement.use_on_draw_thread();
    let Ok(()) = with_system((), |(), system| {
      assert_eq!(system.metrics.len(), 0);
      assert_eq!(system.layouts.iter().flatten().count(), 0);
      Ok(())
    });
    Ok(())
  }

  #[test]
  fn collisions_never_substitute_a_different_run_and_long_labels_bypass_the_cache()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(catalogue) = fixture_fonts();
    let Ok(mut system) = TextSystem::with_fonts(catalogue.0);
    let font = Font {
      family: String::from("Noto Sans"),
      height: 12,
    };
    let run = Run {
      said: "One two three",
      weight: Weight::Plain,
      width: 80,
    };
    let request = LayoutRequest { run, font: &font };
    let Ok(slot) = request.slot();
    let target = slot.ok_or("short label needs a slot")?;
    let Ok(at) = index(target);
    let Ok(original) = build_layout(&mut system, run, &font, Style::Normal);
    let Ok(wrong) = build_layout(&mut system, Run { width: 12, ..run }, &font, Style::Normal);
    assert_ne!(original.measured(), wrong.measured());
    let target_slot = system.layouts.get_mut(at).ok_or("missing target")?;
    *target_slot = Some(CachedLayout {
      said: run.said.to_owned(),
      font: font.clone(),
      weight: run.weight,
      width: 12,
      layout: wrong,
    });
    let Ok(correct) = system.with_layout(request, (), |(), layout, _| layout.measured());
    assert_eq!(original.measured(), Ok(correct));
    let Ok(limit) = index(CACHEABLE_TEXT_BYTES);
    let boundary = "a".repeat(limit);
    let oversized = format!("{boundary}b");
    let short = LayoutRequest {
      run: Run {
        said: &boundary,
        ..run
      },
      ..request
    };
    let long = LayoutRequest {
      run: Run {
        said: &oversized,
        ..run
      },
      ..request
    };
    let Ok(boundary_slot) = short.slot();
    assert!(boundary_slot.is_some());
    assert_eq!(long.slot(), Ok(None));
    let Ok(_measured) = system.with_layout(long, (), |(), layout, _| layout.measured());
    assert_eq!(system.layouts.iter().flatten().count(), 1);
    Ok(())
  }

  #[test]
  fn drawing_reports_a_borrowed_text_cache() -> Result<(), Box<dyn std::error::Error>> {
    let font = Font {
      family: String::from("Noto Sans"),
      height: 12,
    };
    let Ok(layout) = layout("text", &font, Weight::Plain, 16);
    let Ok(transform) = Transform::identity();

    TEXT.with(|held| {
      let mut pixels = [0; 4];
      let mut canvas = Canvas::new(
        &mut pixels,
        Size {
          width: 1,
          height: 1,
        },
        transform,
      )?;
      let _borrowed = held.try_borrow_mut()?;
      let drawn = layout.draw(&mut canvas, Point { x: 0.0, y: 0.0 }, Color::BLACK);

      assert!(matches!(drawn, Err(Cannot::TextBusy)));

      Ok(())
    })
  }

  #[test]
  fn fractional_frames_composite_the_device_mask_without_resampling()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(catalogue) = fixture_fonts();
    let Ok(mut system) = TextSystem::with_fonts(catalogue.0);
    let font = Font {
      family: String::from("Noto Sans"),
      height: 13,
    };
    let run = Run {
      said: "H",
      width: 40,
      weight: Weight::Plain,
    };
    let Ok(layout) = build_layout(&mut system, run, &font, Style::Normal);
    let Ok(mut runs) = layout.0.layout_runs();
    let line = runs.next().ok_or("the fixture must lay out a line")?;
    let glyph = line
      .glyphs
      .first()
      .ok_or("the fixture must shape a glyph")?;
    let device = Size {
      width: 64,
      height: 64,
    };

    for (sx, sy) in [
      (0.75, 0.75),
      (1.25, 1.25),
      (1.5, 1.47),
      (2.5, 2.5),
      (3.0, 3.0),
    ] {
      let transform = Transform {
        sx,
        sy,
        tx: 0.25,
        ty: 0.125,
        ..Transform::default()
      };
      let at = Point { x: 1.5, y: 2.75 };
      let mut bytes = [0; 64 * 64 * 4];
      let mut canvas = Canvas::new(&mut bytes, device, transform)?;
      layout.draw_in(&mut system, &mut canvas, at, Color::BLACK)?;
      drop(canvas);
      let sample = MaskSample {
        glyph,
        origin: Point { x: 1.5, y: 2.75 },
        line_y: LogicalBaseline(line.line_y),
        transform,
      };
      let image = sample.rasterize(&mut system)?;
      let actual = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel.get(3).copied());
      let expected = (0..64).flat_map(|y| (0..64).map(move |x| Point { x, y }));

      for (alpha, point) in actual.zip(expected) {
        let Ok(cover) = image.at(point);

        assert_eq!(alpha, Some(cover), "device pixel {point:?} at {sx}x{sy}");
      }
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the baseline is in logical pixels and uses the precision of the font layout"
    )
  )]
  struct LogicalBaseline(f32);

  struct MaskSample<'a> {
    glyph: &'a LayoutGlyph,
    origin: Point<f32>,
    line_y: LogicalBaseline,
    transform: Transform,
  }

  impl MaskSample<'_> {
    fn rasterize<'a>(
      &self,
      system: &'a mut TextSystem,
    ) -> Result<SampleImage<'a>, Box<dyn std::error::Error>> {
      let glyph = self.glyph;
      let Transform { sx, sy, tx, ty, .. } = self.transform;
      let x = (glyph.x + glyph.font_size * glyph.x_offset + self.origin.x) * sx + tx;
      let baseline = ((self.line_y.0 + self.origin.y) * sy + ty).round();
      let y = baseline + (glyph.y - glyph.font_size * glyph.y_offset) * sy;
      let Ok((key, device_x, device_y)) = CacheKey::new(
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size * sy,
        (x, y),
        glyph.font_weight,
        glyph.cache_key_flags,
      );
      let Ok(stretch) = GlyphStretch::from_device_scale(Size {
        width: ScaleFactor(sx),
        height: ScaleFactor(sy),
      });
      let Ok(image) = system
        .glyphs
        .get_stretched_image(&mut system.fonts, key, stretch);
      let mask = image.as_ref().ok_or("a mask for the fixture glyph")?;
      assert_eq!(mask.content, GlyphContent::Mask);
      assert!(mask.data.iter().any(|cover| *cover != 0));

      Ok(SampleImage {
        top_left: Point {
          x: device_x.within_limits_add(mask.placement.left),
          y: device_y.within_limits_subtract(mask.placement.top),
        },
        mask,
      })
    }
  }

  struct SampleImage<'a> {
    top_left: Point<i32>,
    mask: &'a console_core_text_layout::GlyphImage,
  }

  impl SampleImage<'_> {
    fn at(&self, point: Point<i32>) -> Result<u8, Never> {
      let column = u32::try_from(point.x.within_limits_subtract(self.top_left.x));
      let row = u32::try_from(point.y.within_limits_subtract(self.top_left.y));
      let (x, y) = match (column, row) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(_left_of_mask), _) => return Ok(0),
        (_, Err(_above_mask)) => return Ok(0),
      };

      let bounds = self.mask.placement;
      let (x_2, y_2) = match (
        console_core_arithmetic::checked_in(x, 0..bounds.width),
        console_core_arithmetic::checked_in(y, 0..bounds.height),
      ) {
        (Ok(column_2), Ok(row_2)) => (column_2, row_2),
        (Err(_out_of_range), _) | (_, Err(_out_of_range)) => return Ok(0),
      };

      let Ok(offset) = index(
        y_2
          .within_limits_multiply(self.mask.placement.width)
          .within_limits_add(x_2),
      );

      Ok(match self.mask.data.get(offset) {
        Some(&sample) => sample,
        None => 0,
      })
    }
  }
}
