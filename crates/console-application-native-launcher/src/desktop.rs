//! Native shell. Button geometry is shared by painting and hit testing.
//! Coordinates use a 1280 by 800 design grid in upright picture space.
//! Approval targets must stay clear of Save and Open to prevent a repeated
//! tap from granting document access. The tablet supplies rotated positions.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_state_machine::{Never, portable::Effect};

use console_program_contract::services::desktop::DrawingSurface;
pub use console_program_contract::services::desktop::Presentation;

use core::fmt::{self, Write};

mod artwork;
mod modal;
use crate::CalculatorAction;
use console_program_contract::services::desktop::controls::{CONTROL, GRID, picture};
pub use console_program_contract::services::desktop::controls::{DocumentAction, Panel};
use core::cmp::Ordering;
pub use modal::{Choice, Control, Modal};

const INK: u32 = 0x101324;
const PANEL: u32 = 0x212640;
const PAPER: u32 = 0xf2f1fc;
const MUTED: u32 = 0xafb6d6;
const GREEN: u32 = 0x83e7c4;
const BLUE: u32 = 0x8bc4f9;
const GOLD: u32 = 0xfad08e;
const PINK: u32 = 0xf4a7c7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
  Home,
  Editor,
  Reader,
  WriteReview,
  ReadReview,
  ReadQueued,
  Calculator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
  Document(DocumentAction),
  Calculator(CalculatorAction),
  Browser,
  Files,
  Calendar,
  TextSize,
  Intensity,
}

#[derive(Clone, Copy)]
struct Button(
  Point<u64>,
  Size<u64>,
  &'static str,
  &'static str,
  Press,
  u32,
);

impl Button {
  fn area(&self) -> Result<Rectangle<u64>, Never> {
    let Self(origin, size, ..) = *self;
    Ok(Rectangle { origin, size })
  }
}

const TILE: Size<u64> = Size {
  width: 284,
  height: 190,
};
const TOOL: Size<u64> = Size {
  width: 284,
  height: 62,
};
const BACK_SIZE: Size<u64> = Size {
  width: 196,
  height: 60,
};
const ACTION: Size<u64> = Size {
  width: 284,
  height: 64,
};
const DECISION: Size<u64> = Size {
  width: 284,
  height: 60,
};
const OPERATION: Size<u64> = Size {
  width: 282,
  height: 64,
};
const PAD: Size<u64> = Size {
  width: 128,
  height: 88,
};

#[rustfmt::skip]
const HOME: [Button; 8] = [
  Button(Point { x: 48, y: 280 }, TILE, "Editor", "F1", Press::Document(DocumentAction::Editor), GREEN),
  Button(Point { x: 348, y: 280 }, TILE, "Reader", "F2", Press::Document(DocumentAction::Reader), GOLD),
  Button(Point { x: 648, y: 280 }, TILE, "Browser", "F5", Press::Browser, BLUE),
  Button(Point { x: 948, y: 280 }, TILE, "Calculator", "C", Press::Calculator(CalculatorAction::Open), PINK),
  Button(Point { x: 48, y: 490 }, TOOL, "Files", "V", Press::Files, MUTED),
  Button(Point { x: 348, y: 490 }, TOOL, "Calendar", "K", Press::Calendar, MUTED),
  Button(Point { x: 648, y: 490 }, TOOL, "Text size", "Z", Press::TextSize, MUTED),
  Button(Point { x: 948, y: 490 }, TOOL, "Intensity", "Y", Press::Intensity, MUTED),
];

#[rustfmt::skip]
const BACK: Button = Button(Point { x: 48, y: 66 }, BACK_SIZE, "< Home", "Esc", Press::Document(DocumentAction::Back), MUTED);

#[rustfmt::skip]
const EDIT: [Button; 4] = [
  Button(Point { x: 48, y: 510 }, ACTION, "Reader", "F2", Press::Document(DocumentAction::Reader), GOLD),
  Button(Point { x: 348, y: 510 }, ACTION, "Open", "F3", Press::Document(DocumentAction::Open), BLUE),
  Button(Point { x: 648, y: 510 }, ACTION, "Save", "F4", Press::Document(DocumentAction::Save), GREEN),
  Button(Point { x: 948, y: 510 }, ACTION, "Copy", "Home", Press::Document(DocumentAction::Copy), PINK),
];

#[rustfmt::skip]
const READ: [Button; 4] = [
  Button(Point { x: 48, y: 510 }, ACTION, "Editor", "F1", Press::Document(DocumentAction::Editor), GREEN),
  Button(Point { x: 348, y: 510 }, ACTION, "Open", "F3", Press::Document(DocumentAction::Open), BLUE),
  Button(Point { x: 648, y: 510 }, ACTION, "Previous", "Up", Press::Document(DocumentAction::Previous), GOLD),
  Button(Point { x: 948, y: 510 }, ACTION, "Next", "Down", Press::Document(DocumentAction::Next), GOLD),
];

#[rustfmt::skip]
const REVIEW: [Button; 2] = [
  Button(Point { x: 648, y: 580 }, DECISION, "Deny", "N", Press::Document(DocumentAction::Deny), PINK),
  Button(Point { x: 948, y: 580 }, DECISION, "Allow once", "Y", Press::Document(DocumentAction::Approve), GREEN),
];
#[rustfmt::skip]
const QUEUED: [Button; 2] = [
  Button(Point { x: 648, y: 510 }, ACTION, "Revoke", "X", Press::Document(DocumentAction::Revoke), PINK),
  Button(Point { x: 948, y: 510 }, ACTION, "Deliver", "Enter", Press::Document(DocumentAction::Deliver), GREEN),
];

#[rustfmt::skip]
const KEYS: [Button; 18] = [
  Button(Point { x: 672, y: 156 }, PAD, "7", "", Press::Calculator(CalculatorAction::Insert('7')), PANEL),
  Button(Point { x: 816, y: 156 }, PAD, "8", "", Press::Calculator(CalculatorAction::Insert('8')), PANEL),
  Button(Point { x: 960, y: 156 }, PAD, "9", "", Press::Calculator(CalculatorAction::Insert('9')), PANEL),
  Button(Point { x: 1104, y: 156 }, PAD, "/", "", Press::Calculator(CalculatorAction::Insert('/')), GOLD),
  Button(Point { x: 672, y: 260 }, PAD, "4", "", Press::Calculator(CalculatorAction::Insert('4')), PANEL),
  Button(Point { x: 816, y: 260 }, PAD, "5", "", Press::Calculator(CalculatorAction::Insert('5')), PANEL),
  Button(Point { x: 960, y: 260 }, PAD, "6", "", Press::Calculator(CalculatorAction::Insert('6')), PANEL),
  Button(Point { x: 1104, y: 260 }, PAD, "*", "", Press::Calculator(CalculatorAction::Insert('*')), GOLD),
  Button(Point { x: 672, y: 364 }, PAD, "1", "", Press::Calculator(CalculatorAction::Insert('1')), PANEL),
  Button(Point { x: 816, y: 364 }, PAD, "2", "", Press::Calculator(CalculatorAction::Insert('2')), PANEL),
  Button(Point { x: 960, y: 364 }, PAD, "3", "", Press::Calculator(CalculatorAction::Insert('3')), PANEL),
  Button(Point { x: 1104, y: 364 }, PAD, "-", "", Press::Calculator(CalculatorAction::Insert('-')), GOLD),
  Button(Point { x: 672, y: 468 }, PAD, "<", "", Press::Calculator(CalculatorAction::Delete), PINK),
  Button(Point { x: 816, y: 468 }, PAD, "0", "", Press::Calculator(CalculatorAction::Insert('0')), PANEL),
  Button(Point { x: 960, y: 468 }, PAD, "=", "", Press::Calculator(CalculatorAction::Evaluate), GREEN),
  Button(Point { x: 1104, y: 468 }, PAD, "+", "", Press::Calculator(CalculatorAction::Insert('+')), GOLD),
  Button(Point { x: 48, y: 492 }, OPERATION, "Format", "F", Press::Calculator(CalculatorAction::Format), BLUE),
  Button(Point { x: 346, y: 492 }, OPERATION, "Evaluate", "Enter", Press::Calculator(CalculatorAction::Evaluate), GREEN),
];

impl Page {
  fn heading(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Page::Home => ("ConsoleOS", "Tap an app or use its shortcut"),
      Page::Editor | Page::WriteReview => ("Editor", ""),
      Page::Reader | Page::ReadReview | Page::ReadQueued => ("Reader", ""),
      Page::Calculator => (
        "Calculator",
        "Two whole numbers up to 65535    Backspace to erase",
      ),
    })
  }

  fn buttons(self) -> Result<&'static [Button], Never> {
    Ok(match self {
      Self::Home => &HOME,
      Self::Calculator => &KEYS,
      Self::Editor | Self::Reader | Self::WriteReview | Self::ReadReview | Self::ReadQueued => {
        return self.document_buttons();
      }
    })
  }

  fn document_buttons(self) -> Result<&'static [Button], Never> {
    Ok(match self {
      Self::Editor => &EDIT,
      Self::Reader => &READ,
      Self::WriteReview | Self::ReadReview => &REVIEW,
      Self::ReadQueued => &QUEUED,
      Self::Home | Self::Calculator => &[],
    })
  }

  pub fn hit(self, point: Point<u32>) -> Result<Option<Press>, Never> {
    let Ok(at) = picture(point);
    let back = (self != Self::Home).then_some(&BACK);
    let Ok(buttons) = self.buttons();

    for button in back.into_iter().chain(buttons) {
      let Ok(area) = button.area();
      let Ok(hit) = area.contains(at);

      match hit {
        Containment::Outside => continue,
        Containment::Inside => {}
      }

      let Button(_, _, _, _, press, _) = *button;
      return Ok(Some(match (self, press) {
        (Self::Calculator, Press::Document(DocumentAction::Back)) => {
          Press::Calculator(CalculatorAction::Back)
        }
        _ => press,
      }));
    }

    Ok(None)
  }
}

pub enum Paint<'a> {
  Open(Page),
  Modal(Modal),
  #[doc = "Change the selection on an already presented Controls panel."]
  Highlight {
    previous: Choice,
    active: Choice,
  },
  Actions(Page),
  Field(&'a str),
  Guide(&'a str),
  Number(fmt::Arguments<'a>),
  Format(&'a str),
}

#[must_use]
pub fn paint<S: DrawingSurface>(command: Paint<'_>) -> impl Effect<Presentation, Never, S> {
  move |screen: &mut S| render(screen, command)
}

fn render(screen: &mut impl DrawingSurface, command: Paint<'_>) -> Result<Presentation, Never> {
  let Ok(size) = screen.picture_size();

  match (size.width, size.height) {
    (640.., 400..) => {}
    _ => return Ok(Presentation::Discarded),
  }

  let Ok(zoom) = screen.magnification();
  let mut canvas = Canvas {
    screen,
    size,
    zoom: zoom.clamp(1, 2),
  };

  let Ok(state) = canvas.reserve(&command);

  match state {
    Presentation::Discarded => return Ok(state),
    Presentation::Presented => {}
  }

  let Ok(()) = draw(canvas, command);
  Ok(state)
}

fn draw(mut canvas: Canvas<'_, impl DrawingSurface>, command: Paint<'_>) -> Result<(), Never> {
  match command {
    Paint::Open(page) => canvas.open(page),
    Paint::Modal(modal) => canvas.modal(modal),
    Paint::Highlight { previous, active } => canvas.highlight([previous, active]),
    Paint::Actions(_)
    | Paint::Field(_)
    | Paint::Guide(_)
    | Paint::Number(_)
    | Paint::Format(_) => detail(canvas, command),
  }
}

fn detail(mut canvas: Canvas<'_, impl DrawingSurface>, command: Paint<'_>) -> Result<(), Never> {
  match command {
    Paint::Open(_) | Paint::Modal(_) | Paint::Highlight { .. } => {}

    Paint::Actions(page) => {
      let Ok(()) = canvas.actions(page);
    }
    Paint::Field(text) => return canvas.field(text),
    Paint::Guide(text) => {
      let Ok(()) = canvas.fill(
        Point { x: 78, y: 186 },
        Size {
          width: 1124,
          height: 42,
        },
        PANEL,
      );
      let Ok(()) = canvas.label(
        Point { x: 80, y: 196 },
        canvas.zoom.within_limits_multiply(2),
        GOLD,
        text,
      );
    }
    Paint::Number(_) | Paint::Format(_) => return calculator(canvas, command),
  }

  Ok(())
}

fn calculator(
  mut canvas: Canvas<'_, impl DrawingSurface>,
  command: Paint<'_>,
) -> Result<(), Never> {
  match command {
    Paint::Open(_)
    | Paint::Modal(_)
    | Paint::Highlight { .. }
    | Paint::Actions(_)
    | Paint::Field(_)
    | Paint::Guide(_) => {}
    Paint::Number(number) => {
      let Ok(()) = canvas.fill(
        Point { x: 72, y: 254 },
        Size {
          width: 536,
          height: 160,
        },
        PANEL,
      );
      let scale = canvas.zoom.within_limits_add(2);
      let mut label = Label {
        canvas: &mut canvas,
        x: 80,
        y: 274,
        left: 80,
        right: 608,
        scale,
        colour: PAPER,
      };
      let _written = label.write_fmt(number);
    }
    Paint::Format(name) => {
      let Ok(()) = canvas.fill(
        Point { x: 80, y: 198 },
        Size {
          width: 480,
          height: 36,
        },
        PANEL,
      );
      let Ok(()) = canvas.label(Point { x: 80, y: 206 }, 2, BLUE, name);
    }
  }

  Ok(())
}

fn project(size: Size<u64>, Point { x, y }: Point<u64>) -> Result<Point<u64>, Never> {
  Ok(Point {
    x: x.within_limits_multiply(size.width).div_euclid(GRID.width),
    y: y
      .within_limits_multiply(size.height)
      .div_euclid(GRID.height),
  })
}

fn project_area(size: Size<u64>, rect: Rectangle<u64>) -> Result<Rectangle<u64>, Never> {
  let Ok(end) = rect.end();
  let Ok(origin) = project(size, rect.origin);
  let Ok(limit) = project(size, end);
  Ok(Rectangle {
    origin,
    size: Size {
      width: limit.x.within_limits_subtract(origin.x),
      height: limit.y.within_limits_subtract(origin.y),
    },
  })
}

#[doc = "Project the same tab boundaries into the fallback display's text grid."]
pub fn text_tabs(size: Size<u64>) -> Result<[(&'static str, Rectangle<u64>); 4], Never> {
  use console_program_contract::services::desktop::controls::TABS;
  Ok(TABS.map(|(_, title, area)| {
    let Ok(cells) = project_area(size, area);
    (title, cells)
  }))
}

struct Canvas<'a, S> {
  screen: &'a mut S,
  size: Size<u64>,
  zoom: u64,
}

impl<S: DrawingSurface> Canvas<'_, S> {
  fn reserve(&mut self, command: &Paint<'_>) -> Result<Presentation, Never> {
    match command {
      Paint::Modal(Modal::Keyboard(_)) => self.messages_below(752),
      Paint::Open(_) | Paint::Modal(_) => self.messages_below(672),
      Paint::Highlight { .. } => Ok(Presentation::Presented),
      Paint::Actions(_)
      | Paint::Field(_)
      | Paint::Guide(_)
      | Paint::Number(_)
      | Paint::Format(_) => self.screen.graphics(),
    }
  }

  fn messages_below(&mut self, y: u64) -> Result<Presentation, Never> {
    let Ok(origin) = self.project(Point { x: 48, y });
    self.screen.messages_below(origin, INK)
  }

  fn project(&self, point: Point<u64>) -> Result<Point<u64>, Never> {
    project(self.size, point)
  }

  fn dot(&self, scale: u64) -> Result<u64, Never> {
    let Ok(dot) = self.project(Point { x: scale, y: scale });
    Ok(dot.x.min(dot.y).max(1))
  }

  fn fill(&mut self, origin: Point<u64>, extent: Size<u64>, colour: u32) -> Result<(), Never> {
    let rect = Rectangle {
      origin,
      size: extent,
    };
    let Ok(area) = project_area(self.size, rect);
    let Ok(()) = self.screen.rectangle(area.origin, area.size, colour);
    Ok(())
  }

  fn label(
    &mut self,
    Point { x, y }: Point<u64>,
    scale: u64,
    colour: u32,
    text: &str,
  ) -> Result<(), Never> {
    let mut label = Label {
      canvas: self,
      x,
      y,
      left: x,
      right: 1280,
      scale,
      colour,
    };
    let _written = label.write_str(text);
    Ok(())
  }

  fn open(&mut self, page: Page) -> Result<(), Never> {
    let Ok(()) = self.fill(
      Point { x: 0, y: 0 },
      Size {
        width: 1280,
        height: 672,
      },
      INK,
    );
    let Ok(()) = self.header(page);
    let Ok(()) = self.body(page);
    let Ok(()) = self.actions(page);
    let Ok(()) = self.fill(
      Point { x: 48, y: 646 },
      Size {
        width: 1184,
        height: 2,
      },
      PANEL,
    );
    Ok(())
  }

  fn draft(&mut self, page: Page) -> Result<(), Never> {
    match page {
      Page::Editor | Page::WriteReview => self.label(Point { x: 80, y: 196 }, 2, GREEN, "DRAFT"),
      Page::Reader | Page::ReadReview | Page::ReadQueued | Page::Home | Page::Calculator => {
        Ok(())
      }
    }
  }

  fn header(&mut self, page: Page) -> Result<(), Never> {
    let Ok((title, hint)) = page.heading();

    match page {
      Page::Calculator => {}
      Page::Home
      | Page::Editor
      | Page::Reader
      | Page::WriteReview
      | Page::ReadReview
      | Page::ReadQueued => {
        let Ok(()) = self.tabs(None);
        let Ok(()) = self.fill(
          Point {
            x: 0,
            y: CONTROL.origin.y.within_limits_subtract(1),
          },
          Size {
            width: 1280,
            height: 1,
          },
          PANEL,
        );
      }
    }

    match page {
      Page::Home => {
        let Ok(()) = self.landscape();
        let Ok(()) = self.label(Point { x: 80, y: 99 }, 5, PAPER, title);
        let Ok(()) = self.label(Point { x: 80, y: 172 }, 2, MUTED, hint);
      }
      Page::Calculator
      | Page::Editor
      | Page::Reader
      | Page::WriteReview
      | Page::ReadReview
      | Page::ReadQueued => {
        let Ok(()) = self.button(&BACK);
        let Ok(()) = self.label(Point { x: 282, y: 81 }, 4, PAPER, title);
        let Ok(()) = self.label(Point { x: 48, y: 602 }, 2, MUTED, hint);
      }
    }

    Ok(())
  }

  fn body(&mut self, page: Page) -> Result<(), Never> {
    match page {
      Page::Home => {
        let Ok(()) = self.label(
          Point { x: 48, y: 600 },
          2,
          MUTED,
          "Backtick  Controls                            Esc  Exit",
        );
      }
      Page::Editor | Page::Reader | Page::WriteReview | Page::ReadReview | Page::ReadQueued => {
        let accent = match page {
          Page::Editor | Page::WriteReview => GREEN,
          Page::Reader | Page::ReadReview | Page::ReadQueued | Page::Home | Page::Calculator => {
            GOLD
          }
        };
        let Ok(()) = self.fill(
          Point { x: 48, y: 156 },
          Size {
            width: 1184,
            height: 332,
          },
          PANEL,
        );
        let Ok(()) = self.fill(
          Point { x: 48, y: 156 },
          Size {
            width: 6,
            height: 332,
          },
          accent,
        );

        let Ok(()) = self.draft(page);
      }
      Page::Calculator => {
        let Ok(()) = self.fill(
          Point { x: 48, y: 156 },
          Size {
            width: 580,
            height: 314,
          },
          PANEL,
        );
        let Ok(()) = self.label(
          Point { x: 80, y: 274 },
          self.zoom.within_limits_add(2),
          PAPER,
          "0",
        );
      }
    }

    Ok(())
  }

  fn actions(&mut self, page: Page) -> Result<(), Never> {
    match page {
      Page::Calculator | Page::Home => {}
      Page::Editor | Page::Reader | Page::ReadReview | Page::ReadQueued | Page::WriteReview => {
        let Ok(()) = self.fill(
          Point { x: 48, y: 505 },
          Size {
            width: 1184,
            height: 140,
          },
          INK,
        );
      }
    }

    let Ok(()) = self.instructions(page);
    let Ok(buttons) = page.buttons();

    for button in buttons {
      let Ok(()) = self.button(button);
    }

    Ok(())
  }

  fn instructions(&mut self, page: Page) -> Result<(), Never> {
    match page {
      Page::Editor => self.label(
        Point { x: 48, y: 602 },
        2,
        MUTED,
        "F4 to review a save    End to paste    Backtick for controls",
      ),
      Page::Reader => self.label(
        Point { x: 48, y: 602 },
        2,
        MUTED,
        "Use the arrow keys to turn pages    F3 to request a draft",
      ),
      Page::WriteReview | Page::ReadReview => self.review(page),
      Page::ReadQueued => self.label(Point { x: 48, y: 534 }, 2, GOLD, "Draft access queued"),
      Page::Calculator | Page::Home => Ok(()),
    }
  }

  fn review(&mut self, page: Page) -> Result<(), Never> {
    match page {
      Page::WriteReview => self.label(
        Point { x: 48, y: 526 },
        3,
        GOLD,
        "Allow Editor to write the draft once?",
      ),
      Page::ReadReview => self.label(
        Point { x: 48, y: 526 },
        3,
        GOLD,
        "Allow Reader to read the draft once?",
      ),
      Page::ReadQueued | Page::Home | Page::Calculator | Page::Editor | Page::Reader => Ok(()),
    }
  }

  fn button_title(
    &mut self,
    rect: Rectangle<u64>,
    press: Press,
    colour: u32,
  ) -> Result<(u64, u64), Never> {
    let Point { x, y } = rect.origin;

    match rect.size.height {
      0..=100 => return Ok((y.within_limits_add(24), 2)),
      _ => {}
    }

    let Ok(()) = self.fill(
      Point { x, y },
      Size {
        width: rect.size.width,
        height: 5,
      },
      colour,
    );
    let Ok(()) = self.icon(
      press,
      Point {
        x: x.within_limits_add(24),
        y: y.within_limits_add(33),
      },
      colour,
    );
    Ok((y.within_limits_add(136), 3))
  }

  fn button(&mut self, button: &Button) -> Result<(), Never> {
    let Button(_, _, label, hint, press, colour) = *button;
    let Ok(rect) = button.area();
    let Point { x, y } = rect.origin;

    match hint {
      "" => {
        let Ok(()) = self.fill(rect.origin, rect.size, colour);
        let Ok(()) = self.label(
          Point {
            x: x.within_limits_add(48),
            y: y.within_limits_add(28),
          },
          4,
          match colour {
            PANEL => PAPER,
            _ => INK,
          },
          label,
        );
        return Ok(());
      }
      _ => {}
    }

    let Ok(()) = self.fill(rect.origin, rect.size, PANEL);
    let Ok(end) = rect.end();
    let Ok((name_y, scale)) = self.button_title(rect, press, colour);

    let Ok(()) = self.label(
      Point {
        x: x.within_limits_add(20),
        y: name_y,
      },
      scale,
      PAPER,
      label,
    );
    let width = hint.bytes().fold(18u64, |w, _| w.within_limits_add(16));
    let Ok(()) = self.label(
      Point {
        x: end.x.within_limits_subtract(width),
        y: y.within_limits_add(24),
      },
      2,
      colour,
      hint,
    );
    Ok(())
  }

  fn field(&mut self, text: &str) -> Result<(), Never> {
    let Ok(()) = self.fill(
      Point { x: 78, y: 242 },
      Size {
        width: 1130,
        height: 232,
      },
      PANEL,
    );
    let scale = self.zoom.within_limits_multiply(2);
    let step = scale.within_limits_multiply(8);
    let columns = 1120u64.div_euclid(step);
    let height = step.within_limits_add(20);
    let rows = 232u64.div_euclid(height);
    let cell = Size {
      width: step,
      height,
    };
    let mut end = Cursor::default();

    for ch in text.chars() {
      let Ok(()) = end.advance(ch, columns);
    }

    let first = end.row.within_limits_add(1).within_limits_subtract(rows);
    let mut cursor = Cursor::default();

    for ch in text.chars() {
      match (cursor.row.cmp(&first), ch) {
        (Ordering::Less, _) | (_, '\n') => {}
        (Ordering::Greater | Ordering::Equal, _) => {
          let Ok(point) = cursor.position(first, cell);
          let Ok(at) = self.project(point);
          let Ok(dot) = self.dot(scale);
          let Ok(()) = self.screen.letter(at, ch, dot, PAPER);
        }
      }

      let Ok(()) = cursor.advance(ch, columns);
    }

    let Ok(Point { x, y }) = end.position(first, cell);
    let Ok(()) = self.fill(
      Point {
        x,
        y: y.within_limits_subtract(3),
      },
      Size {
        width: 3,
        height: step.within_limits_add(6),
      },
      GREEN,
    );
    Ok(())
  }
}

#[derive(Default)]
struct Cursor {
  row: u64,
  column: u64,
}

impl Cursor {
  fn advance(&mut self, ch: char, columns: u64) -> Result<(), Never> {
    self.column = self.column.within_limits_add(1);

    match (ch, self.column.cmp(&columns)) {
      ('\n', _) | (_, Ordering::Equal) => {
        self.row = self.row.within_limits_add(1);
        self.column = 0;
      }
      (_, Ordering::Less | Ordering::Greater) => {}
    }

    Ok(())
  }

  fn position(
    &self,
    first: u64,
    Size {
      width: step,
      height,
    }: Size<u64>,
  ) -> Result<Point<u64>, Never> {
    Ok(Point {
      x: 80u64.within_limits_add(self.column.within_limits_multiply(step)),
      y: 250u64.within_limits_add(
        self
          .row
          .within_limits_subtract(first)
          .within_limits_multiply(height),
      ),
    })
  }
}

struct Label<'a, 'b, S> {
  canvas: &'a mut Canvas<'b, S>,
  x: u64,
  y: u64,
  left: u64,
  right: u64,
  scale: u64,
  colour: u32,
}

impl<S: DrawingSurface> Write for Label<'_, '_, S> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let step = self.scale.within_limits_multiply(8);
    let Ok(scale) = self.canvas.dot(self.scale);

    for ch in text.chars() {
      match self.x.within_limits_add(step).cmp(&self.right) {
        Ordering::Less | Ordering::Equal => {}
        Ordering::Greater => {
          self.x = self.left;
          self.y = self.y.within_limits_add(step).within_limits_add(10);
        }
      }

      let Ok(at) = self.canvas.project(Point {
        x: self.x,
        y: self.y,
      });
      let Ok(()) = self.canvas.screen.letter(at, ch, scale, self.colour);
      self.x = self.x.within_limits_add(step);
    }

    Ok(())
  }
}
