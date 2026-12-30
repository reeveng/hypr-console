//! Vertical scrollbars for lists, using their viewport height and scroll range.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use core::cmp::Ordering;

use console_core_color::palette::Wearing;
use console_core_geometry::{Containment, Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32, whole_i32};
use console_core_shapes::{Edge, Panel, Round, Shape};
use console_draw_surface::PointerEvent;

use crate::canvas::{Area, AreaLayout};

pub const GUTTER: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scrollbar {
  track: Area,
  thumb: Area,
  maximum: i32,
  scroll: i32,
}

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "a Grab preserves the vertical offset from the thumb in logical pixels"
  )
)]
pub struct Grab(f64);

#[derive(Clone, Copy, Default)]
pub enum Drag {
  #[default]
  Idle,
  Holding(Grab),
}

#[derive(Debug, PartialEq)]
pub enum Interaction {
  Content(Point<f64>),
  ScrollTo(i32),
  Ignore,
}

impl Drag {
  pub fn pointer<A>(
    &mut self,
    frame: &crate::canvas::Frame<A>,
    scroll: i32,
    event: PointerEvent,
  ) -> Result<Interaction, Never> {
    match event {
      PointerEvent::Down { at: (x, y) } => self.press(frame.scrollbar, Point { x, y }),
      PointerEvent::Moved { at: (x, y) } => self.moved(frame.scrollbar, Point { x, y }),
      PointerEvent::Scrolled { by } => {
        let next = (f64::from(scroll) + by).clamp(0.0, f64::from(frame.max_scroll.max(0)));
        let Ok(position) = toward_zero_i32(next);
        Ok(
          (position != scroll)
            .then_some(position)
            .map_or(Interaction::Ignore, Interaction::ScrollTo),
        )
      }
      PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left
      | PointerEvent::Pinched { .. } => {
        *self = Self::Idle;
        Ok(Interaction::Ignore)
      }
    }
  }

  fn press(&mut self, bar: Option<Scrollbar>, at: Point<f64>) -> Result<Interaction, Never> {
    let hit = bar.and_then(|track| {
      let Ok(press) = track.press(at);
      press
    });

    match hit {
      Some(Press { grab, scroll }) => {
        *self = Self::Holding(grab);
        Ok(scroll.map_or(Interaction::Ignore, Interaction::ScrollTo))
      }
      None => {
        *self = Self::Idle;
        Ok(Interaction::Content(at))
      }
    }
  }

  fn moved(&mut self, bar: Option<Scrollbar>, at: Point<f64>) -> Result<Interaction, Never> {
    match (*self, bar) {
      (Self::Holding(grab), Some(track)) => track.position(at, grab).map(Interaction::ScrollTo),
      (Self::Idle, _) | (Self::Holding(_), None) => {
        *self = Self::Idle;
        Ok(Interaction::Ignore)
      }
    }
  }
}

pub struct Press {
  pub grab: Grab,
  pub scroll: Option<i32>,
}

#[derive(Clone, Copy)]
pub struct Viewport {
  pub area: Area,
  pub scroll: i32,
  pub maximum: i32,
}

impl Viewport {
  pub(crate) fn reveal(self, target: Area) -> Result<Option<i32>, Never> {
    let left = target.origin.x.max(self.area.origin.x);
    let right = target.origin.x.within_limits_add(target.size.width);
    let view_right = self.area.origin.x.within_limits_add(self.area.size.width);

    match (
      left.cmp(&right.min(view_right)),
      target.size.height,
      self.area.size.height,
    ) {
      (Ordering::Less, 1.., 1..) => {}
      (Ordering::Equal | Ordering::Greater, _, _)
      | (Ordering::Less, ..=0, _)
      | (Ordering::Less, 1.., ..=0) => return Ok(None),
    }

    let top = target.origin.y.within_limits_subtract(self.area.origin.y);
    let height = target.size.height.min(self.area.size.height);
    let bottom = top.within_limits_add(height);
    let adjustment = top
      .min(0)
      .within_limits_add(bottom.within_limits_subtract(self.area.size.height).max(0));
    let offset = self
      .scroll
      .within_limits_add(adjustment)
      .clamp(0, self.maximum.max(0));
    Ok(Some(offset))
  }
}

impl Scrollbar {
  pub fn new(view: Viewport) -> Result<Option<Self>, Never> {
    let height = view.area.size.height.within_limits_subtract(12);

    match (view.maximum, height, view.area.size.width.cmp(&GUTTER)) {
      (1.., 2.., Ordering::Equal | Ordering::Greater) => {}
      (..=0, _, _) | (1.., ..=1, _) | (1.., 2.., Ordering::Less) => return Ok(None),
    }

    let Ok(right) = view.area.right();
    let track = Area {
      origin: Point {
        x: right.within_limits_subtract(GUTTER),
        y: view.area.origin.y.within_limits_add(6),
      },
      size: Size {
        width: GUTTER,
        height,
      },
    };
    let extent = i64::from(view.area.size.height).within_limits_add(i64::from(view.maximum));
    let proportion = i64::from(height)
      .within_limits_multiply(i64::from(view.area.size.height))
      .within_limits_divide(extent);
    let Ok(preferred) = fitted::<_, i32>(proportion);
    let visible = preferred.max(26).min(height.within_limits_subtract(1));
    let travel = height.within_limits_subtract(visible);
    let scroll = view.scroll.clamp(0, view.maximum);
    let progress = i64::from(travel)
      .within_limits_multiply(i64::from(scroll))
      .within_limits_divide(i64::from(view.maximum));
    let Ok(offset) = fitted::<_, i32>(progress);
    let thumb = Area {
      origin: Point {
        x: track.origin.x.within_limits_add(4),
        y: track.origin.y.within_limits_add(offset),
      },
      size: Size {
        width: 8,
        height: visible,
      },
    };
    Ok(Some(Self {
      track,
      thumb,
      maximum: view.maximum,
      scroll,
    }))
  }

  pub fn paint(self, shapes: &mut Vec<Shape>, colors: &Wearing) -> Result<(), Never> {
    let rail = Area {
      origin: Point {
        x: self.thumb.origin.x,
        y: self.track.origin.y,
      },
      size: Size {
        width: self.thumb.size.width,
        height: self.track.size.height,
      },
    };

    for (area, fill) in [(rail, colors.ground), (self.thumb, colors.edge)] {
      let Ok(size) = area.pixel_size();
      shapes.push(Shape::Panel(Panel {
        at: area.origin,
        size,
        round: Round(4),
        fill,
        edge: Edge::None,
      }));
    }

    Ok(())
  }

  pub fn press(self, at: Point<f64>) -> Result<Option<Press>, Never> {
    let Ok(inside) = self.track.contains_point(at);

    match inside {
      Containment::Inside => {}
      Containment::Outside => return Ok(None),
    }

    let offset = at.y - f64::from(self.thumb.origin.y);
    let height = f64::from(self.thumb.size.height);
    let press = match console_core_arithmetic::checked_in(offset, 0.0..height) {
      Ok(_) => {
        let Ok(travel) = self.travel();
        let exact_top = f64::from(self.track.origin.y)
          + f64::from(travel) * (f64::from(self.scroll) / f64::from(self.maximum));
        Press {
          grab: Grab(at.y - exact_top),
          scroll: None,
        }
      }
      Err(_out_of_range) => {
        let grab = Grab(height * 0.5);
        let Ok(position) = self.position(at, grab);
        Press {
          grab,
          scroll: Some(position),
        }
      }
    };
    Ok(Some(press))
  }

  pub fn position(self, at: Point<f64>, grab: Grab) -> Result<i32, Never> {
    let Grab(grip) = grab;
    let Ok(travel) = self.travel();
    let offset = (at.y - f64::from(self.track.origin.y) - grip).clamp(0.0, f64::from(travel));
    let Ok(position) = whole_i32(offset / f64::from(travel) * f64::from(self.maximum));
    Ok(position)
  }

  fn travel(self) -> Result<i32, Never> {
    Ok(
      self
        .track
        .size
        .height
        .within_limits_subtract(self.thumb.size.height)
        .max(1),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn fixture() -> Result<Scrollbar, Never> {
    Ok(Scrollbar {
      track: Area {
        origin: Point { x: 340, y: 100 },
        size: Size {
          width: 16,
          height: 200,
        },
      },
      thumb: Area {
        origin: Point { x: 344, y: 100 },
        size: Size {
          width: 8,
          height: 50,
        },
      },
      maximum: 600,
      scroll: 0,
    })
  }

  #[test]
  fn releasing_or_losing_the_bar_ends_a_drag() {
    let Ok(bar) = fixture();
    let mut frame = crate::canvas::Frame::<()>::default();
    let mut drag = Drag::Idle;
    let down = PointerEvent::Down { at: (347.0, 120.0) };
    let moved = PointerEvent::Moved { at: (347.0, 195.0) };

    for event in [
      PointerEvent::Up,
      PointerEvent::Left,
      PointerEvent::Cancelled,
      PointerEvent::Pinched { by: 1.0 },
    ] {
      frame.scrollbar = Some(bar);
      assert_eq!(drag.pointer(&frame, 0, down), Ok(Interaction::Ignore));
      assert_eq!(
        drag.pointer(&frame, 0, moved),
        Ok(Interaction::ScrollTo(300))
      );
      assert_eq!(drag.pointer(&frame, 300, event), Ok(Interaction::Ignore));
      assert_eq!(drag.pointer(&frame, 300, moved), Ok(Interaction::Ignore));
    }

    assert_eq!(drag.pointer(&frame, 0, down), Ok(Interaction::Ignore));
    frame.scrollbar = None;
    assert_eq!(drag.pointer(&frame, 0, moved), Ok(Interaction::Ignore));
    frame.scrollbar = Some(bar);
    assert_eq!(drag.pointer(&frame, 0, moved), Ok(Interaction::Ignore));
  }

  #[test]
  fn wheel_clamps_and_only_emits_a_change() {
    let mut frame = crate::canvas::Frame::<()>::default();
    frame.max_scroll = 90;
    let mut drag = Drag::Idle;
    let wheel = PointerEvent::Scrolled { by: 200.0 };
    assert_eq!(
      drag.pointer(&frame, 10, wheel),
      Ok(Interaction::ScrollTo(90))
    );
    assert_eq!(drag.pointer(&frame, 90, wheel), Ok(Interaction::Ignore));
    assert!(matches!(
      drag.pointer(&frame, 0, PointerEvent::Down { at: (4.0, 7.0) }),
      Ok(Interaction::Content(_))
    ));
  }

  #[test]
  fn the_scrollbar_tracks_the_pointer_and_reaches_both_ends() -> std::io::Result<()> {
    let Ok(bar) = fixture();
    let Ok(pressed) = bar.press(Point { x: 347.0, y: 120.0 });
    let thumb =
      pressed.ok_or_else(|| std::io::Error::other("The thumb did not accept the press"))?;
    assert_eq!(thumb.scroll, None);
    assert_eq!(
      bar.position(Point { x: 347.0, y: 195.0 }, thumb.grab),
      Ok(300)
    );
    assert_eq!(
      bar.position(Point { x: 347.0, y: 380.0 }, thumb.grab),
      Ok(600)
    );
    assert_eq!(bar.position(Point { x: 347.0, y: 85.0 }, thumb.grab), Ok(0));
    let Ok(clicked) = bar.press(Point { x: 342.0, y: 200.0 });
    let track =
      clicked.ok_or_else(|| std::io::Error::other("The track did not accept the press"))?;
    assert_eq!(track.scroll, Some(300));
    assert_eq!(
      bar.position(Point { x: 342.0, y: 210.0 }, track.grab),
      Ok(340)
    );
    assert!(matches!(bar.press(Point { x: 339.0, y: 200.0 }), Ok(None)));
    Ok(())
  }
}
