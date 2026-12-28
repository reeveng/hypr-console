//! Save just the marker background until the same panel needs another full draw.

use crate::page::Same;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::Shape;
use console_draw_painting::{Cannot, Frame, onto_region, over_region};
use console_draw_surface::retained::{Area, Geometry, Patch};
use console_draw_surface::{Part, Surface, SurfaceError, Visible};
use std::io;

#[derive(Default)]
pub(super) struct Backdrop {
  scene: Scene,
}

#[derive(Default)]
enum Scene {
  #[default]
  Uncached,
  Pending(u32),
  Rendered {
    marker: u32,
    frame: Frame,
    place: Place,
    covered: Option<Area>,
    under: Background,
  },
}

enum Background {
  Indicator(Option<Patch>),
  Panel(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
  Window,
  Layer(Part),
}

pub(super) struct UnboundedMarker;

impl Place {
  pub(super) fn origin(self) -> Result<Point<i32>, Never> {
    Ok(match self {
      Self::Window => Point::default(),
      Self::Layer(part) => part.at,
    })
  }
}

impl Backdrop {
  #[doc = "A skipped submission preserves pixels only while the marker boundary"]
  #[doc = "is unchanged. Never manufacture a background for an unpainted scene."]
  pub(super) fn prepare(
    &mut self,
    paint: Option<&crate::frame_target::Paint>,
    next: Option<u32>,
  ) -> Result<(), Never> {
    let Ok(previous) = self.reusable_marker();

    match (paint, previous) {
      (Some(_), _) => self.scene(next),
      (None, None) => Ok(()),
      (None, Some(start)) => match Same::from(Some(start) == next) {
        Same::Yes => Ok(()),
        Same::No => self.scene(next),
      },
    }
  }

  pub(super) fn scene(&mut self, marker: Option<u32>) -> Result<(), Never> {
    self.scene = match marker {
      Some(start) => Scene::Pending(start),
      None => Scene::Uncached,
    };

    Ok(())
  }

  pub(super) fn reusable_marker(&self) -> Result<Option<u32>, Never> {
    Ok(match self.scene {
      Scene::Rendered { marker, .. } => Some(marker),
      Scene::Uncached | Scene::Pending(_) => None,
    })
  }

  pub(super) fn paint(
    &mut self,
    output: &mut [u8],
    frame: Frame,
    place: Place,
    shapes: &[Shape],
  ) -> Result<(), Cannot> {
    let Ok(origin) = place.origin();
    let (start, previous) = match std::mem::take(&mut self.scene) {
      Scene::Uncached => return onto_region(output, frame, shapes, origin),
      Scene::Pending(marker) => (marker, None),
      Scene::Rendered {
        marker,
        frame: old,
        place: at,
        under,
        ..
      } => (marker, ((&old, &at) == (&frame, &place)).then_some(under)),
    };
    let Ok(offset) = index(start);
    let (base, marker) = match shapes.split_at_checked(offset) {
      Some(parts) => parts,
      None => return onto_region(output, frame, shapes, origin),
    };
    let covered = match Self::bounds(frame, place, marker) {
      Ok(area) => area,
      Err(UnboundedMarker) => return onto_region(output, frame, shapes, origin),
    };
    let saved = match previous {
      Some(Background::Panel(pixels)) => {
        match Same::from(pixels.len() == output.len()) {
          Same::No => return onto_region(output, frame, shapes, origin),
          Same::Yes => {
            #[cfg_attr(
              dylint_lib = "explicit056_no_hidden_panic_api",
              expect(
                explicit056_no_hidden_panic_api,
                reason = "both frame lengths were checked"
              )
            )]
            output.copy_from_slice(&pixels);
          }
        }

        Some(Background::Panel(pixels))
      }
      Some(Background::Indicator(_)) => {
        onto_region(output, frame, base, origin)?;
        let mut pixels = Vec::new();

        match pixels.try_reserve_exact(output.len()) {
          Ok(()) => {
            pixels.extend_from_slice(output);
            Some(Background::Panel(pixels))
          }
          Err(_cache_unavailable) => None,
        }
      }
      None => {
        onto_region(output, frame, base, origin)?;

        match covered
          .map(|at| Patch::extract(frame.device, output, at))
          .transpose()
        {
          Ok(saved) => Some(Background::Indicator(saved)),
          Err(_cache_unavailable) => None,
        }
      }
    };

    Self::paint_marker(output, frame, origin, marker)?;

    match saved {
      Some(under) => {
        self.scene = Scene::Rendered {
          marker: start,
          frame,
          place,
          covered,
          under,
        }
      }
      None => self.scene = Scene::Uncached,
    }

    Ok(())
  }

  fn paint_marker(
    output: &mut [u8],
    frame: Frame,
    origin: Point<i32>,
    marker: &[Shape],
  ) -> Result<(), Cannot> {
    match marker {
      [] => {}
      [_, ..] => over_region(output, frame, marker, origin)?,
    }

    Ok(())
  }

  #[doc = "Bound the marker with an extra device pixel for antialiasing on each edge."]
  pub(super) fn marker_area(&self, shapes: &[Shape]) -> Result<Option<Area>, UnboundedMarker> {
    let (frame, place) = match self.scene {
      Scene::Rendered { frame, place, .. } => (frame, place),
      Scene::Uncached | Scene::Pending(_) => return Err(UnboundedMarker),
    };
    Self::bounds(frame, place, shapes)
  }

  fn bounds(
    frame: Frame,
    place: Place,
    shapes: &[Shape],
  ) -> Result<Option<Area>, UnboundedMarker> {
    let Ok(origin) = place.origin();
    let geometry = Geometry {
      logical: frame.points,
      device: frame.device,
    };
    let mut bounds: Option<Area> = None;

    for shape in shapes {
      let line = match shape {
        Shape::Line(line) => line,
        Shape::Panel(_)
        | Shape::Text(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Clip(_) => {
          return Err(UnboundedMarker);
        }
      };
      let Ok(radius) = fitted::<_, i32>(line.width.div_ceil(2));
      let left = line.from.x.min(line.to.x).within_limits_subtract(radius);
      let top = line.from.y.min(line.to.y).within_limits_subtract(radius);
      let right = line.from.x.max(line.to.x).within_limits_add(radius);
      let bottom = line.from.y.max(line.to.y).within_limits_add(radius);
      let Ok(width) = fitted::<_, u32>(right.within_limits_subtract(left));
      let Ok(height) = fitted::<_, u32>(bottom.within_limits_subtract(top));
      let Ok(affected) = geometry.area(Part {
        at: Point {
          x: left.within_limits_subtract(origin.x),
          y: top.within_limits_subtract(origin.y),
        },
        size: Size { width, height },
      });

      match affected {
        Some(area) => {
          let Ok(()) = Self::bounds_for_area(frame, &mut bounds, area);
        }
        None => {}
      }
    }

    Ok(bounds)
  }

  fn bounds_for_area(
    frame: Frame,
    bounds: &mut Option<Area>,
    area: Area,
  ) -> core::result::Result<(), Never> {
    let padded = Area {
      left: area.left.within_limits_subtract(1),
      top: area.top.within_limits_subtract(1),
      right: area.right.within_limits_add(1).min(frame.device.width),
      bottom: area.bottom.within_limits_add(1).min(frame.device.height),
    };
    *bounds = Some(match *bounds {
      Some(before) => {
        let Ok(union) = before.union(padded);
        union
      }
      None => padded,
    });
    Ok(())
  }

  pub(super) fn update(
    &mut self,
    surface: &mut Surface,
    marker: &[Shape],
  ) -> Result<Visible, SurfaceError> {
    let (frame, place, old_area) = match self.scene {
      Scene::Rendered {
        frame,
        place,
        covered,
        ..
      } => (frame, place, covered),
      Scene::Uncached | Scene::Pending(_) => return Ok(Visible::NotYet),
    };
    let new_area = match self.marker_area(marker) {
      Ok(area) => area,
      Err(UnboundedMarker) => return Ok(Visible::NotYet),
    };
    let area = match (old_area, new_area) {
      (Some(old), Some(new)) => {
        let Ok(union) = old.union(new);
        union
      }
      (Some(one), None) | (None, Some(one)) => one,
      (None, None) => return Ok(Visible::NotYet),
    };
    let Ok(scale) = surface.scale();
    let Ok(device) = scale.device(frame.points);

    match Same::from(device == frame.device) {
      Same::Yes => {}
      Same::No => return Ok(Visible::NotYet),
    }

    let paint = |state: &mut (&mut Self, Option<io::Error>), pixels: &mut [u8]| {
      state.1 = match state.0.paint_damage(pixels, new_area, marker) {
        Ok(()) => None,
        Err(failed) => Some(failed),
      };

      Ok(())
    };
    let mut state = (self, None);
    let visible = match place {
      Place::Window => {
        let draw = Surface::draw_retained_with(
          |retained, _device, pending: &mut (&mut Self, Option<io::Error>)| {
            retained.paint_with(area, pending, |pixels, context| paint(context, pixels))
          },
        );

        console_draw_surface::Effect::run(draw, &mut (surface, &mut state))?
      }
      Place::Layer(part) => {
        let draw = Surface::draw_layer_over_with(part, area, paint);

        console_draw_surface::Effect::run(draw, &mut (surface, &mut state))?
      }
    };

    match state.1 {
      Some(failed) => Err(SurfaceError::Memory(failed)),
      None => Ok(visible),
    }
  }

  pub(super) fn paint_damage(
    &mut self,
    output: &mut [u8],
    next: Option<Area>,
    marker: &[Shape],
  ) -> io::Result<()> {
    let (frame, place, covered, under) = match &mut self.scene {
      Scene::Rendered {
        frame,
        place,
        covered,
        under,
        ..
      } => (*frame, *place, covered, under),
      Scene::Uncached | Scene::Pending(_) => {
        return Err(io::Error::other("the panel has no retained background"));
      }
    };
    let Ok(origin) = place.origin();

    match under {
      Background::Panel(pixels) => match *covered {
        Some(old) => old.copy_from(frame.device, pixels, output)?,
        None => {}
      },
      Background::Indicator(saved) => {
        Self::paint_indicator(output, frame, saved)?;

        let moved = next.reject(|&area| Some(area) == *covered);

        match (next, moved) {
          (None, _) => *saved = None,
          (Some(_), None) => {}
          (Some(_), Some(at)) => match Patch::extract(frame.device, output, at) {
            Ok(patch) => *saved = Some(patch),
            Err(_cache_unavailable) => {
              self.scene = Scene::Uncached;
              return over_region(output, frame, marker, origin).map_err(io::Error::other);
            }
          },
        }
      }
    }

    *covered = next;
    over_region(output, frame, marker, origin).map_err(io::Error::other)
  }

  fn paint_indicator(
    output: &mut [u8],
    frame: Frame,
    saved: &mut Option<Patch>,
  ) -> io::Result<()> {
    match saved {
      Some(patch) => patch.apply(frame.device, output)?,
      None => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::Oklch;
  use console_core_geometry::Size;
  use console_core_shapes::{Edge, Panel, Round, hover_indicator};

  #[test]
  fn moving_and_clearing_feedback_matches_full_paints_at_fractional_scale()
  -> Result<(), Box<dyn std::error::Error>> {
    let origin = Point { x: 5, y: 7 };
    let points = Size {
      width: 21,
      height: 17,
    };
    let frame = Frame {
      device: Size {
        width: 53,
        height: 43,
      },
      points,
    };
    let place = Place::Layer(Part {
      at: origin,
      size: points,
    });
    let back = Panel {
      at: origin,
      size: points,
      round: Round(3),
      fill: Oklch::BLACK,
      edge: Edge::None,
    };
    let mut cached = Backdrop::default();
    let Ok(()) = cached.scene(Some(1));
    let mut observed = [0; 53 * 43 * 4];
    let mut reference = [0; 53 * 43 * 4];
    let mut shapes = vec![Shape::Panel(back)];
    cached.paint(&mut observed, frame, place, &shapes)?;

    let Ok(()) = cached.prepare(None, Some(1));
    assert_eq!(cached.reusable_marker(), Ok(Some(1)));

    for (x, y) in [(7, 7), (15, 14), (3, 15), (18, 19)] {
      let at = Point { x, y };
      let size = Size {
        width: 10,
        height: 8,
      };
      let Ok(marker) = hover_indicator(at, size, (Oklch::WHITE, Oklch::BLACK));
      shapes.truncate(1);
      shapes.extend(marker.clone());
      onto_region(&mut reference, frame, &shapes, origin)?;
      let area = cached
        .marker_area(&marker)
        .map_err(|_| "feedback stroke has no bounds")?;
      let affected = area.ok_or("the marker must touch the backdrop")?;
      cached.paint_damage(&mut observed, Some(affected), &marker)?;
      assert_eq!(observed, reference);

      match Same::from(x == 3) {
        Same::Yes => {
          observed.fill(0x55);
          cached.paint(&mut observed, frame, place, &shapes)?;
          assert_eq!(observed, reference);
        }
        Same::No => {}
      }
    }

    shapes.truncate(1);
    onto_region(&mut reference, frame, &shapes, origin)?;
    cached.paint_damage(&mut observed, None, &[])?;
    assert_eq!(observed, reference);

    let Ok(()) = cached.prepare(None, Some(2));
    assert_eq!(cached.reusable_marker(), Ok(None));
    let paint = crate::frame_target::Paint(crate::frame_target::Target::EXAMPLE);
    let Ok(()) = cached.prepare(Some(&paint), Some(1));
    let changed = [Shape::Panel(Panel {
      fill: Oklch::WHITE,
      ..back
    })];
    onto_region(&mut reference, frame, &changed, origin)?;
    cached.paint(&mut observed, frame, place, &changed)?;
    assert_eq!(observed, reference);

    Ok(())
  }
}
