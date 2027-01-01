//! Keep the stationary cards in the parent and the carried tile in a child.
//! An unchanged drop target needs only a subsurface position commit.
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_panel_user_interface::ui::shapes::{Panel, Shape};
use console_panel_user_interface::ui::painting::{Frame, over};
use console_panel_user_interface::ui::surface::retained::{Geometry, Patch, Retained};
use console_panel_user_interface::ui::surface::{LayerSupport, Part, Surface, SurfaceError, Visible};
use console_application_overview::{Measure, Scene, backdrop, highlight, moving_tile, resize_guide};
use std::io;

pub(super) struct Motion {
  frame: Frame,
  address: Option<String>,
  mark: Option<Panel>,
  covered: Option<Patch>,
}

pub(super) fn draw(
  surface: &mut Surface,
  motion: &mut Option<Motion>,
  scene: &Scene<'_>,
  measure: &impl Measure,
) -> Result<Visible, SurfaceError> {
  let Ok(guide) = resize_guide(scene);
  let Ok(layer) = layer_part(scene, guide);
  let (points, address, part) = match (surface.logical(), surface.layer_support(), layer) {
    (Ok(Some(points)), Ok(LayerSupport::Available), Some((address, part))) => {
      (points, address, part)
    }
    (Ok(None), _, _) | (_, Ok(LayerSupport::Unavailable), _) | (_, _, None) => {
      return Ok(Visible::NotYet);
    }
  };
  let Ok(scale) = surface.scale();
  let Ok(device) = scale.device(points);
  let frame = Frame { device, points };
  let Ok(mark) = highlight(scene.landing, scene.wearing);

  match motion
    .as_mut()
    .reject(|last| (last.frame, last.address.as_deref()) != (frame, address))
  {
    Some(last) => draw_mark(surface, part, mark, last),
    None => {
      let last = motion.insert(Motion {
        frame,
        address: address.map(str::to_owned),
        mark: None,
        covered: None,
      });
      lift(surface, last, scene, measure, (part, guide, mark))
    }
  }
}

fn layer_part<'a>(
  scene: &Scene<'a>,
  guide: Option<Panel>,
) -> Result<Option<(Option<&'a str>, Part)>, console_core_never::Never> {
  let (address, part) = match (scene.held, guide) {
    (Some(held), None) => {
      let Ok(part) = held.following();
      (Some(held.address.as_str()), part)
    }
    (None, Some(line)) => (
      None,
      Part {
        at: line.at,
        size: line.size,
      },
    ),
    (None, None) | (Some(_), Some(_)) => return Ok(None),
  };
  Ok(Some((address, part)))
}

fn lift(
  surface: &mut Surface,
  last: &mut Motion,
  scene: &Scene<'_>,
  measure: &impl Measure,
  (part, guide, mark): (Part, Option<Panel>, Option<Panel>),
) -> Result<Visible, SurfaceError> {
  let frame = last.frame;
  let Ok(mut tile) = moving_tile(scene, measure);
  let Ok(()) = tile.guide(guide);
  let Ok(shapes) = backdrop(scene, measure);
  let lift = Surface::draw_layer_on_retained_with(
    part,
    |pixels, size, _scale| {
      let local = Frame {
        device: size,
        points: part.size,
      };

      match tile.paint(pixels, local, part.at) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("moving tile: {fault}"),
      }

      Ok(())
    },
    |pixels, size, moving: &mut Motion| {
      pixels.repaint(size, |target| {
        match shapes.paint(target, frame, console_core_geometry::Point::default()) {
          Ok(()) => {}
          Err(fault) => console_core_logging::warn!("overview backdrop: {fault}"),
        }

        Ok(())
      })?;
      moving.change(pixels, mark)
    },
  );

  console_panel_user_interface::ui::surface::Effect::run(lift, &mut (surface, last))
}

fn draw_mark(
  surface: &mut Surface,
  part: Part,
  mark: Option<Panel>,
  last: &mut Motion,
) -> Result<Visible, SurfaceError> {
  let reposition =
    Surface::move_layer_with(
      part,
      |pixels, _size, prior: &mut Motion| match Equality::from(prior.mark == mark) {
        Equality::Equal => Ok(()),
        Equality::Unequal => prior.change(pixels, mark),
      },
    );

  console_panel_user_interface::ui::surface::Effect::run(reposition, &mut (surface, last))
}

impl Motion {
  fn change(&mut self, pixels: &mut Retained, mark: Option<Panel>) -> io::Result<()> {
    match self.covered.take() {
      Some(old) => pixels.patch(&old)?,
      None => {}
    }

    self.mark = mark;
    let panel = match mark {
      Some(panel) => panel,
      None => return Ok(()),
    };
    self.cover(pixels, panel)
  }

  fn cover(&mut self, pixels: &mut Retained, panel: Panel) -> io::Result<()> {
    let frame = self.frame;
    let geometry = Geometry {
      device: frame.device,
      logical: frame.points,
    };
    let Ok(region) = geometry.area(Part {
      at: panel.at,
      size: panel.size,
    });
    let area = match region {
      Some(area) => area,
      None => return Ok(()),
    };
    let covered = Self::paint_marker(pixels, frame, area, panel)?;
    self.covered = covered;
    Ok(())
  }

  fn paint_marker(
    pixels: &mut Retained,
    frame: Frame,
    area: console_panel_user_interface::ui::surface::retained::Area,
    panel: Panel,
  ) -> io::Result<Option<Patch>> {
    let mut saved = Ok(None);
    pixels.paint_with(area, &mut saved, |target, patch| {
      *patch = Patch::extract(frame.device, target, area).map(Some);

      match over(target, frame, &[Shape::Panel(panel)]) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("drop target: {fault}"),
      }

      Ok(())
    })?;
    saved
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::{Point, Size};
  use console_panel_user_interface::ui::surface::retained::Area;

  #[test]
  fn crossing_targets_restores_the_original_pixels_at_fractional_scale()
  -> Result<(), Box<dyn std::error::Error>> {
    let frame = Frame {
      points: Size {
        width: 100,
        height: 60,
      },
      device: Size {
        width: 250,
        height: 150,
      },
    };
    let mut motion = Motion {
      frame,
      address: None,
      mark: None,
      covered: None,
    };
    let mut pixels = Retained::default();
    let fill = vec![255; 150_000];
    let wearing = prepare_wearing(frame, &mut pixels)?;

    for x in [3.0, 27.0, 59.0] {
      let Ok(mark) = highlight(
        Some(console_application_overview::Frame {
          at: Point { x, y: 7.0 },
          size: Size {
            width: 38.0,
            height: 33.0,
          },
        }),
        &wearing,
      );
      motion.change(&mut pixels, mark)?;
      assert!(motion.covered.is_some());
    }

    motion.change(&mut pixels, None)?;
    pixels.paint(
      Area {
        left: 0,
        top: 0,
        right: 250,
        bottom: 150,
      },
      |target| {
        assert_eq!(target, fill);
        Ok(())
      },
    )?;
    Ok(())
  }

  #[cfg(test)]
  fn prepare_wearing(
    frame: Frame,
    pixels: &mut Retained,
  ) -> Result<console_core_color::palette::Wearing, Box<dyn std::error::Error>> {
    pixels.repaint(frame.device, |target| {
      target.fill(255);
      Ok(())
    })?;
    let wearing = console_device_palette::bundled()?;
    Ok(wearing)
  }
}
