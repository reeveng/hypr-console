//! Keep the upright scene and repair the changes missed by each scanout buffer.

use super::cursor_background::{CursorBackground, cursor_area};
use super::{
  FrameLayout, INVALID_SCANOUT, PIXEL_BYTES, Scanout, paint_cursor, paint_scene_clipped,
  rotate_region, rotate_scanout,
};
use crate::desktop::{CursorImage, Desktop, SceneDamage, SceneRevision, output::Display};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_screen_orientation::Transform;
use console_operating_system::kms::Slot;
use std::io;

type PaintScene<Context> = fn(
  &mut Context,
  &Desktop,
  Display,
  &mut [u8],
  FrameLayout,
  Option<Bounds<u32>>,
) -> Result<(), Never>;

#[derive(Default)]
pub struct RetainedScanout {
  upright: Vec<u8>,
  under_cursor: CursorBackground,
  scene: Option<RenderedScene>,
  first: BufferContents,
  second: BufferContents,
}

struct RenderedScene {
  transform: Transform,
  revision: SceneRevision,
}

#[derive(Default)]
enum BufferContents {
  #[default]
  Repaint,
  Retained {
    cursor: BufferCursor,
    pending: Option<Bounds<u32>>,
  },
}

#[derive(Clone, Copy)]
enum BufferCursor {
  Current(Option<Rectangle<u32>>),
  Obsolete(Option<Rectangle<u32>>),
}

enum CursorRepair {
  Preserve,
  Replace(Option<Rectangle<u32>>),
}

impl BufferCursor {
  fn invalidate(&mut self, changed: Equality) -> Result<(), Never> {
    match (*self, changed) {
      (Self::Current(old), Equality::Unequal) => *self = Self::Obsolete(old),
      (Self::Current(_), Equality::Equal) | (Self::Obsolete(_), _) => {}
    }

    Ok(())
  }

  fn repair(self, pictures: Option<Bounds<u32>>) -> Result<CursorRepair, Never> {
    match (self, pictures) {
      (Self::Obsolete(previous), _) => Ok(CursorRepair::Replace(previous)),
      (Self::Current(None), _) | (Self::Current(Some(_)), None) => Ok(CursorRepair::Preserve),
      (Self::Current(Some(previous)), Some(damage)) => {
        let Ok(cursor) = previous.bounds();
        let Ok(overlap) = cursor.intersect(damage);
        let Ok(size) = overlap.size();

        Ok(match size {
          Size { width: 0, .. } | Size { height: 0, .. } => CursorRepair::Preserve,
          Size { .. } => CursorRepair::Replace(Some(previous)),
        })
      }
    }
  }
}

impl BufferContents {
  fn invalidate(
    &mut self,
    pictures: Option<Bounds<u32>>,
    changed: Equality,
  ) -> Result<(), Never> {
    match self {
      Self::Repaint => {}
      Self::Retained { cursor, pending } => {
        let Ok(()) = cursor.invalidate(changed);

        match (pictures, *pending) {
          (Some(bounds), Some(earlier)) => {
            let Ok(combined) = earlier.union(bounds);
            *pending = Some(combined);
          }
          (Some(bounds), None) => *pending = Some(bounds),
          (None, _) => {}
        }
      }
    }

    Ok(())
  }
}

impl RetainedScanout {
  pub fn paint(
    &mut self,
    desktop: &Desktop,
    display: Display,
    target: &mut [u8],
    layout: FrameLayout,
    slot: Slot,
  ) -> io::Result<()> {
    self.paint_with(
      desktop,
      display,
      target,
      layout,
      slot,
      (&mut (), |_, scene, output, bytes, rows, clip| {
        paint_scene_clipped(scene, output, bytes, rows, clip)
      }),
    )
  }

  pub(crate) fn paint_with<Context>(
    &mut self,
    desktop: &Desktop,
    display: Display,
    target: &mut [u8],
    layout: FrameLayout,
    slot: Slot,
    painter: (&mut Context, PaintScene<Context>),
  ) -> io::Result<()> {
    let scanout = Self::paint_scanout(display, target, layout)?;
    let extent = display.geometry.pixels;
    let pitch = extent
      .width
      .checked_mul(PIXEL_BYTES)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
    let picture = FrameLayout { extent, pitch };
    let Ok(cursor) = desktop.cursor_image_on(display);
    let Ok(revision) = desktop.scene_revision(display, cursor);
    let previous = self
      .scene
      .as_ref()
      .reject(|scene| scene.transform != display.transform);
    let Ok(changes) = match previous {
      Some(scene) => revision.changes(&scene.revision, extent),
      None => Ok(SceneDamage::Full),
    };

    self.repaint(desktop, display, picture, &scanout, changes, painter)?;
    self.scene = Some(RenderedScene {
      transform: display.transform,
      revision,
    });

    self.write(scanout, slot, display, picture, cursor)
  }

  fn paint_scanout(
    display: Display,
    target: &mut [u8],
    layout: FrameLayout,
  ) -> io::Result<Scanout<'_>> {
    match Equality::from(display.panel_size == layout.extent) {
      Equality::Equal => {}
      Equality::Unequal => return Err(io::Error::other(INVALID_SCANOUT)),
    }

    Scanout::from_buffer(layout, target)
  }

  fn repaint<Context>(
    &mut self,
    desktop: &Desktop,
    display: Display,
    picture: FrameLayout,
    target: &Scanout<'_>,
    changes: SceneDamage,
    (context, paint): (&mut Context, PaintScene<Context>),
  ) -> io::Result<()> {
    match changes {
      SceneDamage::Full => {
        target.prepare_scratch(picture, &mut self.upright)?;
        let Ok(()) = paint(context, desktop, display, &mut self.upright, picture, None);
        self.first = BufferContents::Repaint;
        self.second = BufferContents::Repaint;
      }
      SceneDamage::Partial { pictures, cursor } => {
        match pictures {
          Some(bounds) => {
            let Ok(()) = paint(
              context,
              desktop,
              display,
              &mut self.upright,
              picture,
              Some(bounds),
            );
          }
          None => {}
        }

        let Ok(()) = self.first.invalidate(pictures, cursor);
        let Ok(()) = self.second.invalidate(pictures, cursor);
      }
    }

    Ok(())
  }

  fn write(
    &mut self,
    mut target: Scanout<'_>,
    slot: Slot,
    display: Display,
    picture: FrameLayout,
    cursor: CursorImage<'_>,
  ) -> io::Result<()> {
    let contents = match slot {
      Slot::First => &mut self.first,
      Slot::Second => &mut self.second,
    };
    let previous = core::mem::take(contents);
    let Ok(area) = cursor_area(display.geometry, cursor);

    let repair_cursor = match previous {
      BufferContents::Repaint => CursorRepair::Replace(None),
      BufferContents::Retained {
        cursor: buffer_cursor,
        pending,
      } => {
        let Ok(repair) = buffer_cursor.repair(pending);
        let previous_area = match repair {
          CursorRepair::Replace(old) => old,
          CursorRepair::Preserve => None,
        };
        let changed = pending.map(|bounds| {
          let Ok(origin) = bounds.top_left();
          let Ok(size) = bounds.size();

          Rectangle { origin, size }
        });

        for region in changed.into_iter().chain(previous_area) {
          rotate_region(display.transform, &self.upright, &mut target, region)?;
        }

        repair
      }
    };

    let overlay = match repair_cursor {
      CursorRepair::Replace(_) => area,
      CursorRepair::Preserve => None,
    };

    match overlay {
      Some(region) => {
        self.under_cursor.reserve(Some(region))?;
        let Ok(()) = self
          .under_cursor
          .save(&mut self.upright, picture, Some(region));
        let Ok(()) = paint_cursor(&mut self.upright, picture, display.geometry.logical, cursor);
      }
      None => {}
    }

    let written = match (previous, overlay) {
      (BufferContents::Repaint, _) => rotate_scanout(display.transform, &self.upright, target),
      (BufferContents::Retained { .. }, Some(region)) => {
        rotate_region(display.transform, &self.upright, &mut target, region)
      }
      (BufferContents::Retained { .. }, None) => Ok(()),
    };

    match overlay {
      Some(_region) => {
        let Ok(()) = self.under_cursor.restore(&mut self.upright, picture);
      }
      None => {}
    }

    written?;
    *contents = BufferContents::Retained {
      cursor: BufferCursor::Current(area),
      pending: None,
    };

    Ok(())
  }
}
