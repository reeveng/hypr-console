//! Reuse an upright scene and repaint the area affected by a change.

use super::cursor_background::{CursorBackground, CursorUpdate, cursor_area};
use super::{FrameLayout, INVALID_SCANOUT, PIXEL_BYTES, paint_cursor, paint_list_clipped};
use crate::desktop::{Desktop, Paint, SceneDamage, SceneRevision};
use console_compositor_core::output::OutputGeometry;
use console_core_computer_concepts::Equality;
use console_core_geometry::{PixelRegions, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system::wayland::surface::retained::Retained;
use console_operating_system::wayland::surface::standing::{AnimationFrame, OpaqueUpload};
use console_operating_system::wayland::surface::{Surface, SurfaceError, Visible};
use console_operating_system::wayland::{Effect, scale::Scale};
use std::io;

pub(super) struct Scene {
  drawn: Option<Rendered>,
  submitted: Visible,
  background: CursorBackground,
}

struct Rendered {
  configuration: (Size<u32>, Scale),
  #[doc = "A directly uploaded frame has no retained scene to repair."]
  revision: Option<SceneRevision>,
}

enum Repair {
  Full,
  Pictures {
    bounds: PixelRegions,
    cursor: CursorUpdate,
  },
  Cursor(PixelRegions),
  None,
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
    desktop: &mut Desktop,
    configuration: (Size<u32>, Scale),
    paint: Paint,
  ) -> Result<Visible, SurfaceError> {
    let Ok(unchanged) = self.draw_unchanged(configuration);

    let Ok(frame) = surface.animation_frame();

    match (unchanged, paint, frame) {
      (Equality::Equal, Paint::Pending, AnimationFrame::Waiting) => return Ok(Visible::NotYet),
      (Equality::Unequal, _, _) | (_, Paint::Current, _) | (_, _, AnimationFrame::Ready) => {}
    }

    let submitted = match (unchanged, paint, self.submitted) {
      (Equality::Equal, Paint::Current, Visible::Yes) => Visible::Yes,
      (Equality::Equal, Paint::Current, Visible::NotYet) => {
        surface.perform(Surface::draw_retained(|_, _| Ok(())))?
      }
      (Equality::Unequal, _, _) | (Equality::Equal, Paint::Pending, _) => {
        self.repaint(surface, desktop, configuration, unchanged)?
      }
    };
    self.submitted = submitted;

    Ok(submitted)
  }

  fn draw_unchanged(&mut self, configuration: (Size<u32>, Scale)) -> Result<Equality, Never> {
    Ok(match &self.drawn {
      Some(before) => Equality::from(before.configuration == configuration),
      None => Equality::Unequal,
    })
  }

  fn repaint(
    &mut self,
    surface: &mut Surface,
    desktop: &mut Desktop,
    configuration: (Size<u32>, Scale),
    unchanged: Equality,
  ) -> Result<Visible, SurfaceError> {
    let Ok(device) = configuration.1.device(configuration.0);
    let Ok(opaque) = desktop.pending_opaque(device);

    match opaque {
      Some((source, offset)) => {
        let uploaded = surface.perform(Surface::draw_opaque_paced(device, source, offset))?;

        match uploaded {
          OpaqueUpload::Submitted(snapshot) => {
            let Ok(()) = desktop.uploaded(snapshot);
            self.drawn = Some(Rendered {
              configuration,
              revision: None,
            });
            return Ok(Visible::Yes);
          }
          OpaqueUpload::Waiting => return Ok(Visible::NotYet),
          OpaqueUpload::Unsupported => {}
        }
      }
      None => {}
    }

    let Ok(pending) = desktop.pending_full_frame(device);
    let Ok(()) = desktop.resolve_buffers();
    let Ok(direct) = Self::repaint_direct(desktop, pending);

    match direct {
      Some(pixels) => {
        let visible = surface.perform(Surface::draw_packed_paced(device, pixels))?;

        self.repaint_for_pixels(configuration, visible)
      }
      None => {
        let draw = Surface::draw_retained_paced_with(|retained, extent, scene: &mut Self| {
          scene.update(retained, desktop, configuration, unchanged, extent)
        });

        draw.run(&mut (surface, &mut *self))
      }
    }
  }

  fn repaint_direct(
    desktop: &mut Desktop,
    pending: Option<Size<u32>>,
  ) -> Result<Option<&[u8]>, Never> {
    match pending {
      Some(size) => direct_pixels(desktop, size),
      None => Ok(None),
    }
  }

  fn repaint_for_pixels(
    &mut self,
    configuration: (Size<u32>, Scale),
    visible: Visible,
  ) -> Result<Visible, SurfaceError> {
    match visible {
      Visible::Yes => {
        self.drawn = Some(Rendered {
          configuration,
          revision: None,
        })
      }
      Visible::NotYet => {}
    }

    Ok(visible)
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
    let Ok(list) = desktop.display_list(display, super::Audience::Display);
    let Ok(revision) = desktop.scene_revision(&list, cursor);
    let previous = self
      .drawn
      .as_ref()
      .and_then(|frame| frame.revision.as_ref());
    let Ok(change) = Self::update_change(unchanged, extent, &revision, previous);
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
          let Ok(()) = paint_list_clipped(&list, pixels, layout, None);
          let Ok(()) = background.save(pixels, layout, area);

          paint_cursor(pixels, layout, logical, cursor)
        })?;
      }
      Repair::Pictures {
        bounds,
        cursor: cursor_repair,
      } => {
        match cursor_repair {
          CursorUpdate::Repaint => self.background.reserve(area)?,
          CursorUpdate::Preserve => {}
        }

        retained.paint_with(bounds, &mut self.background, |pixels, background| {
          let Ok(parts) = bounds.parts();

          for &clip in parts {
            let Ok(()) = paint_list_clipped(&list, pixels, layout, Some(clip));
          }

          match cursor_repair {
            CursorUpdate::Repaint => {
              let Ok(()) = background.save(pixels, layout, area);

              paint_cursor(pixels, layout, logical, cursor)
            }
            CursorUpdate::Preserve => Ok(()),
          }
        })?;
      }
      Repair::Cursor(bounds) => {
        self.background.reserve(area)?;
        retained.paint_with(bounds, &mut self.background, |pixels, background| {
          let Ok(()) = background.restore(pixels, layout);
          let Ok(()) = background.save(pixels, layout, area);

          paint_cursor(pixels, layout, logical, cursor)
        })?;
      }
      Repair::None => {}
    }

    self.drawn = Some(Rendered {
      configuration,
      revision: Some(revision),
    });

    Ok(())
  }

  fn update_change(
    unchanged: Equality,
    extent: Size<u32>,
    revision: &SceneRevision,
    previous: Option<&SceneRevision>,
  ) -> Result<SceneDamage, Never> {
    match (previous, unchanged) {
      (Some(before), Equality::Equal) => revision.changes(before, extent),
      (_, Equality::Unequal) | (None, Equality::Equal) => Ok(SceneDamage::Full),
    }
  }
}

fn direct_pixels(desktop: &Desktop, extent: Size<u32>) -> Result<Option<&[u8]>, Never> {
  let Ok(display) = desktop.primary_display();
  let Ok(cursor) = desktop.cursor_image_on(display);

  match (cursor, desktop.gains) {
    (super::CursorImage::Hidden, [256, 256, 256]) => {}
    _ => return Ok(None),
  }

  let Ok(source) = super::packed_output(desktop, display, super::Audience::Display);
  let frame = match source.reject(|frame| frame.size != extent) {
    Some(frame) => frame,
    None => return Ok(None),
  };

  frame.opaque_pixels()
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
    let Ok(changed_cursor) = PixelRegions::collect(before.into_iter().chain(after).map(|area| {
      let Ok(bounds) = area.bounds();
      bounds
    }));

    match (scene_damage, changed_cursor) {
      (None, None) => Ok(Self::None),
      (None, Some(cursor)) => Ok(match cursor_change {
        Equality::Equal => Self::None,
        Equality::Unequal => Self::Cursor(cursor),
      }),
      (Some(bounds), None) => Ok(Self::Pictures {
        bounds,
        cursor: CursorUpdate::Preserve,
      }),
      (Some(pictures), Some(cursor)) => Self::pictures(pictures, cursor_change, cursor),
    }
  }

  fn pictures(
    pictures: PixelRegions,
    movement: Equality,
    cursor: PixelRegions,
  ) -> Result<Self, Never> {
    let Ok(repair) = match (movement, cursor) {
      (Equality::Equal, PixelRegions::One(area)) => CursorUpdate::stationary(pictures, area),
      (Equality::Unequal, PixelRegions::One(_))
      | (Equality::Equal | Equality::Unequal, PixelRegions::Pair(_)) => Ok(CursorUpdate::Repaint),
    };
    let Ok(bounds) = match repair {
      CursorUpdate::Preserve => Ok(pictures),
      CursorUpdate::Repaint => SceneDamage::union(pictures, cursor),
    };

    Ok(Self::Pictures {
      bounds,
      cursor: repair,
    })
  }
}
