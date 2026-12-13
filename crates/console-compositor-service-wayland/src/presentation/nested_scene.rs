//! Reuse an upright scene and repaint the area affected by a change.

use super::cursor_background::{CursorBackground, cursor_area};
use super::{FrameLayout, INVALID_SCANOUT, PIXEL_BYTES, paint_cursor, paint_scene_clipped};
use crate::desktop::{Desktop, Paint, SceneDamage, SceneRevision};
use console_compositor_core::output::OutputGeometry;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Rectangle, Size};
use console_core_never::Never;
use console_wayland::surface::retained::{Area, Retained};
use console_wayland::surface::{Surface, SurfaceError, Visible};
use console_wayland::{Effect, scale::Scale};
use std::io;

pub(super) struct Scene {
  drawn: Option<Rendered>,
  submitted: Visible,
  background: CursorBackground,
}

struct Rendered {
  configuration: (Size<u32>, Scale),
  revision: SceneRevision,
}

enum Repair {
  Full,
  Pictures {
    bounds: Bounds<u32>,
    cursor: CursorRepair,
  },
  Cursor(Bounds<u32>),
  None,
}

enum CursorRepair {
  Repaint,
  Preserve,
}

impl Default for Scene {
  fn default() -> Self {
    Self {
      drawn: None,
      submitted: Visible::NotYet,
      background: CursorBackground::default(),
    }
  }
}

impl Scene {
  pub(super) fn draw(
    &mut self,
    surface: &mut Surface,
    desktop: &Desktop,
    configuration: (Size<u32>, Scale),
    paint: Paint,
  ) -> Result<Visible, SurfaceError> {
    let unchanged = match &self.drawn {
      Some(before) => Equality::from(before.configuration == configuration),
      None => Equality::Unequal,
    };

    let submitted = match (unchanged, paint, self.submitted) {
      (Equality::Equal, Paint::Current, Visible::Yes) => Visible::Yes,
      (Equality::Equal, Paint::Current, Visible::NotYet) => {
        let visible = surface.perform(Surface::draw_retained(|_, _| Ok(())))?;

        visible
      }
      (Equality::Unequal, _, _) | (Equality::Equal, Paint::Pending, _) => {
        let draw = Surface::draw_retained_with(|retained, extent, scene: &mut Self| {
          scene.update(retained, desktop, configuration, unchanged, extent)
        });
        let visible = draw.run(&mut (surface, &mut *self))?;

        visible
      }
    };
    self.submitted = submitted;

    Ok(submitted)
  }

  fn update(
    &mut self,
    retained: &mut Retained,
    desktop: &Desktop,
    configuration: (Size<u32>, Scale),
    unchanged: Equality,
    extent: Size<u32>,
  ) -> io::Result<()> {
    let Ok(display) = desktop.primary_display();
    let Ok(cursor) = desktop.cursor_image_on(display);
    let Ok(revision) = desktop.scene_revision(display, cursor);
    let Ok(change) = match (&self.drawn, unchanged) {
      (Some(before), Equality::Equal) => revision.changes(&before.revision, extent),
      (_, Equality::Unequal) | (None, Equality::Equal) => Ok(SceneDamage::Full),
    };
    let logical = display.geometry.logical;
    let pitch = extent
      .width
      .checked_mul(PIXEL_BYTES)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
    let layout = FrameLayout { extent, pitch };
    let Ok(area) = cursor_area(
      OutputGeometry {
        logical,
        pixels: extent,
      },
      cursor,
    );
    let Ok(previous_cursor) = self.background.area();
    let Ok(repair) = Repair::plan(change, previous_cursor, area);

    match repair {
      Repair::Full => {
        self.background.reserve(area)?;
        retained.repaint_with(extent, &mut self.background, |pixels, background| {
          let Ok(()) = paint_scene_clipped(desktop, display, pixels, layout, None);
          let Ok(()) = background.save(pixels, layout, area);

          paint_cursor(pixels, layout, logical, cursor)
        })?;
      }
      Repair::Pictures {
        bounds,
        cursor: cursor_repair,
      } => {
        match cursor_repair {
          CursorRepair::Repaint => self.background.reserve(area)?,
          CursorRepair::Preserve => {}
        }

        let Ok(region) = damage_area(bounds);
        retained.paint_with(region, &mut self.background, |pixels, background| {
          let Ok(()) = paint_scene_clipped(desktop, display, pixels, layout, Some(bounds));

          match cursor_repair {
            CursorRepair::Repaint => {
              let Ok(()) = background.save(pixels, layout, area);

              paint_cursor(pixels, layout, logical, cursor)
            }
            CursorRepair::Preserve => Ok(()),
          }
        })?;
      }
      Repair::Cursor(bounds) => {
        self.background.reserve(area)?;
        let Ok(region) = damage_area(bounds);
        retained.paint_with(region, &mut self.background, |pixels, background| {
          let Ok(()) = background.restore(pixels, layout);
          let Ok(()) = background.save(pixels, layout, area);

          paint_cursor(pixels, layout, logical, cursor)
        })?;
      }
      Repair::None => {}
    }

    self.drawn = Some(Rendered {
      configuration,
      revision,
    });

    Ok(())
  }
}

impl Repair {
  fn plan(
    change: SceneDamage,
    before: Option<Rectangle<u32>>,
    after: Option<Rectangle<u32>>,
  ) -> Result<Self, Never> {
    let (scene_damage, cursor_change) = match change {
      SceneDamage::Full => return Ok(Self::Full),
      SceneDamage::Partial { pictures, cursor } => (pictures, cursor),
    };
    let changed_cursor = before
      .into_iter()
      .chain(after)
      .map(|area| {
        let Ok(bounds) = area.bounds();

        bounds
      })
      .reduce(|earlier, next| {
        let Ok(combined) = earlier.union(next);

        combined
      });

    Ok(match (scene_damage, cursor_change, changed_cursor) {
      (None, Equality::Unequal, Some(cursor)) => Self::Cursor(cursor),
      (None, _, _) => Self::None,
      (Some(bounds), _, None) => Self::Pictures {
        bounds,
        cursor: CursorRepair::Preserve,
      },
      (Some(pictures), movement, Some(cursor)) => {
        let Ok(overlap) = pictures.intersect(cursor);
        let Ok(size) = overlap.size();

        match (movement, size) {
          (Equality::Equal, Size { width: 0, .. } | Size { height: 0, .. }) => Self::Pictures {
            bounds: pictures,
            cursor: CursorRepair::Preserve,
          },
          (Equality::Unequal, _) | (Equality::Equal, _) => {
            let Ok(bounds) = pictures.union(cursor);

            Self::Pictures {
              bounds,
              cursor: CursorRepair::Repaint,
            }
          }
        }
      }
    })
  }
}

fn damage_area(bounds: Bounds<u32>) -> Result<Area, Never> {
  Ok(Area {
    left: bounds.x0,
    top: bounds.y0,
    right: bounds.x1,
    bottom: bounds.y1,
  })
}
