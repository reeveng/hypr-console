//! Keep the upright scene and repair the changes missed by each scanout buffer.

use super::cursor_background::{CursorBackground, CursorUpdate, cursor_area};
use super::{
  FrameLayout, INVALID_SCANOUT, PIXEL_BYTES, Scanout, paint_cursor, paint_list_clipped,
  rotate_region, rotate_scanout,
};
use crate::desktop::{
  CursorImage, Desktop, DisplayList, SceneDamage, SceneRevision, output::Display,
};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, PixelRegions, Rectangle};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_screen_orientation::Transform;
use console_operating_system::kms::Slot;
use std::io;

type PaintScene<Context> = fn(
  &mut Context,
  &DisplayList<'_>,
  &mut [u8],
  FrameLayout,
  Option<Bounds<u32>>,
) -> Result<(), Never>;

#[derive(Default)]
pub struct RetainedScanout {
  pub primary_cursor: super::Cursor,
  upright: Vec<u8>,
  under_cursor: CursorBackground,
  scene: Option<RenderedScene>,
  display_revision: Option<RenderedScene>,
  first: BufferContents,
  second: BufferContents,
}

struct RenderedScene {
  transform: Transform,
  revision: SceneRevision,
}

#[derive(Default, Clone, Copy)]
enum BufferContents {
  #[default]
  Repaint,
  Retained {
    cursor: BufferCursor,
    pending: Option<PixelRegions>,
  },
}

#[derive(Clone, Copy)]
enum BufferCursor {
  Current(Option<Rectangle<u32>>),
  Obsolete(Option<Rectangle<u32>>),
}

#[derive(Debug, PartialEq, Eq)]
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

  fn repair(self, pictures: Option<PixelRegions>) -> Result<CursorRepair, Never> {
    let current = match self {
      Self::Obsolete(area) => return Ok(CursorRepair::Replace(area)),
      Self::Current(area) => area,
    };
    let (previous, damage) = match current.zip(pictures) {
      None => return Ok(CursorRepair::Preserve),
      Some(pair) => pair,
    };
    let Ok(cursor) = previous.bounds();
    let Ok(update) = CursorUpdate::stationary(damage, cursor);

    Ok(match update {
      CursorUpdate::Preserve => CursorRepair::Preserve,
      CursorUpdate::Repaint => CursorRepair::Replace(Some(previous)),
    })
  }
}

impl BufferContents {
  fn invalidate(
    &mut self,
    pictures: Option<PixelRegions>,
    changed: Equality,
  ) -> Result<(), Never> {
    match self {
      Self::Repaint => {}
      Self::Retained { cursor, pending } => {
        let Ok(()) = cursor.invalidate(changed);

        let Ok(combined) = SceneDamage::combine(*pending, pictures);
        *pending = combined;
      }
    }

    Ok(())
  }
}

pub(crate) struct DisplayUpdate {
  revision: RenderedScene,
  first: BufferContents,
  second: BufferContents,
  pub(crate) clip: Option<PixelRegions>,
}

impl BufferContents {
  fn display_clip(
    &mut self,
    full: Bounds<u32>,
    current: Option<Rectangle<u32>>,
  ) -> Result<Option<PixelRegions>, Never> {
    let old = core::mem::replace(
      self,
      BufferContents::Retained {
        cursor: BufferCursor::Current(current),
        pending: None,
      },
    );
    let (pending, previous) = match old {
      BufferContents::Repaint => return Ok(Some(PixelRegions::One(full))),
      BufferContents::Retained { pending, cursor } => (pending, cursor),
    };
    let Ok(parts) = pending.as_ref().map(PixelRegions::parts).transpose();
    let cursor_changes = match previous {
      BufferCursor::Obsolete(area) => [area, current],
      BufferCursor::Current(_) => [None, None],
    };
    let cursor_bounds = cursor_changes.into_iter().flatten().map(|area| {
      let Ok(bounds) = area.bounds();
      bounds
    });
    let Ok(regions) =
      SceneDamage::repairs(parts.into_iter().flatten().copied().chain(cursor_bounds));
    // Two dispatches share the destination without a write-after-write barrier.
    // Coalesce overlapping damage so each pixel has a single writer.
    match regions {
      Some(PixelRegions::Pair([a, b])) => {
        let Ok(common) = a.intersect(b);
        let Ok(size) = common.size();
        match (size.width, size.height) {
          (0, _) | (_, 0) => Ok(regions),
          _ => {
            let Ok(both) = a.union(b);
            Ok(Some(PixelRegions::One(both)))
          }
        }
      }
      Some(PixelRegions::One(_)) | None => Ok(regions),
    }
  }
}

impl RetainedScanout {
  #[doc = "Preview repairs for both slots. A refused submission leaves both histories unchanged."]
  pub(crate) fn display_damage(
    &self,
    revision: SceneRevision,
    display: Display,
    cursor: CursorImage<'_>,
    slot: Slot,
  ) -> Result<DisplayUpdate, Never> {
    let extent = display.geometry.pixels;
    let Ok(changes) = match &self.display_revision {
      Some(previous) if previous.transform == display.transform => {
        revision.changes(&previous.revision, extent)
      }
      Some(_) | None => Ok(SceneDamage::Full),
    };
    let (mut first, mut second) = (self.first, self.second);

    match changes {
      SceneDamage::Full => {
        first = BufferContents::Repaint;
        second = BufferContents::Repaint;
      }
      SceneDamage::Partial {
        pictures,
        cursor: motion,
      } => {
        let Ok(()) = first.invalidate(pictures, motion);
        let Ok(()) = second.invalidate(pictures, motion);
      }
    }

    let contents = match slot {
      Slot::First => &mut first,
      Slot::Second => &mut second,
    };
    let Ok(current) = cursor_area(display.geometry, cursor);
    let Ok(full) = Bounds::new(0, 0, extent.width, extent.height);
    let Ok(clip) = contents.display_clip(full, current);

    Ok(DisplayUpdate {
      revision: RenderedScene {
        transform: display.transform,
        revision,
      },
      first,
      second,
      clip,
    })
  }

  pub(crate) fn submitted(&mut self, update: DisplayUpdate) -> Result<(), Never> {
    self.scene = None;
    self.display_revision = Some(update.revision);
    self.first = update.first;
    self.second = update.second;
    Ok(())
  }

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
      (&mut (), |_, scene, bytes, rows, clip| {
        paint_list_clipped(scene, bytes, rows, clip)
      }),
    )
  }

  pub fn paint_accelerated(
    &mut self,
    desktop: &Desktop,
    display: Display,
    target: &mut [u8],
    layout: FrameLayout,
    slot: Slot,
    renderer: &mut super::accelerated::Accelerated,
  ) -> io::Result<()> {
    self.paint_with(
      desktop,
      display,
      target,
      layout,
      slot,
      (renderer, super::accelerated::Accelerated::paint),
    )
  }

  fn paint_with<Context>(
    &mut self,
    desktop: &Desktop,
    display: Display,
    target: &mut [u8],
    layout: FrameLayout,
    slot: Slot,
    painter: (&mut Context, PaintScene<Context>),
  ) -> io::Result<()> {
    {
      self.display_revision = None;
    }
    let scanout = Self::paint_scanout(display, target, layout)?;
    let extent = display.geometry.pixels;
    let pitch = extent
      .width
      .checked_mul(PIXEL_BYTES)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
    let picture = FrameLayout { extent, pitch };
    let Ok(cursor) = desktop.primary_cursor(display, self.primary_cursor);
    let Ok(list) = desktop.display_list(display, super::Audience::Display);
    let Ok(revision) = desktop.scene_revision(&list, cursor);
    let previous = self
      .scene
      .as_ref()
      .reject(|scene| scene.transform != display.transform);
    let Ok(changes) = match previous {
      Some(scene) => revision.changes(&scene.revision, extent),
      None => Ok(SceneDamage::Full),
    };

    self.repaint(&list, (&scanout, picture), changes, painter)?;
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
    list: &DisplayList<'_>,
    (target, picture): (&Scanout<'_>, FrameLayout),
    changes: SceneDamage,
    (context, paint): (&mut Context, PaintScene<Context>),
  ) -> io::Result<()> {
    match changes {
      SceneDamage::Full => {
        target.prepare_scratch(picture, &mut self.upright)?;
        let Ok(()) = paint(context, list, &mut self.upright, picture, None);
        self.first = BufferContents::Repaint;
        self.second = BufferContents::Repaint;
      }
      SceneDamage::Partial { pictures, cursor } => {
        let Ok(parts) = pictures.as_ref().map(PixelRegions::parts).transpose();

        for &bounds in parts.into_iter().flatten() {
          let Ok(()) = paint(context, list, &mut self.upright, picture, Some(bounds));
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
        let Ok(parts) = pending.as_ref().map(PixelRegions::parts).transpose();
        let changed = parts.into_iter().flatten().map(|bounds| {
          let Ok(origin) = bounds.top_left();
          let Ok(size) = bounds.size();

          Rectangle { origin, size }
        });

        for region in changed.chain(previous_area) {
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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::{Point, Size};

  #[test]
  fn a_missed_bar_update_and_moving_cursor_repair_two_small_regions_once() {
    let Ok(full) = Bounds::new(0, 0, 2560, 1600);
    let Ok(bar) = Bounds::new(2496, 1480, 2560, 1560);
    let cursor = |x, y| Rectangle {
      origin: Point { x, y },
      size: Size {
        width: 32,
        height: 32,
      },
    };
    let mut slot = BufferContents::Repaint;
    assert_eq!(
      slot.display_clip(full, Some(cursor(10, 12))),
      Ok(Some(PixelRegions::One(full)))
    );
    let Ok(()) = slot.invalidate(Some(PixelRegions::One(bar)), Equality::Equal);
    let Ok(()) = slot.invalidate(None, Equality::Unequal);
    let current = Some(cursor(22, 18));
    let Ok(both) = Bounds::new(10, 12, 54, 50);
    assert_eq!(
      slot.display_clip(full, current),
      Ok(Some(PixelRegions::Pair([both, bar])))
    );
    assert_eq!(slot.display_clip(full, current), Ok(None));
  }

  #[test]
  fn scanout_preserves_a_stationary_cursor_between_pending_bands() -> io::Result<()> {
    let area = Rectangle {
      origin: Point { x: 10, y: 120 },
      size: Size {
        width: 9,
        height: 13,
      },
    };
    let mut slot = BufferContents::Retained {
      cursor: BufferCursor::Current(Some(area)),
      pending: None,
    };
    let Ok(top) = Bounds::new(0, 0, 800, 60);
    let Ok(bottom) = Bounds::new(0, 420, 800, 480);

    for band in [top, bottom] {
      let Ok(()) = slot.invalidate(Some(PixelRegions::One(band)), Equality::Equal);
    }

    let (cursor, pending) = match slot {
      BufferContents::Retained { cursor, pending } => (cursor, pending),
      BufferContents::Repaint => return Err(io::Error::other("unexpected full repaint")),
    };
    assert_eq!(pending, Some(PixelRegions::Pair([top, bottom])));
    assert!(matches!(cursor.repair(pending), Ok(CursorRepair::Preserve)));
    let Ok(under_cursor) = area.bounds();
    assert_eq!(
      cursor.repair(Some(PixelRegions::One(under_cursor))),
      Ok(CursorRepair::Replace(Some(area)))
    );
    Ok(())
  }
}
