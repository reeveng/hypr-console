//! Mermaid blocks in a Markdown note, rendered through the maintained native
//! parser and SVG libraries. Previewing never writes back to the source.

use console_core_time::Duration;

use console_core_geometry::Size;
use console_core_markdown::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use console_core_never::Never;
use console_core_number_conversion::{fitted, whole_u32};
use console_panel_user_interface::ui::shapes::Pixels;
use merman::svg::SvgPipeline;
use merman::{OperationControl, RenderOutput, RenderRequest, Renderer, SvgRequest};

const LONGEST: u32 = 50_000;

const LARGEST: u32 = 2048;

#[derive(Debug)]
pub enum DiagramError {
  TooLong,
  Render(Box<merman::RenderError>),
  Svg(console_core_scalable_vector_graphics::Error),
  NoDiagram,
  NoPixels,
}

impl std::fmt::Display for DiagramError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      DiagramError::TooLong => write!(
        to,
        "This diagram is longer than {LONGEST} characters. Shorten it to preview it."
      ),
      DiagramError::Render(fault) => write!(to, "This diagram could not be drawn: {fault}"),
      DiagramError::Svg(fault) => write!(to, "This diagram could not be displayed: {fault}"),
      DiagramError::NoDiagram => write!(
        to,
        "There is no Mermaid diagram in this block. Return to editing to add one."
      ),
      DiagramError::NoPixels => write!(to, "There is not enough room to draw this diagram."),
    }
  }
}

impl std::error::Error for DiagramError {}

pub fn sources(text: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();
  let mut source = None::<String>;

  for event in Parser::new(text) {
    match event {
      Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
        source = match info.split_whitespace().next() {
          Some("mermaid") => Some(String::new()),
          Some(_) | None => None,
        };
      }
      Event::Text(text_2) => match &mut source {
        Some(block) => block.push_str(&text_2),
        None => {}
      },
      Event::End(TagEnd::CodeBlock) => match source.take() {
        Some(block) => found.push(block),
        None => {}
      },
      Event::Start(_)
      | Event::End(_)
      | Event::Code(_)
      | Event::InlineMath(_)
      | Event::DisplayMath(_)
      | Event::Html(_)
      | Event::InlineHtml(_)
      | Event::FootnoteReference(_)
      | Event::SoftBreak
      | Event::HardBreak
      | Event::Rule
      | Event::TaskListMarker(_) => {}
    }
  }

  Ok(found)
}

pub fn drawn(source: &str, within: Size<u32>) -> Result<Pixels, DiagramError> {
  let Ok(long) = fitted::<_, u32>(source.chars().count());

  match long.cmp(&LONGEST) {
    core::cmp::Ordering::Greater => return Err(DiagramError::TooLong),
    core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
  }

  let request = SvgRequest {
    pipeline: Some(SvgPipeline::resvg_safe()),
    ..SvgRequest::default()
  };
  let control = OperationControl::new().with_deadline(Duration::from_secs(2));
  let output = Renderer::new()
    .render(RenderRequest::svg(source, control, request))
    .map_err(|fault| DiagramError::Render(Box::new(fault)))?;

  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "RenderOutput is a foreign non_exhaustive enum without an SVG accessor; this SVG request rejects every other output format"
    )
  )]
  let svg = match output {
    RenderOutput::Svg(Some(svg)) => svg,
    _ => return Err(DiagramError::NoDiagram),
  };

  rasterized(svg.svg(), within)
}

pub fn embedded(url: &str, within: Size<u32>) -> Result<Pixels, DiagramError> {
  let (header, encoded) = url.split_once(',').ok_or(DiagramError::NoPixels)?;

  match header {
    "data:image/svg+xml;base64" => {
      let Ok(size) = fitted::<_, u32>(encoded.len());

      match size {
        1..=16_777_216 => {}
        _ => return Err(DiagramError::NoPixels),
      }

      let bytes = console_core_bytes::base64::decode_to_vec(encoded.as_bytes())
        .map_err(|_fault| DiagramError::NoPixels)?;
      let svg = std::str::from_utf8(&bytes).map_err(|_fault| DiagramError::NoPixels)?;
      return rasterized(svg, within);
    }
    "data:image/png;base64"
    | "data:image/jpeg;base64"
    | "data:image/gif;base64"
    | "data:image/webp;base64" => {}
    _ => return Err(DiagramError::NoPixels),
  }

  let invalid = encoded
    .bytes()
    .find(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'/' | b'+' | b'='));

  match (invalid, encoded) {
    (Some(_), _) | (None, "") => return Err(DiagramError::NoPixels),
    (None, _) => {}
  }

  let width = within.width.clamp(1, 1024);
  let height = within.height.clamp(1, 1024);
  let svg = format!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}"><image width="{width}" height="{height}" preserveAspectRatio="none" xlink:href="{url}"/></svg>"#
  );
  rendered(
    &svg,
    within,
    console_core_scalable_vector_graphics::Options::default(),
  )
}

fn rasterized(svg: &str, within: Size<u32>) -> Result<Pixels, DiagramError> {
  let mut options = console_core_scalable_vector_graphics::Options::default();

  let Ok(()) =
    console_core_scalable_vector_graphics::console_core_font_database::LocalFontSources::run(
      options.fontdb_mut().load_system_fonts(),
    );
  rendered(svg, within, options)
}

fn rendered(
  svg: &str,
  within: Size<u32>,
  mut options: console_core_scalable_vector_graphics::Options<'_>,
) -> Result<Pixels, DiagramError> {
  options.image_href_resolver.resolve_string = Box::new(|_, _| None);

  let tree = console_core_scalable_vector_graphics::Tree::from_str(svg, &options)
    .map_err(DiagramError::Svg)?;
  let Ok(size) = tree.size();
  let Ok(wide) = fitted::<u32, u16>(within.width.clamp(1, LARGEST));
  let Ok(tall) = fitted::<u32, u16>(within.height.clamp(1, LARGEST));
  let scale = (f32::from(wide)
    / ({
      let Ok(value) = size.width();
      value
    }))
  .min(
    f32::from(tall)
      / ({
        let Ok(value) = size.height();
        value
      }),
  )
  .min(1.0);
  let Ok(size_width) = size.width();
  let Ok(width) = whole_u32(f64::from(size_width * scale));
  let Ok(size_height) = size.height();
  let Ok(height) = whole_u32(f64::from(size_height * scale));
  let mut pixmap = ({
    let Ok(value) = console_core_path_rasterizer::Pixmap::new(width.max(1), height.max(1));
    value
  })
  .ok_or(DiagramError::NoPixels)?;
  let Ok(transform) = console_core_path_rasterizer::Transform::from_scale_factors(
    ::console_core_path_rasterizer::ScaleFactors { x: scale, y: scale },
  );

  console_core_scalable_vector_graphics_rasterizer::render(
    &tree,
    transform,
    &mut ({
      let Ok(value) = pixmap.as_mut();
      value
    }),
  );

  let Ok(pixel_width) = pixmap.width();
  let Ok(pixel_height) = pixmap.height();
  let Ok(bytes) = pixmap.take_demultiplied();
  let Ok(pixels) = Pixels::packed(
    Size {
      width: pixel_width,
      height: pixel_height,
    },
    bytes,
  );

  Ok(pixels)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn markdown_fences_reach_the_native_renderer() -> Result<(), Box<dyn std::error::Error>> {
    let note = "Plans\n\n````text\n```mermaid\nnot a diagram\n```\n````\n\n> ~~~mermaid\n> flowchart LR\n>   A[Write] --> B[Read]\n> ~~~\n\n```mermaid\nsequenceDiagram\n  Alice->>Bob: Hello\n```\n";
    let Ok(blocks) = sources(note);

    assert_eq!(blocks.len(), 2);

    for source in blocks {
      let pixels = drawn(
        &source,
        Size {
          width: 400,
          height: 300,
        },
      )?;
      let Ok(bytes) =
        console_core_number_conversion::index(pixels.stride.saturating_mul(pixels.height));

      assert!(pixels.width > 0 && pixels.width <= 400);
      assert!(pixels.height > 0 && pixels.height <= 300);
      assert_eq!(pixels.bytes.len(), bytes);
      let (colors, _remainder) = pixels.bytes.as_chunks::<4>();

      assert!(colors.iter().any(|pixel| pixel.get(3).copied() != Some(0)));
    }

    assert!(matches!(
      drawn(
        "this is not a diagram",
        Size {
          width: 400,
          height: 300
        }
      ),
      Err(DiagramError::Render(_))
    ));

    Ok(())
  }
}
