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

struct Layers<'a> {
  start: u32,
  base: &'a [Shape],
  marker: &'a [Shape],
  covered: Option<Area>,
  previous: Option<Background>,
}

impl Scene {
  fn rendered(
    start: u32,
    frame: Frame,
    place: Place,
    covered: Option<Area>,
    saved: Option<Background>,
  ) -> Result<Self, Never> {
    Ok(match saved {
      Some(under) => Scene::Rendered {
        marker: start,
        frame,
        place,
        covered,
        under,
      },
      None => Scene::Uncached,
    })
  }

  fn layers(
    self,
    frame: Frame,
    place: Place,
    shapes: &[Shape],
  ) -> Result<Option<Layers<'_>>, Never> {
    let (start, previous) = match self {
      Scene::Uncached => return Ok(None),
      Scene::Pending(marker) => (marker, None),
      Scene::Rendered {
        marker,
        frame: old,
        place: at,
        under,
        ..
      } => (marker, ((&old, &at) == (&frame, &place)).then_some(under)),
    };
    Layers::split((frame, place), shapes, start, previous)
  }
}

impl<'a> Layers<'a> {
  fn restore(&self, output: &mut [u8]) -> Result<Same, Never> {
    match &self.previous {
      Some(Background::Panel(pixels)) => Background::restore(output, pixels),
      Some(Background::Indicator(_)) | None => Ok(Same::Yes),
    }
  }

  fn paint(self, output: &mut [u8], frame: Frame, place: Place) -> Result<Scene, Cannot> {
    let Self {
      start,
      base,
      marker,
      covered,
      previous,
    } = self;
    let Ok(origin) = place.origin();
    let saved = Background::paint(previous, output, frame, (origin, base), covered)?;
    Backdrop::paint_marker(output, frame, origin, marker)?;
    let Ok(scene) = Scene::rendered(start, frame, place, covered, saved);
    Ok(scene)
  }

  fn split(
    (frame, place): (Frame, Place),
    shapes: &'a [Shape],
    start: u32,
    previous: Option<Background>,
  ) -> Result<Option<Self>, Never> {
    let Ok(offset) = index(start);
    let (base, marker) = match shapes.split_at_checked(offset) {
      Some(parts) => parts,
      None => return Ok(None),
    };
    let covered = match Backdrop::bounds(frame, place, marker) {
      Ok(area) => area,
      Err(UnboundedMarker) => return Ok(None),
    };
    Ok(Some(Self {
      start,
      base,
      marker,
      covered,
      previous,
    }))
  }
}

impl Background {
  fn paint(
    previous: Option<Self>,
    output: &mut [u8],
    frame: Frame,
    (origin, base): (Point<i32>, &[Shape]),
    covered: Option<Area>,
  ) -> Result<Option<Self>, Cannot> {
    let Ok(saved) = match previous {
      Some(panel @ Self::Panel(_)) => Ok(Some(panel)),
      Some(Self::Indicator(_)) => {
        onto_region(output, frame, base, origin)?;
        Self::panel(output)
      }
      None => {
        onto_region(output, frame, base, origin)?;
        Self::indicator(frame, output, covered)
      }
    };
    Ok(saved)
  }

  fn restore(output: &mut [u8], pixels: &[u8]) -> Result<Same, Never> {
    match Same::from(output.len() == pixels.len()) {
      Same::No => return Ok(Same::No),
      Same::Yes => {}
    }

    #[cfg_attr(
      dylint_lib = "explicit056_no_hidden_panic_api",
      expect(
        explicit056_no_hidden_panic_api,
        reason = "both frame lengths were checked"
      )
    )]
    output.copy_from_slice(pixels);
    Ok(Same::Yes)
  }

  fn panel(output: &[u8]) -> Result<Option<Self>, Never> {
    let mut pixels = Vec::new();

    Ok(match pixels.try_reserve_exact(output.len()) {
      Ok(()) => {
        pixels.extend_from_slice(output);
        Some(Self::Panel(pixels))
      }
      Err(_cache_unavailable) => None,
    })
  }

  fn indicator(
    frame: Frame,
    output: &[u8],
    covered: Option<Area>,
  ) -> Result<Option<Self>, Never> {
    Ok(
      match covered
        .map(|at| Patch::extract(frame.device, output, at))
        .transpose()
      {
        Ok(saved) => Some(Self::Indicator(saved)),
        Err(_cache_unavailable) => None,
      },
    )
  }
}

struct Damage {
  place: Place,
  area: Area,
  next: Option<Area>,
}

impl Damage {
  fn changed(old: Option<Area>, next: Option<Area>) -> Result<Option<Area>, Never> {
    Ok(match (old, next) {
      (Some(before), Some(after)) => {
        let Ok(union) = before.union(after);
        Some(union)
      }
      (Some(one), None) | (None, Some(one)) => Some(one),
      (None, None) => None,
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
    let scene = std::mem::take(&mut self.scene);
    let Ok(layers) = scene.layers(frame, place, shapes);

    let ready = match layers {
      Some(ready) => ready,
      None => return onto_region(output, frame, shapes, origin),
    };
    let Ok(restored) = ready.restore(output);

    match restored {
      Same::No => onto_region(output, frame, shapes, origin),
      Same::Yes => {
        let rendered = ready.paint(output, frame, place)?;
        self.scene = rendered;
        Ok(())
      }
    }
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
    let Ok(pending) = self.damage(marker);

    let (frame, damage) = match pending {
      Some(ready) => ready,
      None => return Ok(Visible::NotYet),
    };
    let Ok(scale) = surface.scale();
    let Ok(device) = scale.device(frame.points);

    match Same::from(device == frame.device) {
      Same::Yes => self.draw_damage(surface, marker, damage),
      Same::No => Ok(Visible::NotYet),
    }
  }

  fn damage(&self, marker: &[Shape]) -> Result<Option<(Frame, Damage)>, Never> {
    let (frame, place, old) = match self.scene {
      Scene::Rendered {
        frame,
        place,
        covered,
        ..
      } => (frame, place, covered),
      Scene::Uncached | Scene::Pending(_) => return Ok(None),
    };
    let next = match self.marker_area(marker) {
      Ok(area) => area,
      Err(UnboundedMarker) => return Ok(None),
    };
    let Ok(changed) = Damage::changed(old, next);
    Ok(changed.map(|area| (frame, Damage { place, area, next })))
  }

  fn draw_damage(
    &mut self,
    surface: &mut Surface,
    marker: &[Shape],
    damage: Damage,
  ) -> Result<Visible, SurfaceError> {
    let Damage {
      place,
      area,
      next: new_area,
    } = damage;
    let paint = |state: &mut (&mut Self, io::Result<()>), pixels: &mut [u8]| {
      state.1 = state.0.paint_damage(pixels, new_area, marker);

      Ok(())
    };
    let mut state = (self, Ok(()));
    let drawing = match place {
      Place::Window => {
        let draw = Surface::draw_retained_with(
          |retained, _device, pending: &mut (&mut Self, io::Result<()>)| {
            retained.paint_with(area, pending, |pixels, context| paint(context, pixels))
          },
        );

        console_draw_surface::Effect::run(draw, &mut (surface, &mut state))
      }
      Place::Layer(part) => {
        let draw = Surface::draw_layer_over_with(part, area, paint);

        console_draw_surface::Effect::run(draw, &mut (surface, &mut state))
      }
    };

    let visible = drawing?;

    state.1.map_err(SurfaceError::Memory)?;
    Ok(visible)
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

    let retention = under.move_marker(output, frame, *covered, next)?;

    match retention {
      Retention::Keep => *covered = next,
      Retention::Discard => self.scene = Scene::Uncached,
    }

    over_region(output, frame, marker, origin).map_err(io::Error::other)
  }
}

enum Retention {
  Keep,
  Discard,
}

impl Background {
  fn move_marker(
    &mut self,
    output: &mut [u8],
    frame: Frame,
    old: Option<Area>,
    next: Option<Area>,
  ) -> io::Result<Retention> {
    match self {
      Self::Panel(pixels) => Self::restore_area(old, frame, pixels, output),
      Self::Indicator(saved) => {
        Self::paint_indicator(output, frame, saved)?;
        let Ok(retention) = Self::move_patch(saved, output, frame, (old, next));
        Ok(retention)
      }
    }
  }

  fn restore_area(
    old: Option<Area>,
    frame: Frame,
    pixels: &[u8],
    output: &mut [u8],
  ) -> io::Result<Retention> {
    match old {
      Some(area) => area.copy_from(frame.device, pixels, output)?,
      None => {}
    }

    Ok(Retention::Keep)
  }

  fn move_patch(
    saved: &mut Option<Patch>,
    output: &[u8],
    frame: Frame,
    (old, next): (Option<Area>, Option<Area>),
  ) -> Result<Retention, Never> {
    let moved = next.reject(|&area| Some(area) == old);

    match (next, moved) {
      (None, _) => *saved = None,
      (Some(_), None) => {}
      (Some(_), Some(at)) => match Patch::extract(frame.device, output, at) {
        Ok(patch) => *saved = Some(patch),
        Err(_cache_unavailable) => return Ok(Retention::Discard),
      },
    }

    Ok(Retention::Keep)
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

  struct Comparison {
    cached: Backdrop,
    observed: [u8; 53 * 43 * 4],
    reference: [u8; 53 * 43 * 4],
    shapes: Vec<Shape>,
    frame: Frame,
    place: Place,
  }

  impl Comparison {
    fn move_to(&mut self, at: Point<i32>) -> Result<(), Box<dyn std::error::Error>> {
      let size = Size {
        width: 10,
        height: 8,
      };
      let Ok(marker) = hover_indicator(at, size, (Oklch::WHITE, Oklch::BLACK));
      self.shapes.truncate(1);
      self.shapes.extend(marker.clone());
      let Ok(origin) = self.place.origin();
      onto_region(&mut self.reference, self.frame, &self.shapes, origin)?;
      let area = self
        .cached
        .marker_area(&marker)
        .map_err(|_| "feedback stroke has no bounds")?;
      let affected = area.ok_or("the marker must touch the backdrop")?;
      self
        .cached
        .paint_damage(&mut self.observed, Some(affected), &marker)?;
      assert_eq!(self.observed, self.reference);
      Ok(())
    }

    fn repaint(&mut self) -> Result<(), Cannot> {
      self.observed.fill(0x55);
      self
        .cached
        .paint(&mut self.observed, self.frame, self.place, &self.shapes)?;
      assert_eq!(self.observed, self.reference);
      Ok(())
    }

    fn clear(&mut self) -> Result<(), Box<dyn std::error::Error>> {
      let Ok(origin) = self.place.origin();
      self.shapes.truncate(1);
      onto_region(&mut self.reference, self.frame, &self.shapes, origin)?;
      self.cached.paint_damage(&mut self.observed, None, &[])?;
      assert_eq!(self.observed, self.reference);
      Ok(())
    }

    fn replace(&mut self, back: Panel) -> Result<(), Cannot> {
      let Ok(origin) = self.place.origin();
      let Ok(()) = self.cached.prepare(None, Some(2));
      assert_eq!(self.cached.reusable_marker(), Ok(None));
      let paint = crate::frame_target::Paint(crate::frame_target::Target::EXAMPLE);
      let Ok(()) = self.cached.prepare(Some(&paint), Some(1));
      let changed = [Shape::Panel(Panel {
        fill: Oklch::WHITE,
        ..back
      })];
      onto_region(&mut self.reference, self.frame, &changed, origin)?;
      self
        .cached
        .paint(&mut self.observed, self.frame, self.place, &changed)?;
      assert_eq!(self.observed, self.reference);
      Ok(())
    }

    fn moves(&mut self) -> Result<(), Box<dyn std::error::Error>> {
      for (x, y) in [(7, 7), (15, 14), (3, 15)] {
        self.move_to(Point { x, y })?;
      }

      self.repaint()?;
      self.move_to(Point { x: 18, y: 19 })
    }
  }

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
    let reference = [0; 53 * 43 * 4];
    let shapes = vec![Shape::Panel(back)];
    cached.paint(&mut observed, frame, place, &shapes)?;

    let Ok(()) = cached.prepare(None, Some(1));
    assert_eq!(cached.reusable_marker(), Ok(Some(1)));

    let mut comparison = Comparison {
      cached,
      observed,
      reference,
      shapes,
      frame,
      place,
    };
    comparison.moves()?;
    comparison.clear()?;
    comparison.replace(back)?;
    Ok(())
  }
}
