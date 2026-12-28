//! A floating window gesture produces geometry requests from pointer motion.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle};
use console_core_state_machine::Never;

#[derive(Clone, Copy)]
pub enum Gesture {
  Move,
  Resize,
}

#[derive(Clone, Copy)]
pub struct Grab<Button> {
  pub window: u64,
  pub button: Button,
  pub at: Point<i32>,
  pub area: Rectangle<i32>,
  pub bounds: Rectangle<i32>,
  pub gesture: Gesture,
}

#[derive(Clone, Copy)]
pub enum Drag<Button> {
  Idle,
  Active(Grab<Button>),
}

pub enum Request<Button> {
  Begin(Grab<Button>),
  Motion(Point<i32>),
  Release(Button),
  Cancel,
}

pub enum Effect {
  None,
  Capture,
  Place { window: u64, area: Rectangle<i32> },
  Release,
}

impl<Button: Copy + Eq> Drag<Button> {
  pub fn handle(&mut self, request: Request<Button>) -> Result<Effect, Never> {
    let (state, effect) = match (*self, request) {
      (Self::Idle, Request::Begin(grab)) => (Self::Active(grab), Effect::Capture),
      (Self::Active(grab), Request::Motion(at)) => {
        let Ok(area) = grab.updated(at);
        (
          *self,
          Effect::Place {
            window: grab.window,
            area,
          },
        )
      }
      (Self::Active(grab), Request::Release(button)) => {
        let Ok(drag) = self.handle_button(grab, button);
        drag
      }
      (Self::Active(_), Request::Cancel) => (Self::Idle, Effect::Release),
      (Self::Idle, Request::Motion(_) | Request::Release(_) | Request::Cancel)
      | (Self::Active(_), Request::Begin(_)) => (*self, Effect::None),
    };
    *self = state;
    Ok(effect)
  }

  fn handle_button(
    &mut self,
    grab: Grab<Button>,
    button: Button,
  ) -> Result<(Drag<Button>, Effect), Never> {
    Ok(match Equality::from(grab.button == button) {
      Equality::Equal => (Self::Idle, Effect::Release),
      Equality::Unequal => (*self, Effect::None),
    })
  }
}

impl<Button> Grab<Button> {
  fn updated(&self, at: Point<i32>) -> Result<Rectangle<i32>, Never> {
    let dx = at.x.within_limits_subtract(self.at.x);
    let dy = at.y.within_limits_subtract(self.at.y);
    let mut area = self.area;

    match self.gesture {
      Gesture::Move => {
        area.origin.x = self.area.origin.x.within_limits_add(dx);
        area.origin.y = self.area.origin.y.within_limits_add(dy);
      }
      Gesture::Resize => {
        let Ok(end) = self.bounds.end();
        let width = end.x.within_limits_subtract(self.area.origin.x).max(1);
        let height = end.y.within_limits_subtract(self.area.origin.y).max(1);
        area.size.width = self.area.size.width.within_limits_add(dx).clamp(1, width);
        area.size.height = self.area.size.height.within_limits_add(dy).clamp(1, height);
      }
    }

    Ok(area)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;

  #[test]
  fn resizing_respects_the_far_edge_of_an_offset_output() {
    let grab = Grab {
      window: 4,
      button: 1,
      at: Point { x: 1000, y: 170 },
      area: Rectangle {
        origin: Point { x: 900, y: 100 },
        size: Size {
          width: 100,
          height: 70,
        },
      },
      bounds: Rectangle {
        origin: Point { x: 800, y: 24 },
        size: Size {
          width: 400,
          height: 300,
        },
      },
      gesture: Gesture::Resize,
    };
    let Ok(updated) = grab.updated(Point { x: 1400, y: 500 });

    assert_eq!(updated.origin, Point { x: 900, y: 100 });
    assert_eq!(
      updated.size,
      Size {
        width: 300,
        height: 224
      }
    );
  }
}
