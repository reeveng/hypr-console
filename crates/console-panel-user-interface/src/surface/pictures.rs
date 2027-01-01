//! Resolve picture requests, zoom, placement and captions.

use super::rows::RowLayout;
use super::{CardModel, INSIDE_A_ROW, Moving, ROW_ROUND, State, font};
use crate::page::{Picture, Row};
use crate::strip;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_fonts::TextStyle;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32};
use console_core_shapes::{Edge, Pixels, Round, Shape, Text, Weight};
use console_draw_painting::Run;
use console_draw_surface::Part;
use std::path::Path;

pub(super) fn beside_the_words(picture: &Picture) -> Result<i32, Never> {
  let room = strip::PICTURE.within_limits_add(strip::GAP.within_limits_multiply(2));

  Ok(match picture {
    Picture::Space | Picture::Named(_) | Picture::At(_) | Picture::Sleeve(Some(_)) => room,
    Picture::None
    | Picture::Sleeve(None)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => 0,
  })
}

pub(super) fn wanted_of(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::At(path) => Some(path.as_path()),
    Picture::Sleeve(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::Sleeve(None)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

pub(super) fn asked_for(rows: &[Row]) -> Result<(), Never> {
  let mut wanted: Vec<String> = Vec::new();

  for row in rows {
    let Ok(of) = wanted_of(&row.picture);

    match of.and_then(Path::to_str) {
      Some(of_2) => wanted.push(of_2.to_string()),
      None => {}
    }
  }

  let Ok(missing) = crate::pictures::missing_pictures(&wanted);

  crate::pictures::make(&missing)
}

pub(super) fn looked_at(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::Showing(Some(path)) | Picture::Playing(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(None)
    | Picture::Playing(None)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

const SHARPEST: f64 = 4096.0;

pub(super) fn sharper_room(room: Size<u32>, zoom: crate::zoom::Zoom) -> Result<Size<u32>, Never> {
  let Ok(wide) = console_core_number_conversion::toward_zero_u32(
    (f64::from(room.width) * zoom.by).min(SHARPEST),
  );
  let Ok(tall) = console_core_number_conversion::toward_zero_u32(
    (f64::from(room.height) * zoom.by).min(SHARPEST),
  );

  Ok(Size {
    width: wide,
    height: tall,
  })
}

pub(super) fn zoomed_in(
  moving: &Moving,
  pixels: Pixels,
  zoom: crate::zoom::Zoom,
) -> Result<console_core_shapes::Cropped, Never> {
  let Ok(placed) = zoom.place(
    Size {
      width: pixels.width,
      height: pixels.height,
    },
    moving.room,
  );
  let Ok(across) = toward_zero_i32(placed.at.x);
  let Ok(down) = toward_zero_i32(placed.at.y);
  let Ok(wide) = console_core_number_conversion::toward_zero_u32(placed.size.width);
  let Ok(tall) = console_core_number_conversion::toward_zero_u32(placed.size.height);

  let Ok(picture) = console_core_shapes::Picture::rectangular(
    Point {
      x: moving.at.x.within_limits_add(across),
      y: moving.at.y.within_limits_add(down),
    },
    Size {
      width: wide,
      height: tall,
    },
    pixels,
  );

  Ok(console_core_shapes::Cropped {
    picture,
    from: placed.from,
    seen: placed.seen,
  })
}

pub(super) fn place_picture<P: std::borrow::Borrow<Pixels>>(
  moving: &Moving,
  pixels: P,
) -> Result<console_core_shapes::Picture<P>, Never> {
  let source = pixels.borrow();
  let Ok(size) = source.size();
  let Ok(Part {
    at,
    size: fitted_size,
  }) = picture_part(moving, size);
  console_core_shapes::Picture::rectangular(at, fitted_size, pixels)
}

pub(super) fn picture_part(moving: &Moving, source: Size<u32>) -> Result<Part, Never> {
  let Ok(size) = console_media_pictures::fit_within(source, moving.room);
  let Ok(spare_wide) = fitted::<u32, i32>(moving.room.width.within_limits_subtract(size.width));
  let Ok(spare_tall) = fitted::<u32, i32>(moving.room.height.within_limits_subtract(size.height));

  Ok(Part {
    at: Point {
      x: moving
        .at
        .x
        .within_limits_add(spare_wide.within_limits_divide(2)),
      y: moving
        .at
        .y
        .within_limits_add(spare_tall.within_limits_divide(2)),
    },
    size,
  })
}

pub(super) fn said_over<P>(
  moving: &Moving,
  picture: &console_core_shapes::Picture<P>,
  said: &[String],
) -> Result<Vec<Shape>, Never> {
  match said.len() {
    0 => return Ok(Vec::new()),
    1.. => {}
  }

  let said_2 = said.join("\n");
  let Ok(face) = font(TextStyle::Body);
  let Ok(size) = picture.pixel_size();
  let wrap = size
    .width
    .within_limits_multiply(9)
    .within_limits_divide(10);
  let Ok(measured) = console_draw_painting::measure_text(
    Run {
      said: &said_2,
      weight: Weight::Plain,
      width: wrap,
    },
    &face,
  );
  let Ok(at) = picture.bottom_centered(measured, INSIDE_A_ROW);
  let pad = INSIDE_A_ROW.within_limits_divide(3);
  let Ok(padding) = fitted::<i32, u32>(pad.within_limits_multiply(2));
  let backing = console_core_shapes::Panel {
    at: Point {
      x: at.x.within_limits_subtract(pad),
      y: at.y.within_limits_subtract(pad),
    },
    size: Size {
      width: measured.width.within_limits_add(padding),
      height: measured.height.within_limits_add(padding),
    },
    round: Round(ROW_ROUND.within_limits_divide(2)),
    fill: moving.inks.ground,
    edge: Edge::None,
  };
  let words = Text {
    at,
    width: measured.width.within_limits_add(2),
    said: said_2,
    weight: Weight::Plain,
    font: face,
    ink: moving.inks.words,
  };

  Ok(vec![Shape::Panel(backing), Shape::Text(words)])
}

pub(super) fn stage(rows: &[Row], room: i32, layout: &RowLayout) -> Result<i32, Never> {
  let first = match rows.first() {
    Some(first) => first,
    None => return Ok(0),
  };

  let Ok(many) = fitted::<_, u64>(rows.len());
  let Ok(height) = layout.height(many);
  let left_over = room.within_limits_subtract(height).max(0);

  stage_with_left_over(first, left_over)
}

fn stage_with_left_over(first: &Row, left_over: i32) -> Result<i32, Never> {
  match first.headline.as_ref().map(|_| left_over) {
    Some(headline_room) => return Ok(headline_room),
    None => {}
  }

  Ok(match &first.picture {
    Picture::Showing(_) | Picture::Playing(_) => left_over,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Written(_)
    | Picture::Bar(_) => 0,
  })
}

pub(super) fn shown(picture: &Picture) -> Result<Option<Pixels>, Never> {
  let wanted = wanted_of(picture)?;

  match wanted {
    Some(wanted_2) => crate::pictures::pixels(wanted_2),
    None => Ok(None),
  }
}

fn still_of(picture: &Picture) -> Result<Option<&Path>, Never> {
  Ok(match picture {
    Picture::Showing(Some(path)) => Some(path.as_path()),
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(None)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => None,
  })
}

pub(super) fn zoom_on(state: &CardModel, row: &Row) -> Result<crate::zoom::Zoom, Never> {
  let Ok(still) = still_of(&row.picture);

  Ok(match (still, &state.zoom) {
    (Some(still_2), Some((on, zoom))) => {
      match ::core::cmp::Ord::cmp(
        &::core::convert::identity(still_2),
        &::core::convert::identity(on.as_path()),
      ) {
        ::core::cmp::Ordering::Equal => *zoom,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          crate::zoom::Zoom::default()
        }
      }
    }
    (Some(_) | None, _) => crate::zoom::Zoom::default(),
  })
}

pub(super) fn zoomed_to(
  state: &mut CardModel,
  rows: &[Row],
  zooming: impl Fn(crate::zoom::Zoom) -> crate::zoom::Zoom,
) -> Result<(), Never> {
  let found = rows.iter().find_map(|row| {
    let Ok(still) = still_of(&row.picture);

    still.map(|still_2| (still_2.to_path_buf(), row))
  });

  let (still, row) = match found {
    Some(found_2) => found_2,
    None => return Ok(()),
  };

  let Ok(was) = zoom_on(state, row);

  state.zoom = Some((still, zooming(was)));

  Ok(())
}

pub(super) fn panning(
  state: &State,
  moving: Option<&Moving>,
  hit: Point<i32>,
) -> Result<Option<(std::path::PathBuf, crate::zoom::Zoom, Size<u32>)>, Never> {
  Ok(moving.and_then(|moving_3| {
    let Ok(room) = Rectangle::from_pixels(moving_3.at, moving_3.room);
    let Ok(inside) = room.contains(hit);

    match (inside, &state.zoom) {
      (Containment::Inside, Some((still, zoom))) => {
        match (still == &moving_3.of, zoom.zoomed()) {
          (true, Ok(crate::zoom::Zoomed::ZoomedIn)) => {
            Some((still.clone(), *zoom, moving_3.room))
          }
          (true, Ok(crate::zoom::Zoomed::Whole)) | (false, _) => None,
        }
      }
      (Containment::Inside, None) | (Containment::Outside, _) => None,
    }
  }))
}
