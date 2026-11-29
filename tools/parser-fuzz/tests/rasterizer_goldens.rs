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

fn compare_image(size: (u32, u32), rgba: &[u8], png: &[u8]) -> Result<(), Failure> {
  let mut decoder = png::Decoder::new(Cursor::new(png)).read_info()?;
  let output_size = decoder.output_buffer_size().ok_or("invalid golden size")?;
  let mut expected = vec![0; output_size];
  let info = decoder.next_frame(&mut expected)?;
  let pixels = expected
    .get(..info.buffer_size())
    .ok_or("invalid golden frame size")?;
  assert_eq!(size, (info.width, info.height));
  assert_eq!(info.color_type, png::ColorType::Rgba);
  assert_eq!(rgba, pixels);

  Ok(())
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
  let Ok(width) = canvas.width();
  let Ok(height) = canvas.height();
  let Ok(pixels) = canvas.data();

  compare_image(
    (width, height),
    pixels,
    include_bytes!("../fixtures/path.png"),
  )
}

#[test]
fn svg_transparency_matches_its_golden_image() -> Result<(), Failure> {
  let tree = Tree::from_data(include_bytes!("../fixtures/paint.svg"), &Options::default())?;
  let Ok(created) = Pixmap::new(16, 16);
  let mut canvas = created.ok_or("missing canvas")?;
  let Ok(mut target) = canvas.as_mut();
  let Ok(transform) = Transform::identity();
  console_core_scalable_vector_graphics_rasterizer::render(&tree, transform, &mut target);
  let Ok(width) = canvas.width();
  let Ok(height) = canvas.height();
  let Ok(pixels) = canvas.data();

  compare_image(
    (width, height),
    pixels,
    include_bytes!("../fixtures/svg.png"),
  )
}

#[test]
fn pdf_page_matches_its_golden_image() -> Result<(), Failure> {
  let pdf = Pdf::new(include_bytes!("../fixtures/paint.pdf").to_vec())
    .map_err(|fault| format!("PDF load failed: {fault:?}"))?;
  let rendered = render_pdf(&pdf, ScaleFactor(1.0), InterpreterSettings::default(), None)
    .map_err(|fault| format!("PDF render failed: {fault:?}"))?;
  let canvas = match rendered.as_slice() {
    [canvas] => canvas,
    [] | [_, _, ..] => return Err("expected one PDF page".into()),
  };

  compare_image(
    (u32::from(canvas.width()), u32::from(canvas.height())),
    canvas.data_as_u8_slice(),
    include_bytes!("../fixtures/pdf.png"),
  )
}
