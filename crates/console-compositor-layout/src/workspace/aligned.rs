//! Collect the split segments before moving any of them. A split shared by
//! several windows appears once, regardless of how its children are tiled.
use super::{Branch, LayoutError, Node, Rectangle, SplitAxis, walk};
use crate::{FiniteF32, RatioChange, Split, nearest_f32_from_f64};
use alloc::vec::Vec;
use console_core_iteration::{Reject, RejectSome};
use console_core_never::Never;
use console_core_number_conversion::whole_i32;

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this type gives fractional layout coordinates and displacements their logical pixel unit"
  )
)]
struct LogicalPixels(f64);

#[derive(Clone, Copy)]
struct Line {
  position: i32,
  start: i32,
  end: i32,
}

struct Divider<'tree> {
  line: Line,
  origin: LogicalPixels,
  length: LogicalPixels,
  branch: &'tree mut Branch,
}

#[derive(Clone, Copy)]
struct Selection {
  line: Line,
  delta: LogicalPixels,
}

enum Visit<'tree> {
  Split(Divider<'tree>),
  Focused(Selection),
  Other,
}

impl Node {
  pub(super) fn resize_aligned(
    &mut self,
    window: u64,
    area: Rectangle<f64>,
    axis: SplitAxis,
    pixels: i32,
  ) -> Result<(), LayoutError> {
    let Ok(nodes) = walk(
      (self, area, None::<Selection>),
      |(node, room, nearest), pending| {
        let (branch, first, second) = match node {
          Self::Window(id) => {
            let selected = nearest.reject(|_| *id != window);
            return Ok(selected.map_or(Visit::Other, Visit::Focused));
          }
          Self::Split {
            branch,
            first,
            second,
          } => (branch, first, second),
        };
        let Ok(split) = branch.resolved(room.size);
        let tiles = split.tiles(room)?;
        let (left, right, visit) = match (axis, split.axis) {
          (SplitAxis::LeftRight, SplitAxis::LeftRight)
          | (SplitAxis::TopBottom, SplitAxis::TopBottom) => {
            let Ok(divider) = Divider::new(branch, axis, room, tiles.second);
            let line = divider.line;
            let delta = f64::from(pixels);
            (
              Some(Selection {
                line,
                delta: LogicalPixels(delta),
              }),
              Some(Selection {
                line,
                delta: LogicalPixels(-delta),
              }),
              Visit::Split(divider),
            )
          }
          (SplitAxis::LeftRight, SplitAxis::TopBottom)
          | (SplitAxis::TopBottom, SplitAxis::LeftRight) => (nearest, nearest, Visit::Other),
        };
        pending.extend([
          (second.as_mut(), tiles.second, right),
          (first.as_mut(), tiles.first, left),
        ]);
        Ok(visit)
      },
    );
    Self::move_dividers(nodes)
  }

  fn move_dividers<'tree>(
    nodes: impl Iterator<Item = Result<Visit<'tree>, LayoutError>>,
  ) -> Result<(), LayoutError> {
    let mut dividers = Vec::new();
    let mut selected = None;

    for node in nodes {
      let visit = node?;

      match visit {
        Visit::Split(divider) => dividers.push(divider),
        Visit::Focused(nearest) => selected = Some(nearest),
        Visit::Other => {}
      }
    }

    let Ok(()) = selected.map_or(Ok(()), |selection| selection.apply(dividers));
    Ok(())
  }
}

impl<'tree> Divider<'tree> {
  fn new(
    branch: &'tree mut Branch,
    axis: SplitAxis,
    room: Rectangle<f64>,
    second: Rectangle<f64>,
  ) -> Result<Self, Never> {
    let (origin, length, at, across, breadth) = match axis {
      SplitAxis::LeftRight => (
        room.origin.x,
        room.size.width,
        second.origin.x,
        room.origin.y,
        room.size.height,
      ),
      SplitAxis::TopBottom => (
        room.origin.y,
        room.size.height,
        second.origin.y,
        room.origin.x,
        room.size.width,
      ),
    };
    let Ok(position) = whole_i32(at);
    let Ok(start) = whole_i32(across);
    let Ok(end) = whole_i32(across + breadth);
    Ok(Self {
      branch,
      origin: LogicalPixels(origin),
      length: LogicalPixels(length),
      line: Line {
        position,
        start,
        end,
      },
    })
  }

  fn move_to(&mut self, position: LogicalPixels) -> Result<(), Never> {
    let Ok(value) =
      nearest_f32_from_f64(2.0 * (position.0 - self.origin.0) / self.length.0.max(1.0));
    let Ok(ratio) = FiniteF32::of(value);

    match ratio {
      Some(exact) => {
        let Ok(next) = self.branch.split.resized(RatioChange::To(exact));
        self.branch.split = next;
      }
      None => {}
    }

    Ok(())
  }
}

impl Selection {
  fn apply(self, dividers: Vec<Divider<'_>>) -> Result<(), Never> {
    let mut aligned: Vec<_> = dividers
      .into_iter()
      .reject(|divider| divider.line.position != self.line.position)
      .collect();
    aligned.sort_unstable_by_key(|divider| divider.line.start);
    let mut runs = aligned.chunk_by_mut(|a, b| a.line.end == b.line.start);
    let run = runs.find(|run| match run.first().zip(run.last()) {
      Some((first, last)) => (first.line.start..=last.line.start).contains(&self.line.start),
      None => false,
    });

    match run {
      Some(connected) => self.move_together(connected),
      None => Ok(()),
    }
  }

  fn move_together(self, connected: &mut [Divider<'_>]) -> Result<(), Never> {
    let mut position = f64::from(self.line.position) + self.delta.0;

    for divider in connected.iter() {
      let half = divider.length.0 * 0.5;
      position = position
        .max(divider.origin.0 + half * f64::from(Split::MIN_RATIO))
        .min(divider.origin.0 + half * f64::from(Split::MAX_RATIO));
    }

    for divider in connected {
      let Ok(()) = divider.move_to(LogicalPixels(position));
    }

    Ok(())
  }
}
