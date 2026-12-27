//! Commands for rendering one compositor view into an output or capture target.
//!
//! An adapter sets up the renderer and supplies its image resources. Renderers
//! consume commands in order, from the background toward the viewer. The
//! presentation adapter owns submission, output synchronization, and release
//! of any image resource still in use.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Bounds, Rectangle, Size};
use console_core_screen_orientation::PictureTransform;
use console_core_state_machine::Never;

#[derive(Clone, Copy)]
pub struct Target {
  pub logical: Size<u32>,
  pub pixels: Size<u32>,
  #[doc = "When present, only the specified destination pixels may be changed. Other pixels already contain valid output."]
  pub clip: Option<Bounds<u32>>,
}

pub struct Image<Resource> {
  pub resource: Resource,
  #[doc = "Placement in target-local logical units."]
  pub area: Rectangle<i32>,
  #[doc = "Region in upright image pixels, before stretching to the placement rectangle."]
  pub crop: Option<Rectangle<f64>>,
  pub transform: PictureTransform,
}

pub enum Draw<Resource> {
  Clear([u8; 3]),
  Image(Image<Resource>),
  Border(Border),
}

pub trait Renderer<Resource> {
  type Error;
  type Submission;

  #[doc = "Render the commands in order. A submission owns any access that continues after this call and tells its adapter when the result and resources are ready."]
  fn render(
    &mut self,
    target: Target,
    commands: &mut dyn Iterator<Item = Draw<Resource>>,
  ) -> Result<Self::Submission, Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
  pub area: Rectangle<i32>,
  pub width: u8,
  pub color: [u8; 3],
}

impl Border {
  pub fn bounds(self) -> Result<Bounds<i32>, Never> {
    let Ok(inner) = self.area.bounds();
    let width = i32::from(self.width);

    Ok(Bounds {
      x0: inner.x0.within_limits_subtract(width),
      y0: inner.y0.within_limits_subtract(width),
      x1: inner.x1.within_limits_add(width),
      y1: inner.y1.within_limits_add(width),
    })
  }

  pub fn bands(self) -> Result<[Bounds<i32>; 4], Never> {
    let Ok(inner) = self.area.bounds();
    let Ok(outer) = self.bounds();

    Ok([
      Bounds {
        y1: inner.y0,
        ..outer
      },
      Bounds {
        y0: inner.y1,
        ..outer
      },
      Bounds {
        x0: outer.x0,
        x1: inner.x0,
        ..inner
      },
      Bounds {
        x0: inner.x1,
        x1: outer.x1,
        ..inner
      },
    ])
  }
}
