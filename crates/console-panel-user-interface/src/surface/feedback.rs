//! Reuse an unmarked panel image when only pointer feedback changes.

use crate::page::Same;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::Shape;
use console_draw_painting::{Cannot, Frame, onto_region, over_region};
use console_draw_surface::retained::{Area, Geometry};
use console_draw_surface::{Part, Surface, SurfaceError, Visible};
use std::io;

#[derive(Default)]
pub(super) struct Backdrop {
  scene: Scene,
  pixels: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
enum Scene {
  #[default]
  Uncached,
  Pending(u32),
  Painted {
    marker: u32,
    frame: Frame,
    place: Place,
  },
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
  pub(super) fn scene(&mut self, marker: Option<u32>) -> Result<(), Never> {
    self.scene = match marker {
      Some(start) => Scene::Pending(start),
      None => {
        self.pixels = Vec::new();
        Scene::Uncached
      }
    };

    Ok(())
  }

  pub(super) fn reusable_marker(&self) -> Result<Option<u32>, Never> {
    Ok(match self.scene {
      Scene::Painted { marker, .. } => Some(marker),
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
    let (start, cached) = match self.scene {
      Scene::Uncached => return onto_region(output, frame, shapes, origin),
      Scene::Pending(marker) => (marker, None),
      Scene::Painted {
        marker,
        frame: previous,
        place: at,
      } => (marker, Some((previous, at, self.pixels.as_slice()))),
    };
    let Ok(offset) = index(start);
    let (base, marker) = match shapes.split_at_checked(offset) {
      Some(parts) => parts,
      None => return onto_region(output, frame, shapes, origin),
    };

    let reusable = cached.filter(|(previous, at, pixels)| {
      (*previous, *at, pixels.len()) == (frame, place, output.len())
    });

    match reusable {
      Some((_, _, pixels)) => {
        #[cfg_attr(
          dylint_lib = "explicit056_no_hidden_panic_api",
          expect(
            explicit056_no_hidden_panic_api,
            reason = "the reuse filter requires the cached and destination buffers to have the same length"
          )
        )]
        output.copy_from_slice(pixels);
      }
      None => {
        self.scene = Scene::Pending(start);
        onto_region(output, frame, base, origin)?;

        self.scene = match self
          .pixels
          .try_reserve_exact(output.len().saturating_sub(self.pixels.len()))
        {
          Ok(()) => {
            self.pixels.clear();
            self.pixels.extend_from_slice(output);

            Scene::Painted {
              marker: start,
              frame,
              place,
            }
          }
          Err(_cache_unavailable) => Scene::Pending(start),
        };
      }
    }

    match marker {
      [] => Ok(()),
      [_, ..] => over_region(output, frame, marker, origin),
    }
  }

  #[doc = "Bound the marker with an extra device pixel for antialiasing on each edge."]
  pub(super) fn marker_area(&self, shapes: &[Shape]) -> Result<Option<Area>, UnboundedMarker> {
    let (frame, place) = match self.scene {
      Scene::Painted { frame, place, .. } => (frame, place),
      Scene::Uncached | Scene::Pending(_) => return Err(UnboundedMarker),
    };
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
      let left = line.from.x.min(line.to.x).saturating_sub(radius);
      let top = line.from.y.min(line.to.y).saturating_sub(radius);
      let right = line.from.x.max(line.to.x).saturating_add(radius);
      let bottom = line.from.y.max(line.to.y).saturating_add(radius);
      let Ok(width) = fitted::<_, u32>(right.saturating_sub(left));
      let Ok(height) = fitted::<_, u32>(bottom.saturating_sub(top));
      let Ok(affected) = geometry.area(Part {
        at: Point {
          x: left.saturating_sub(origin.x),
          y: top.saturating_sub(origin.y),
        },
        size: Size { width, height },
      });

      match affected {
        Some(area) => {
          let padded = Area {
            left: area.left.saturating_sub(1),
            top: area.top.saturating_sub(1),
            right: area.right.saturating_add(1).min(frame.device.width),
            bottom: area.bottom.saturating_add(1).min(frame.device.height),
          };
          bounds = Some(match bounds {
            Some(before) => {
              let Ok(union) = before.union(padded);
              union
            }
            None => padded,
          });
        }
        None => {}
      }
    }

    Ok(bounds)
  }

  pub(super) fn update(
    &self,
    surface: &mut Surface,
    before: Result<Option<Area>, UnboundedMarker>,
    marker: &[Shape],
  ) -> Result<Visible, SurfaceError> {
    let (frame, place) = match self.scene {
      Scene::Painted { frame, place, .. } => (frame, place),
      Scene::Uncached | Scene::Pending(_) => return Ok(Visible::NotYet),
    };
    let (old_area, new_area) = match (before, self.marker_area(marker)) {
      (Ok(old), Ok(new)) => (old, new),
      (Err(UnboundedMarker), _) | (_, Err(UnboundedMarker)) => return Ok(Visible::NotYet),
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

    let paint = |fault: &mut Option<io::Error>, pixels: &mut [u8]| {
      *fault = match self.paint_damage(pixels, area, marker) {
        Ok(()) => None,
        Err(failed) => Some(failed),
      };

      Ok(())
    };
    let mut fault = None;
    let visible = match place {
      Place::Window => {
        let draw =
          Surface::draw_retained_with(|retained, _device, fault_2: &mut Option<io::Error>| {
            retained.paint_with(area, fault_2, |pixels, fault_3| paint(fault_3, pixels))
          });

        console_draw_surface::Effect::run(draw, &mut (surface, &mut fault))?
      }
      Place::Layer(part) => {
        let draw =
          Surface::draw_layer_over_with(part, area, |fault_4, pixels| paint(fault_4, pixels));

        console_draw_surface::Effect::run(draw, &mut (surface, &mut fault))?
      }
    };

    match fault {
      Some(failed) => Err(SurfaceError::Memory(failed)),
      None => Ok(visible),
    }
  }

  pub(super) fn paint_damage(
    &self,
    output: &mut [u8],
    area: Area,
    marker: &[Shape],
  ) -> io::Result<()> {
    let (frame, place) = match self.scene {
      Scene::Painted { frame, place, .. } => (frame, place),
      Scene::Uncached | Scene::Pending(_) => {
        return Err(io::Error::other("the panel has no retained background"));
      }
    };
    area.copy_from(frame.device, &self.pixels, output)?;
    let Ok(origin) = place.origin();
    over_region(output, frame, marker, origin).map_err(io::Error::other)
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
    let mut previous: Option<Area> = None;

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
      let damage = match previous {
        Some(old) => {
          let Ok(union) = old.union(affected);
          union
        }
        None => affected,
      };
      cached.paint_damage(&mut observed, damage, &marker)?;
      assert_eq!(observed, reference);
      previous = Some(affected);
    }

    shapes.truncate(1);
    onto_region(&mut reference, frame, &shapes, origin)?;
    let damage = previous.ok_or("missing previous marker")?;
    cached.paint_damage(&mut observed, damage, &[])?;
    assert_eq!(observed, reference);

    let Ok(()) = cached.scene(Some(1));
    assert_eq!(cached.reusable_marker(), Ok(None));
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
