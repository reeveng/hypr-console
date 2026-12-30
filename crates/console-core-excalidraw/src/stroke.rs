//! Dash phase follows the entire polyline. Endpoint decorations always use
//! solid ink. Limit subdivision on adversarial or extremely long paths.

use crate::{Path, outline::rounded};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::Point;
use console_core_number_conversion::{fitted, index, whole_u32};
use console_core_state_machine::Never;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stroke {
  Dashed,
  Dotted,
  #[default]
  #[serde(other)]
  Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrowhead {
  Bar,
  #[serde(alias = "dot")]
  Circle,
  CircleOutline,
  Triangle,
  TriangleOutline,
  Diamond,
  DiamondOutline,
  #[serde(other)]
  Arrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decoration {
  #[default]
  None,
  Open(u32),
  Filled(u32),
}

impl Decoration {
  fn length(self) -> Result<u32, Never> {
    Ok(match self {
      Self::None => 0,
      Self::Open(count) | Self::Filled(count) => count,
    })
  }
}

pub(crate) fn decorate(
  points: &mut Vec<Point<i32>>,
  head: Option<Arrowhead>,
) -> Result<Decoration, Never> {
  let (base, tip, shape) = match (points.as_slice(), head) {
    ([.., base, tip], Some(shape)) => (*base, *tip, shape),
    _ => return Ok(Decoration::None),
  };
  shape.append(points, base, tip)
}

impl Arrowhead {
  fn append(
    self,
    points: &mut Vec<Point<i32>>,
    base: Point<i32>,
    tip: Point<i32>,
  ) -> Result<Decoration, Never> {
    let x = f64::from(tip.x);
    let y = f64::from(tip.y);
    let dx = x - f64::from(base.x);
    let dy = y - f64::from(base.y);
    let length = dx.hypot(dy).max(1.0);
    let point = |forward: f64, side: f64| {
      rounded(Point {
        x: x - (dx * forward + dy * side) / length,
        y: y - (dy * forward - dx * side) / length,
      })
    };
    let size = (length * 0.35).min(14.0);
    let Ok(left) = point(size, size * 0.45);
    let Ok(right) = point(size, -size * 0.45);

    match self {
      Arrowhead::Bar => {
        let Ok(a) = point(0.0, 6.0);
        let Ok(b) = point(0.0, -6.0);
        points.extend([a, b, tip]);
        Ok(Decoration::Open(3))
      }
      Arrowhead::Circle | Arrowhead::CircleOutline => {
        let Ok(()) = circle(points, point, tip);
        self.decoration(16)
      }
      Arrowhead::Triangle | Arrowhead::TriangleOutline => {
        points.extend([left, right, tip]);
        self.decoration(3)
      }
      Arrowhead::Diamond | Arrowhead::DiamondOutline => {
        let Ok(back) = point(size * 2.0, 0.0);
        points.extend([left, back, right, tip]);
        self.decoration(4)
      }
      Arrowhead::Arrow => {
        points.extend([left, tip, right, tip]);
        Ok(Decoration::Open(4))
      }
    }
  }

  fn decoration(self, count: u32) -> Result<Decoration, Never> {
    Ok(match self {
      Self::Circle | Self::Triangle | Self::Diamond => Decoration::Filled(count),
      Self::Arrow
      | Self::Bar
      | Self::CircleOutline
      | Self::TriangleOutline
      | Self::DiamondOutline => Decoration::Open(count),
    })
  }
}

fn circle(
  points: &mut Vec<Point<i32>>,
  point: impl Fn(f64, f64) -> Result<Point<i32>, Never>,
  tip: Point<i32>,
) -> Result<(), Never> {
  for step in 1..16 {
    let angle = f64::from(step) * std::f64::consts::TAU / 16.0;
    let Ok(at) = point(4.0 - 4.0 * angle.cos(), 4.0 * angle.sin());
    points.push(at);
  }

  points.push(tip);
  Ok(())
}

impl Path {
  pub fn markers(&self) -> Result<impl Iterator<Item = &[Point<i32>]>, Never> {
    Ok(
      self
        .decorations
        .iter()
        .enumerate()
        .flat_map(|(side, decoration)| {
          let count = match decoration {
            Decoration::Filled(count) => *count,
            Decoration::None | Decoration::Open(_) => return None,
          };
          let Ok(length) = index(count.within_limits_add(1));

          match side {
            0 => self.points.get(..length),
            _ => self
              .points
              .get(self.points.len().within_limits_subtract(length)..),
          }
        }),
    )
  }

  pub fn segments(&self) -> Result<impl Iterator<Item = [Point<i32>; 2]> + '_, Never> {
    let [start, end] = self.decorations;
    let Ok(prefix) = start.length();
    let Ok(suffix) = end.length();
    let Ok(total) = fitted::<_, u32>(self.points.len().within_limits_subtract(1));
    let shaft = prefix..total.within_limits_subtract(suffix);
    let mut budget = 8192_u32;
    let mut offset = 0.0_f64;

    Ok(
      self
        .points
        .array_windows::<2>()
        .enumerate()
        .flat_map(move |(number, &[a, b])| {
          let Ok(segment) = fitted::<_, u32>(number);
          let Ok(pattern) = self.pattern.dashes(&shaft, segment);
          let (ink, period) = match pattern {
            Some(pair) => pair,
            None => return Some([a, b]).into_iter().chain(Vec::new()),
          };
          let x = f64::from(a.x);
          let y = f64::from(a.y);
          let dx = f64::from(b.x) - x;
          let dy = f64::from(b.y) - y;
          let length = dx.hypot(dy);
          let phase = offset;
          offset = (phase + length) % period;
          let Ok(count) = whole_u32(((phase + length) / period).ceil());

          budget = match budget.checked_sub(count) {
            Some(remaining) => remaining,
            None => return Some([a, b]).into_iter().chain(Vec::new()),
          };

          let at = |distance: f64| {
            rounded(Point {
              x: x + dx * distance / length.max(1.0),
              y: y + dy * distance / length.max(1.0),
            })
          };
          let run = DashRun {
            count,
            phase,
            length,
            ink,
            period,
          };
          let Ok(strokes) = run.segments(at);
          None.into_iter().chain(strokes)
        }),
    )
  }
}

impl Stroke {
  fn dashes(
    self,
    shaft: &std::ops::Range<u32>,
    segment: u32,
  ) -> Result<Option<(f64, f64)>, Never> {
    Ok(match (shaft.contains(&segment), self) {
      (true, Stroke::Dashed) => Some((9.0, 16.0)),
      (true, Stroke::Dotted) => Some((1.0, 6.0)),
      (false, _) | (true, Stroke::Solid) => None,
    })
  }
}

struct DashRun<Length> {
  count: u32,
  phase: Length,
  length: Length,
  ink: Length,
  period: Length,
}

impl DashRun<f64> {
  fn segments(
    self,
    at: impl Fn(f64) -> Result<Point<i32>, Never>,
  ) -> Result<Vec<[Point<i32>; 2]>, Never> {
    let Self {
      count,
      phase,
      length,
      ink,
      period,
    } = self;
    let mut strokes = Vec::new();

    for step in 0..count {
      let pos = f64::from(step) * period - phase;
      let from = pos.max(0.0);
      let to = (pos + ink).min(length);

      match from.total_cmp(&to) {
        Ordering::Greater | Ordering::Equal => continue,
        Ordering::Less => {}
      }

      let Ok(first) = at(from);
      let Ok(last) = at(to);
      strokes.push([first, last]);
    }

    Ok(strokes)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Editor;

  #[test]
  fn dashes_cross_bends_and_end_markers_stay_solid() -> Result<(), serde_json::Error> {
    let source = r#"{"type":"excalidraw","elements":[
      {"type":"arrow","id":"a","x":0,"y":0,"width":5,"height":20,"points":[[0,0],[5,0],[5,20]],"endArrowhead":null,"strokeStyle":"dashed"},
      {"type":"arrow","id":"b","x":0,"y":40,"width":80,"height":0,"points":[[0,0],[80,0]],"startArrowhead":"bar","endArrowhead":"triangle","strokeStyle":"dotted"}
    ]}"#;
    let mut editor = prepare_editor(source)?;
    let effect = editor.send(crate::Request::Selection(crate::Selection::EndArrowhead(
      Some(Arrowhead::DiamondOutline),
    )))?;
    assert_eq!(effect, Some(crate::Effect::Save));
    let scene = editor.scene()?;
    assert_eq!(
      scene.matches(r#""endArrowhead":"diamond_outline""#).count(),
      2
    );
    let reopened = Editor::open(&scene)?;
    let Ok(updated) = reopened.paths();
    assert!(
      updated
        .into_iter()
        .all(|path| matches!(path.decorations, [_, Decoration::Open(4)]))
    );
    Ok(())
  }

  #[cfg(test)]
  fn prepare_editor(source: &str) -> Result<Editor, serde_json::Error> {
    let mut editor = Editor::open(source)?;
    let Ok(paths) = editor.paths();
    let shapes: Vec<_> = paths.collect();

    match shapes.as_slice() {
      [plain, marked] => {
        let Ok(dashes) = plain.segments();
        assert_eq!(
          dashes.collect::<Vec<_>>(),
          vec![
            [Point { x: 0, y: 0 }, Point { x: 5, y: 0 }],
            [Point { x: 5, y: 0 }, Point { x: 5, y: 4 }],
            [Point { x: 5, y: 11 }, Point { x: 5, y: 20 }],
          ]
        );
        assert_eq!(
          marked.decorations,
          [Decoration::Open(3), Decoration::Filled(3)]
        );
        let Ok(ink) = marked.segments();
        assert_eq!(ink.count(), 20);
        let Ok(fills) = marked.markers();
        assert_eq!(fills.count(), 1);
      }
      _ => return Err(serde::de::Error::custom("expected two connectors")),
    }

    let _ = editor.send(crate::Request::Selection(crate::Selection::All))?;
    Ok(editor)
  }
}
