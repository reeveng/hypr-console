//! Text measurement, single-line truncation and positioned text shapes.

use super::ANYTHING_WIDE;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_color::Oklch;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_shapes::{Font, Shape, Text, Weight};
use console_draw_painting::Run;

pub(super) fn measured_in(said: &str, weight: Weight, face: &Font) -> Result<Size<u32>, Never> {
  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: ANYTHING_WIDE,
    },
    face,
  )
}

pub(super) fn text_shape(
  said: &str,
  at: Point<i32>,
  weight: Weight,
  face: Font,
  ink: Oklch,
) -> Result<(Shape, Size<u32>), Never> {
  let Ok(measured) = measured_in(said, weight, &face);

  Ok((
    Shape::Text(Text {
      at,
      width: measured.width.within_limits_add(2),
      said: said.to_string(),
      weight,
      font: face,
      ink,
    }),
    measured,
  ))
}

pub(super) fn label_size(said: &str, weight: Weight, face: &Font) -> Result<Size<u32>, Never> {
  console_draw_painting::measure_text(
    Run {
      said,
      weight,
      width: u32::MAX,
    },
    face,
  )
}

pub(super) fn row_label(
  run: Run<'_>,
  natural: Size<u32>,
  face: &Font,
) -> Result<Option<(String, Size<u32>)>, Never> {
  match (natural.width <= run.width, run.said.contains(['\n', '\r'])) {
    (true, false) => return Ok(Some((run.said.to_owned(), natural))),
    (false, _) | (true, true) => {}
  }

  let ellipsis = console_draw_painting::CUT.to_string();
  let Ok(measured_ellipsis) = label_size(&ellipsis, run.weight, face);

  match run.width.cmp(&measured_ellipsis.width) {
    std::cmp::Ordering::Less => return Ok(None),
    std::cmp::Ordering::Equal => return Ok(Some((ellipsis, measured_ellipsis))),
    std::cmp::Ordering::Greater => {}
  }

  truncated_label(run, face, (ellipsis, measured_ellipsis))
}

#[doc = "Reserve room for the ellipsis before the shaper chooses the line break."]
fn truncated_label(
  run: Run<'_>,
  face: &Font,
  (ellipsis, measured_ellipsis): (String, Size<u32>),
) -> Result<Option<(String, Size<u32>)>, Never> {
  let Ok(line) = console_draw_painting::text::first_line(
    Run {
      width: run.width.within_limits_subtract(measured_ellipsis.width),
      ..run
    },
    face,
  );
  let mut shortened = match line {
    Some(first) => first,
    None => return Ok(Some((ellipsis, measured_ellipsis))),
  };
  shortened.push_str(&ellipsis);
  let Ok(measured) = label_size(&shortened, run.weight, face);

  Ok(match measured.width.cmp(&run.width) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Some((shortened, measured)),
    std::cmp::Ordering::Greater => Some((ellipsis, measured_ellipsis)),
  })
}
