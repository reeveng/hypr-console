//! Compare complete raster fixtures and sample the interiors of composited PDF shapes.
//! Edge antialiasing can vary between rasterizers.

use std::io::Cursor;

use console_core_path_rasterizer::{
  FillRule, FloatRectangle, Paint, PathBuilder, Pixmap, Transform,
};
use console_core_portable_document_rasterizer::{
  ScaleFactor, console_core_portable_document_interpreter::InterpreterSettings,
  console_core_portable_document_syntax::Pdf, render_pdf,
};
use console_core_scalable_vector_graphics::{Options, Tree};

type Failure = Box<dyn std::error::Error>;

#[derive(Debug)]
enum GoldenMismatch {
  Dimensions {
    rendered: (u32, u32),
    expected: (u32, u32),
  },
  Format(png::ColorType, png::BitDepth),
  Pixels,
}

impl std::fmt::Display for GoldenMismatch {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Dimensions { rendered, expected } => {
        write!(out, "rendered {rendered:?}, expected {expected:?}")
      }
      Self::Format(color, depth) => {
        write!(out, "expected 8-bit RGBA, got {color:?} at {depth:?}")
      }
      Self::Pixels => out.write_str("rendered pixels differ from the golden image"),
    }
  }
}

impl std::error::Error for GoldenMismatch {}

fn compare_image(canvas: &Pixmap, png: &[u8]) -> Result<(), Failure> {
  let Ok(width) = canvas.width();
  let Ok(height) = canvas.height();
  let Ok(rgba) = canvas.data();
  let mut decoder = png::Decoder::new(Cursor::new(png)).read_info()?;
  let mut expected = [0; 16 * 16 * 4];
  let info = decoder.next_frame(&mut expected)?;
  compare_frame((width, height), rgba, &expected, &info).map_err(Failure::from)
}

fn compare_frame(
  rendered: (u32, u32),
  rgba: &[u8],
  expected: &[u8],
  info: &png::OutputInfo,
) -> Result<(), GoldenMismatch> {
  let dimensions = (info.width, info.height);

  match (info.color_type, info.bit_depth) {
    (png::ColorType::Rgba, png::BitDepth::Eight) => {}
    (color, depth) => return Err(GoldenMismatch::Format(color, depth)),
  }

  match (
    rendered == dimensions,
    expected.get(..info.buffer_size()) == Some(rgba),
  ) {
    (false, _) => Err(GoldenMismatch::Dimensions {
      rendered,
      expected: dimensions,
    }),
    (true, false) => Err(GoldenMismatch::Pixels),
    (true, true) => Ok(()),
  }
}

#[test]
fn path_fill_matches_its_golden_image() -> Result<(), Failure> {
  let Ok(created) = Pixmap::new(16, 16);
  let mut canvas = created.ok_or("missing canvas")?;
  let Ok(geometry) = FloatRectangle::from_xywh(2.0, 4.0, 12.0, 8.0);
  let rect = geometry.ok_or("invalid rectangle")?;
  let Ok(path) = PathBuilder::from_rect(rect);
  let mut paint = Paint::default();
  let Ok(()) = paint.set_color_rgba8(0, 96, 128, 255);
  let Ok(transform) = Transform::identity();
  let Ok(()) = canvas.fill_path(&path, &paint, FillRule::Winding, transform, None);
  compare_image(&canvas, include_bytes!("../fixtures/path.png"))
}

#[test]
fn svg_transparency_matches_its_golden_image() -> Result<(), Failure> {
  let tree = Tree::from_data(include_bytes!("../fixtures/paint.svg"), &Options::default())?;
  let Ok(created) = Pixmap::new(16, 16);
  let mut canvas = created.ok_or("missing canvas")?;
  let Ok(mut target) = canvas.as_mut();
  let Ok(transform) = Transform::identity();
  console_core_scalable_vector_graphics_rasterizer::render(&tree, transform, &mut target);
  compare_image(&canvas, include_bytes!("../fixtures/svg.png"))
}

fn render_single_page(bytes: &[u8]) -> Result<Pixmap, Failure> {
  let pdf = Pdf::new(bytes.to_vec()).map_err(|fault| format!("PDF load failed: {fault:?}"))?;
  let rendered = render_pdf(&pdf, ScaleFactor(1.0), InterpreterSettings::default(), None)?;
  let [canvas] = <[Pixmap; 1]>::try_from(rendered)
    .map_err(|pages| format!("expected one PDF page, got {}", pages.len()))?;
  Ok(canvas)
}

#[test]
fn pdf_page_matches_its_golden_image() -> Result<(), Failure> {
  let canvas = render_single_page(include_bytes!("../fixtures/paint.pdf"))?;
  compare_image(&canvas, include_bytes!("../fixtures/pdf.png"))
}

#[test]
fn pdf_compositing_preserves_masks_images_and_patterns() -> Result<(), Failure> {
  let canvas = render_single_page(include_bytes!("../fixtures/pdf-compositing.pdf"))?;

  for (region, x, y, expected) in [
    ("red backdrop", 10, 117, [255, 0, 0, 255]),
    ("half-opacity multiply", 30, 97, [127, 0, 0, 255]),
    ("translucent blue", 50, 77, [127, 127, 255, 255]),
    ("inside clip", 70, 117, [0, 255, 0, 255]),
    ("outside clip", 82, 122, [255; 4]),
    ("luminosity mask", 100, 57, [127, 127, 127, 255]),
    ("outside mask", 86, 57, [255; 4]),
    ("image top left", 92, 95, [255, 0, 0, 255]),
    ("image top right", 110, 95, [0, 255, 0, 255]),
    ("image bottom left", 100, 107, [0, 0, 255, 255]),
    ("image bottom right", 112, 107, [0, 0, 0, 255]),
    ("pattern start", 17, 29, [0, 0, 255, 255]),
    ("pattern gap", 21, 29, [255; 4]),
    ("pattern repeat", 25, 29, [0, 0, 255, 255]),
    ("even-odd fill", 90, 17, [26, 128, 77, 255]),
    ("even-odd hole", 100, 17, [255; 4]),
  ] {
    let Ok(sample) = canvas.pixel(x, y);
    let pixel = sample.ok_or("point outside PDF page")?;
    let Ok(red) = pixel.red();
    let Ok(green) = pixel.green();
    let Ok(blue) = pixel.blue();
    let Ok(alpha) = pixel.alpha();
    assert_eq!(
      [red, green, blue, alpha],
      expected,
      "{region} at ({x}, {y})"
    );
  }

  Ok(())
}
