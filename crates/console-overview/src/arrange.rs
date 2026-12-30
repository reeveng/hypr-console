//! Shared geometry for the grips, drop targets and the placement preview.
use super::*;

const TARGET_RADIUS: f64 = 26.0;
const SIDE_INSET: f64 = 40.0;
const END_INSET: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
  Width,
  Height,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Divider {
  pub window: String,
  pub axis: Axis,
  pub band: Frame,
}

impl Divider {
  pub fn displacement(&self, stroke: Stroke) -> Result<Point<f64>, Never> {
    let Ok(by) = stroke.by();

    Ok(match self.axis {
      Axis::Width => Point { x: by.x, y: 0.0 },
      Axis::Height => Point { x: 0.0, y: by.y },
    })
  }
}

pub(super) fn dividers_of(tiles: &[Tile]) -> Result<Vec<Divider>, Never> {
  let mut dividers = Vec::new();

  for tile in tiles {
    let first = tile.frame;
    let right = first.at.x + first.size.width;
    let bottom = first.at.y + first.size.height;

    for other in tiles.iter().reject(|other| other.address == tile.address) {
      let second = other.frame;
      let top = first.at.y.max(second.at.y);
      let left = first.at.x.max(second.at.x);
      let height = bottom.min(second.at.y + second.size.height) - top;
      let width = right.min(second.at.x + second.size.width) - left;
      let adjacent = match (
        (second.at.x - right).abs() <= TOUCHING,
        height > TOUCHING,
        (second.at.y - bottom).abs() <= TOUCHING,
        width > TOUCHING,
      ) {
        (true, true, _, _) => Some((
          Axis::Width,
          Frame {
            at: Point {
              x: (right + second.at.x) / 2.0 - REACH,
              y: top,
            },
            size: Size {
              width: REACH * 2.0,
              height,
            },
          },
        )),
        (_, _, true, true) => Some((
          Axis::Height,
          Frame {
            at: Point {
              x: left,
              y: (bottom + second.at.y) / 2.0 - REACH,
            },
            size: Size {
              width,
              height: REACH * 2.0,
            },
          },
        )),
        _ => None,
      };

      let Ok(()) = dividers_of_for_tiles(&mut dividers, tile, adjacent);
    }
  }

  Ok(dividers)
}

fn dividers_of_for_tiles(
  dividers: &mut Vec<Divider>,
  tile: &Tile,
  adjacent: Option<(Axis, Frame)>,
) -> Result<(), Never> {
  match adjacent {
    Some((axis, band)) => dividers.push(Divider {
      window: tile.address.clone(),
      axis,
      band,
    }),
    None => {}
  }

  Ok(())
}

struct Marker<'a> {
  point: Point<f64>,
  column: &'a [Tile],
  side: Side,
}

#[doc = "Tiles arrive sorted by x, then y. A stack shares both horizontal edges."]
fn markers(card: &Card) -> Result<Vec<Marker<'_>>, Never> {
  let mut markers = Vec::new();
  let columns = card.tiles.chunk_by(|a, b| {
    [
      a.frame.at.x - b.frame.at.x,
      a.frame.size.width - b.frame.size.width,
    ]
    .iter()
    .all(|delta| delta.abs() < 1.0)
  });

  for (column, (first, last)) in
    columns.flat_map(|column| column.first().zip(column.last()).map(|ends| (column, ends)))
  {
    let left = first.frame.at.x;
    let right = left + first.frame.size.width;
    let top = first.frame.at.y;
    let bottom = last.frame.at.y + last.frame.size.height;
    let x = (left + right) / 2.0;
    let y = (top + bottom) / 2.0;
    let dx = SIDE_INSET.min((right - left) / 4.0);
    let dy = END_INSET.min((bottom - top) / 4.0);

    for (side, point) in [
      (Side::Left, Point { x: left + dx, y }),
      (Side::Right, Point { x: right - dx, y }),
      (Side::Above, Point { x, y: top + dy }),
      (Side::Below, Point { x, y: bottom - dy }),
    ] {
      markers.push(Marker {
        point,
        column,
        side,
      });
    }
  }

  Ok(markers)
}

pub(super) fn marker_drop(
  card: &Card,
  moving: &str,
  at: Point<f64>,
) -> Result<Option<Drop>, Never> {
  let Ok(markers) = markers(card);
  let nearest = markers
    .iter()
    .flat_map(|marker| {
      let distance = (at.x - marker.point.x).hypot(at.y - marker.point.y);
      (distance <= TARGET_RADIUS).then_some((marker, distance))
    })
    .min_by(|a, b| a.1.total_cmp(&b.1));

  let marker = match nearest {
    Some((closest, _)) => closest,
    None => return Ok(None),
  };
  let Ok(placement) = place_at(marker, moving);
  Ok(Some(placement))
}

fn place_at(marker: &Marker<'_>, moving: &str) -> Result<Drop, Never> {
  let mut remaining = marker.column.iter().reject(|tile| tile.address == moving);
  let candidate = match marker.side {
    Side::Below => remaining.next_back(),
    Side::Above | Side::Left | Side::Right => remaining.next(),
  };
  let anchor = match candidate {
    Some(tile) => tile,
    None => return Ok(Drop::Back),
  };
  let Ok(below) = stacked_below(marker.side, remaining);

  Ok(Drop::Beside {
    window: anchor.address.clone(),
    side: marker.side,
    below,
  })
}

fn stacked_below<'a>(
  side: Side,
  remaining: impl Iterator<Item = &'a Tile>,
) -> Result<Vec<String>, Never> {
  Ok(match side {
    Side::Left | Side::Right => remaining.map(|tile| tile.address.clone()).collect(),
    Side::Above | Side::Below => Vec::new(),
  })
}

fn box_at(point: Point<f64>, size: Size<f64>) -> Result<Frame, Never> {
  Ok(Frame {
    at: Point {
      x: point.x - size.width / 2.0,
      y: point.y - size.height / 2.0,
    },
    size,
  })
}

pub(super) fn controls(card: &Card, drawn: &Scene<'_>) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();
  let palette = drawn.wearing;

  for divider in &card.dividers {
    let Ok(point) = centre(divider.band);
    let Ok(handle) = match divider.axis {
      Axis::Width => box_at(
        point,
        Size {
          width: 10.0,
          height: 46.0,
        },
      ),
      Axis::Height => box_at(
        point,
        Size {
          width: 46.0,
          height: 10.0,
        },
      ),
    };
    let Ok(grip) = handle.panel(
      5,
      palette.pink,
      Edge::Of {
        wide: 2,
        color: palette.night,
      },
    );
    shapes.push(Shape::Panel(grip));
  }

  let Ok(markers) = markers(card);

  for marker in markers.into_iter().reject(|marker| {
    !drawn.held.is_none_or(|held| {
      marker
        .column
        .iter()
        .any(|tile| tile.address != held.address)
    })
  }) {
    let Ok(disc) = box_at(
      marker.point,
      Size {
        width: 32.0,
        height: 32.0,
      },
    );
    let Ok(button) = disc.panel(
      16,
      palette.ground,
      Edge::Of {
        wide: 2,
        color: palette.pink,
      },
    );
    shapes.push(Shape::Panel(button));

    for (width, height) in [(14.0, 3.0), (3.0, 14.0)] {
      let Ok(bar) = box_at(marker.point, Size { width, height });
      let Ok(arm) = bar.panel(1, palette.pink, Edge::None);
      shapes.push(Shape::Panel(arm));
    }
  }

  Ok(shapes)
}
