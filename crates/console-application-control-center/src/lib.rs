//! Swipe down from the top edge to open Control Center.
//!
//! It is here because a screenshot had no answer for a hand holding nothing.
//! The paddle with L2 and Super+S are the pad's and the keyboard's, and the
//! obvious third -- a row in a panel -- takes a picture of that panel standing
//! in front of whatever was meant to be in it. A panel coming up is also a
//! panel taking the keyboard, and the one that was up before it goes. So what
//! is pulled down is not a panel: it is on the overlay layer, over a game put
//! full screen and over every panel of ours, and it declines the keyboard, so
//! nothing that was open closes because it came.
//!
//! The edge has to be somebody's before a finger can pull it, and Hyprland
//! reads the touchscreen as a pointer on whatever is under it. A swipe that
//! starts over someone else's window would want a plugin -- hyprgrass -- or
//! the digitizer read beside the compositor, and both answer a question the
//! layer shell already answers: a strip `EDGE` deep along the top, on the
//! overlay layer, is where every pull starts, and a touch that starts on a
//! surface keeps reporting to it wherever the finger goes after. Keep this
//! strip within the bar's outer margin. A tap inside the strip cannot reach
//! the button underneath it, even when the gesture ends without a swipe.
//!
//! The sheet goes the way it came: a swipe up puts it away, and so does a tap
//! outside its buttons, because a finger that has left the button has
//! said it did not mean it.
//!
//! Close is beside it because a finger has no paddle. A program that draws no
//! close button of its own, or one too small to hit, could otherwise only be
//! left by picking up the controller. It runs what the paddle runs, so it puts
//! away what the paddle would, and it too waits for the sheet to go: the sheet
//! declines the keyboard, so what was in front before it came is still what
//! is in front after.
//!
//! The picture is taken after the sheet has gone. It goes back to the strip,
//! which is drawn in nothing, and a strip drawn in nothing is not in anybody's
//! screenshot.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
pub mod selection;

use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32};
use console_panel_user_interface::ui::shapes::{Covers, Edge, Panel, Round, Shape, Text, Weight};

pub const EDGE: u32 = console_device_visibility::CONTROL_CENTER_EDGE;

const MARGIN: u32 = 16;

const PADDING: u32 = 16;

const WIDEST: u32 = 460;

const BUTTON_TALL: u32 = 56;

const CARD_ROUND: u32 = 16;

const BUTTON_ROUND: u32 = 12;

const CARD_EDGE: u32 = 2;

pub const SCREENSHOT: &str = "Full Screenshot";

pub const SCREENSHOT_AREA: &str = "Screenshot Area";

pub const CAPTURE_TEXT: &str = "Capture Text";

pub const CLOSE: &str = "Close";

pub const TASK_MANAGER: &str = "Task Manager";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tapped {
  Screenshot,
  ScreenshotArea,
  CaptureText,
  Close,
  TaskManager,
  Outside,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
  pub card: Panel,
  pub screenshot: Panel,
  pub screenshot_area: Panel,
  pub capture_text: Panel,
  pub close: Panel,
  pub task_manager: Panel,
}

impl Sheet {
  pub fn button_mut(&mut self, target: Tapped) -> Result<Option<&mut Panel>, Never> {
    let buttons = [
      (Tapped::Screenshot, &mut self.screenshot),
      (Tapped::ScreenshotArea, &mut self.screenshot_area),
      (Tapped::CaptureText, &mut self.capture_text),
      (Tapped::Close, &mut self.close),
      (Tapped::TaskManager, &mut self.task_manager),
    ];
    Ok(
      buttons
        .into_iter()
        .find(|(action, _)| *action == target)
        .map(|(_, button)| button),
    )
  }
}

pub fn sheet(room: Size<u32>, wearing: &Wearing) -> Result<Sheet, Never> {
  let wide = room
    .width
    .within_limits_subtract(MARGIN.within_limits_multiply(2))
    .min(WIDEST);
  let Ok(room_wide) = fitted::<u32, i32>(room.width);
  let Ok(card_wide) = fitted::<u32, i32>(wide);
  let Ok(margin) = fitted::<u32, i32>(MARGIN);
  let Ok(padding) = fitted::<u32, i32>(PADDING);
  let left = room_wide
    .within_limits_subtract(card_wide)
    .within_limits_divide(2);

  let card = Panel {
    at: Point { x: left, y: margin },
    size: Size {
      width: wide,
      height: BUTTON_TALL
        .within_limits_multiply(3)
        .within_limits_add(PADDING.within_limits_multiply(4)),
    },
    round: Round(CARD_ROUND),
    fill: wearing.panel,
    edge: Edge::Of {
      wide: CARD_EDGE,
      color: wearing.edge,
    },
  };

  let button_wide = wide
    .within_limits_subtract(PADDING.within_limits_multiply(3))
    .within_limits_divide(2);
  let Ok(step) = fitted::<u32, i32>(button_wide.within_limits_add(PADDING));
  let first = left.within_limits_add(padding);
  let down = margin.within_limits_add(padding);

  let Ok(row_step) = fitted::<u32, i32>(BUTTON_TALL.within_limits_add(PADDING));
  let button = |across: i32, top: i32| Panel {
    at: Point { x: across, y: top },
    size: Size {
      width: button_wide,
      height: BUTTON_TALL,
    },
    round: Round(BUTTON_ROUND),
    fill: wearing.ground,
    edge: Edge::None,
  };

  Ok(Sheet {
    card,
    screenshot: button(first, down),
    screenshot_area: button(first.within_limits_add(step), down),
    capture_text: button(first, down.within_limits_add(row_step)),
    close: button(
      first.within_limits_add(step),
      down.within_limits_add(row_step),
    ),
    task_manager: Panel {
      size: Size {
        width: wide.within_limits_subtract(PADDING.within_limits_multiply(2)),
        height: BUTTON_TALL,
      },
      ..button(
        first,
        down.within_limits_add(row_step.within_limits_multiply(2)),
      )
    },
  })
}

pub fn hit_test(sheet: &Sheet, at: (f64, f64)) -> Result<Tapped, Never> {
  let Ok(across) = toward_zero_i32(at.0.floor());
  let Ok(down) = toward_zero_i32(at.1.floor());
  let point = Point { x: across, y: down };

  for (panel, target) in [
    (sheet.screenshot, Tapped::Screenshot),
    (sheet.screenshot_area, Tapped::ScreenshotArea),
    (sheet.capture_text, Tapped::CaptureText),
    (sheet.close, Tapped::Close),
    (sheet.task_manager, Tapped::TaskManager),
  ] {
    let Ok(covers) = panel.covers(point);

    match covers {
      Covers::Yes => return Ok(target),
      Covers::No => {}
    }
  }

  Ok(Tapped::Outside)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Labels {
  pub screenshot: Size<u32>,
  pub screenshot_area: Size<u32>,
  pub capture_text: Size<u32>,
  pub close: Size<u32>,
  pub task_manager: Size<u32>,
}

pub fn render(sheet: &Sheet, labels: Labels, wearing: &Wearing) -> Result<Vec<Shape>, Never> {
  let Ok(screenshot) = label(sheet.screenshot, labels.screenshot, SCREENSHOT, wearing);
  let Ok(screenshot_area) = label(
    sheet.screenshot_area,
    labels.screenshot_area,
    SCREENSHOT_AREA,
    wearing,
  );
  let Ok(capture_text) = label(
    sheet.capture_text,
    labels.capture_text,
    CAPTURE_TEXT,
    wearing,
  );
  let Ok(close) = label(sheet.close, labels.close, CLOSE, wearing);
  let Ok(task_manager) = label(
    sheet.task_manager,
    labels.task_manager,
    TASK_MANAGER,
    wearing,
  );

  Ok(vec![
    Shape::Panel(sheet.card),
    Shape::Panel(sheet.screenshot),
    screenshot,
    Shape::Panel(sheet.screenshot_area),
    screenshot_area,
    Shape::Panel(sheet.capture_text),
    capture_text,
    Shape::Panel(sheet.close),
    close,
    Shape::Panel(sheet.task_manager),
    task_manager,
  ])
}

fn label(button: Panel, label: Size<u32>, said: &str, wearing: &Wearing) -> Result<Shape, Never> {
  let Ok(font) = TextStyle::Headline.font();
  let Ok(button_wide) = fitted::<u32, i32>(button.size.width);
  let Ok(button_tall) = fitted::<u32, i32>(button.size.height);
  let Ok(label_wide) = fitted::<u32, i32>(label.width);
  let Ok(label_tall) = fitted::<u32, i32>(label.height);
  let across = button.at.x.within_limits_add(
    button_wide
      .within_limits_subtract(label_wide)
      .within_limits_divide(2),
  );
  let down = button.at.y.within_limits_add(
    button_tall
      .within_limits_subtract(label_tall)
      .within_limits_divide(2),
  );

  Ok(Shape::Text(Text {
    at: Point { x: across, y: down },
    width: label.width,
    said: said.to_string(),
    weight: Weight::Bold,
    font,
    ink: wearing.text,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::Oklch;

  const ONE: Oklch = Oklch {
    lightness: 0.5,
    ..Oklch::BLACK
  };

  const WEARING: Wearing = Wearing {
    panel: ONE,
    text: ONE,
    edge: ONE,
    soft: ONE,
    coral: ONE,
    ground: ONE,
    fill: ONE,
    night: ONE,
    pink: ONE,
  };

  #[test]
  fn the_sheet_offers_screenshots_text_capture_close_and_task_manager() {
    let Ok(sheet) = sheet(
      Size {
        width: 1280,
        height: 800,
      },
      &WEARING,
    );
    let down = 60.0;

    assert_eq!(hit_test(&sheet, (500.0, down)), Ok(Tapped::Screenshot));
    assert_eq!(hit_test(&sheet, (780.0, down)), Ok(Tapped::ScreenshotArea));
    assert_eq!(hit_test(&sheet, (500.0, 130.0)), Ok(Tapped::CaptureText));
    assert_eq!(hit_test(&sheet, (780.0, 130.0)), Ok(Tapped::Close));
    assert_eq!(hit_test(&sheet, (640.0, 200.0)), Ok(Tapped::TaskManager));
    assert_eq!(hit_test(&sheet, (640.0, down)), Ok(Tapped::Outside));
    assert_eq!(hit_test(&sheet, (640.0, 600.0)), Ok(Tapped::Outside));
    assert_eq!(hit_test(&sheet, (20.0, down)), Ok(Tapped::Outside));
  }

  #[test]
  fn the_sheet_is_centred_and_no_wider_than_it_needs_on_a_wide_screen() {
    let Ok(sheet) = sheet(
      Size {
        width: 1280,
        height: 800,
      },
      &WEARING,
    );

    assert_eq!(sheet.card.size.width, WIDEST);
    assert_eq!(sheet.card.at.x, 410);
  }
}
