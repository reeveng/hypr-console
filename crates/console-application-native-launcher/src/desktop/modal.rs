//! The native menu paints the same selection and activation band that own
//! input. Hardware acknowledgements stay with the serial observer.
use super::{
  BLUE, Canvas, DrawingSurface, GOLD, GREEN, INK, Label, MUTED, Never, PANEL, PAPER, PINK, Point,
  Size, Write,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
  Editor,
  Keyboard,
  Move,
  Game,
  Reader,
}

use super::{CONTROL, Panel};
use console_program_contract::services::desktop::controls::TABS;

pub enum Modal {
  Keyboard(&'static [[&'static str; 8]; 4]),
  Audio,
  Packages(&'static str),
  Controls(Control),
  Status(Panel),
}

pub enum Control {
  Choose(Choice),
  Game(u32),
  Drag,
  Holding,
}

impl Choice {
  fn tile(self) -> Result<(u64, &'static str), Never> {
    Ok(match self {
      Self::Editor => (80, "Editor"),
      Self::Keyboard => (306, "Keyboard"),
      Self::Move => (532, "Move"),
      Self::Game => (758, "Game"),
      Self::Reader => (984, "Reader"),
    })
  }
}

enum Selection {
  Active,
  Idle,
}

impl From<bool> for Selection {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Active,
      false => Self::Idle,
    }
  }
}

struct Information<'a> {
  title: &'a str,
  name: &'a str,
  actions: &'a str,
  hint: &'a str,
}

impl<S: DrawingSurface> Canvas<'_, S> {
  pub(super) fn modal(&mut self, modal: Modal) -> Result<(), Never> {
    let Ok(()) = self.fill(
      Point { x: 0, y: 0 },
      Size {
        width: 1280,
        height: 672,
      },
      INK,
    );

    match modal {
      Modal::Keyboard(keys) => self.keys(keys),
      Modal::Audio => self.info(Information {
        title: "Audio",
        name: "500 Hz test tone",
        actions: "Space   Play or pause     Arrows   Volume     M   Mute",
        hint: "S   Idle sleep       Esc   Close",
      }),
      Modal::Packages(actions) => self.info(Information {
        title: "Packages",
        name: "Probe",
        actions,
        hint: "C   Calculator       L   Refresh       Esc   Exit",
      }),
      Modal::Status(tab) => self.status(tab),
      Modal::Controls(control) => self.controls(control),
    }
  }

  fn controls(&mut self, control: Control) -> Result<(), Never> {
    match control {
      Control::Choose(active) => self.chooser(active),
      Control::Game(count) => self.counter(count),
      Control::Drag => self.move_view([GREEN, MUTED], "Drag from the left edge to the right"),
      Control::Holding => self.move_view([MUTED, GREEN], "Release at the right edge to move"),
    }
  }

  fn keys(&mut self, keys: &[[&str; 8]; 4]) -> Result<(), Never> {
    let Ok(()) = self.fill(
      Point { x: 0, y: 672 },
      Size {
        width: 1280,
        height: 80,
      },
      INK,
    );

    for (row, y) in keys.iter().zip([16_u64, 216, 416, 616]) {
      for (key, x) in row.iter().zip([16_u64, 176, 336, 496, 656, 816, 976, 1136]) {
        let Ok(()) = self.fill(
          Point { x, y },
          Size {
            width: 128,
            height: 132,
          },
          PANEL,
        );
        let ink = match *key {
          "Done" => GREEN,
          "Erase" => PINK,
          _ => PAPER,
        };
        let offset = key
          .bytes()
          .fold(64_u64, |left, _| left.within_limits_subtract(8));
        let Ok(()) = self.label(
          Point {
            x: x.within_limits_add(offset),
            y: y.within_limits_add(58),
          },
          2,
          ink,
          key,
        );
      }
    }

    Ok(())
  }

  fn info(
    &mut self,
    Information {
      title,
      name,
      actions,
      hint,
    }: Information<'_>,
  ) -> Result<(), Never> {
    let Ok(()) = self.label(Point { x: 80, y: 146 }, 5, PAPER, title);
    let Ok(()) = self.fill(
      Point { x: 80, y: 254 },
      Size {
        width: 1120,
        height: 162,
      },
      PANEL,
    );
    let Ok(()) = self.fill(
      Point { x: 80, y: 254 },
      Size {
        width: 6,
        height: 162,
      },
      BLUE,
    );
    let Ok(()) = self.label(Point { x: 112, y: 290 }, 3, BLUE, name);
    let Ok(()) = self.label(Point { x: 112, y: 354 }, 2, PAPER, actions);
    self.label(Point { x: 80, y: 482 }, 2, MUTED, hint)
  }

  fn chooser(&mut self, active: Choice) -> Result<(), Never> {
    let Ok(()) = self.label(Point { x: 80, y: 146 }, 5, PAPER, "Controls");

    for choice in [
      Choice::Editor,
      Choice::Keyboard,
      Choice::Move,
      Choice::Game,
      Choice::Reader,
    ] {
      let Ok(()) = self.tile(choice, Selection::from(choice == active));
    }

    self.label(
      Point { x: 80, y: 482 },
      2,
      MUTED,
      "Arrows   Select       Enter   Open       Esc   Return",
    )
  }

  pub(super) fn highlight(&mut self, [previous, active]: [Choice; 2]) -> Result<(), Never> {
    let Ok(()) = self.tile(previous, Selection::Idle);
    self.tile(active, Selection::Active)
  }

  fn tile(&mut self, choice: Choice, selection: Selection) -> Result<(), Never> {
    let Ok((x, name)) = choice.tile();
    let (background, text) = match selection {
      Selection::Active => (GREEN, INK),
      Selection::Idle => (PANEL, PAPER),
    };
    let Ok(()) = self.fill(
      Point { x, y: 288 },
      Size {
        width: 216,
        height: 112,
      },
      background,
    );
    let Ok(()) = self.label(
      Point {
        x: x.within_limits_add(24),
        y: 336,
      },
      2,
      text,
      name,
    );

    Ok(())
  }

  fn counter(&mut self, count: u32) -> Result<(), Never> {
    let Ok(()) = self.label(Point { x: 80, y: 146 }, 5, PAPER, "Game Mode");
    let Ok(()) = self.fill(
      Point { x: 80, y: 254 },
      Size {
        width: 1120,
        height: 162,
      },
      PANEL,
    );
    let Ok(()) = self.label(Point { x: 112, y: 290 }, 2, GOLD, "INPUT COUNT");
    let mut counter = Label {
      canvas: self,
      x: 112,
      y: 334,
      left: 112,
      right: 1184,
      scale: 5,
      colour: PAPER,
    };
    let _written = write!(counter, "{count}");
    self.label(
      Point { x: 80, y: 482 },
      2,
      MUTED,
      "Arrows or Enter   Count input       Esc   Return",
    )
  }

  fn move_view(&mut self, [left, right]: [u32; 2], hint: &str) -> Result<(), Never> {
    let Ok(()) = self.fill(
      Point { x: 0, y: 0 },
      Size {
        width: 320,
        height: 672,
      },
      PANEL,
    );
    let Ok(()) = self.fill(
      Point { x: 960, y: 0 },
      Size {
        width: 320,
        height: 672,
      },
      PANEL,
    );
    let Ok(()) = self.label(Point { x: 80, y: 328 }, 3, left, "Start");
    let Ok(()) = self.label(Point { x: 1040, y: 328 }, 3, right, "Finish");
    let Ok(()) = self.label(Point { x: 352, y: 240 }, 4, PAPER, "Move workspace");
    let Ok(()) = self.label(Point { x: 352, y: 336 }, 2, BLUE, hint);
    self.label(Point { x: 352, y: 416 }, 2, MUTED, "Esc   Return")
  }

  fn status(&mut self, active: Panel) -> Result<(), Never> {
    let (colour, action) = match active {
      Panel::Network => (GREEN, "Wi-Fi unavailable     Test Ethernet"),
      Panel::Sound => (BLUE, "Play or mute test tone"),
      Panel::Power => (GOLD, "Battery unavailable     Sample timer wakeups"),
      Panel::Clock => (PINK, "Show calendar"),
    };

    let Ok(()) = self.tabs(Some((active, colour)));
    let Ok(()) = self.fill(CONTROL.origin, CONTROL.size, PANEL);
    let y = CONTROL.origin.y.within_limits_add(12);
    let Ok(()) = self.label(Point { x: 48, y }, 2, PAPER, action);
    let Ok(()) = self.label(Point { x: 1088, y }, 2, colour, "Tap to run");
    self.label(
      Point { x: 48, y: 604 },
      2,
      MUTED,
      "Tap below the control or press Esc to return",
    )
  }

  pub(super) fn tabs(&mut self, selected: Option<(Panel, u32)>) -> Result<(), Never> {
    for (tab, title, area) in TABS {
      let ink = match selected {
        Some((active, colour)) if active == tab => {
          let Ok(()) = self.fill(area.origin, area.size, colour);
          INK
        }
        Some(_) | None => MUTED,
      };
      // Align every title at the start of the same seven-character column.
      let offset = area.size.width.div_euclid(2).within_limits_subtract(56);
      let Ok(()) = self.label(
        Point {
          x: area.origin.x.within_limits_add(offset),
          y: area.origin.y.within_limits_add(12),
        },
        2,
        ink,
        title,
      );
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::super::{Paint, Presentation, render};
  use super::*;

  struct Probe {
    size: Size<u64>,
    reservation: Presentation,
    messages: Option<Point<u64>>,
    bounds: Option<core::ops::Range<u64>>,
    fills: u32,
    active: Option<Point<u64>>,
  }

  impl Probe {
    fn new(reservation: Presentation) -> Result<Self, Never> {
      Ok(Self {
        size: Size {
          width: 1280,
          height: 800,
        },
        reservation,
        messages: None,
        bounds: None,
        fills: 0,
        active: None,
      })
    }
  }

  impl DrawingSurface for Probe {
    fn picture_size(&self) -> Result<Size<u64>, Never> {
      Ok(self.size)
    }

    fn magnification(&self) -> Result<u64, Never> {
      Ok(1)
    }

    fn graphics(&self) -> Result<Presentation, Never> {
      Ok(Presentation::Discarded)
    }

    fn messages_below(
      &mut self,
      origin: Point<u64>,
      background: u32,
    ) -> Result<Presentation, Never> {
      assert_eq!(background, INK);
      self.messages = Some(origin);
      Ok(self.reservation)
    }

    fn rectangle(
      &mut self,
      origin: Point<u64>,
      size: Size<u64>,
      colour: u32,
    ) -> Result<(), Never> {
      self.fills = self.fills.within_limits_add(1);
      let bottom = origin.y.within_limits_add(size.height);
      self.bounds = Some(match self.bounds.take() {
        None => origin.y..bottom,
        Some(rows) => rows.start.min(origin.y)..rows.end.max(bottom),
      });

      match colour {
        GREEN => self.active = Some(origin),
        _ => {}
      }

      Ok(())
    }

    fn letter(&mut self, origin: Point<u64>, _: char, scale: u64, _: u32) -> Result<(), Never> {
      assert!(origin.x < self.size.width);
      assert!(origin.y < self.size.height);
      assert!(scale > 0);
      Ok(())
    }
  }

  #[test]
  fn moving_the_highlight_only_repaints_the_two_affected_tiles() {
    let Ok(mut surface) = Probe::new(Presentation::Presented);
    let initial = Paint::Modal(Modal::Controls(Control::Choose(Choice::Editor)));
    assert_eq!(render(&mut surface, initial), Ok(Presentation::Presented));
    assert_eq!(surface.messages, Some(Point { x: 48, y: 672 }));
    assert_eq!(surface.active, Some(Point { x: 80, y: 288 }));

    surface.messages = None;
    surface.fills = 0;
    surface.bounds = None;
    let change = Paint::Highlight {
      previous: Choice::Editor,
      active: Choice::Keyboard,
    };
    assert_eq!(render(&mut surface, change), Ok(Presentation::Presented));
    assert_eq!(surface.messages, None);
    assert_eq!(surface.fills, 2);
    assert_eq!(surface.bounds, Some(288..400));
    assert_eq!(surface.active, Some(Point { x: 306, y: 288 }));
  }

  #[test]
  fn fallback_leaves_the_text_surface_intact() {
    let Ok(mut surface) = Probe::new(Presentation::Discarded);
    assert_eq!(
      render(&mut surface, Paint::Modal(Modal::Audio)),
      Ok(Presentation::Discarded)
    );
    assert_eq!(surface.fills, 0);
    surface.messages = None;
    surface.size.width = 639;
    surface.reservation = Presentation::Presented;
    assert_eq!(
      render(&mut surface, Paint::Modal(Modal::Status(Panel::Clock))),
      Ok(Presentation::Discarded)
    );
    assert_eq!(surface.messages, None);
    assert_eq!(surface.fills, 0);
  }
}
