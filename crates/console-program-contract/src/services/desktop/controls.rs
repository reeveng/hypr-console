//! Upright desktop coordinates shared by the shell and seat.
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_never::Never;

pub const GRID: Size<u64> = Size {
  width: 1280,
  height: 800,
};

pub fn picture(point: Point<u32>) -> Result<Point<u64>, Never> {
  Ok(Point {
    x: u64::from(point.x)
      .within_limits_multiply(GRID.width)
      .div_euclid(32768),
    y: u64::from(point.y)
      .within_limits_multiply(GRID.height)
      .div_euclid(32768),
  })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
  Network,
  Sound,
  Power,
  Clock,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
  Tab(Panel),
  Control,
  Outside,
}

const TAB: Size<u64> = Size {
  width: 320,
  height: 40,
};

pub const TABS: [(Panel, &str, Rectangle<u64>); 4] = [
  (
    Panel::Network,
    "Network",
    Rectangle {
      origin: Point { x: 0, y: 0 },
      size: TAB,
    },
  ),
  (
    Panel::Sound,
    "Sound",
    Rectangle {
      origin: Point { x: 320, y: 0 },
      size: TAB,
    },
  ),
  (
    Panel::Power,
    "Battery",
    Rectangle {
      origin: Point { x: 640, y: 0 },
      size: TAB,
    },
  ),
  (
    Panel::Clock,
    "Clock",
    Rectangle {
      origin: Point { x: 960, y: 0 },
      size: TAB,
    },
  ),
];

pub const CONTROL: Rectangle<u64> = Rectangle {
  origin: Point {
    x: 0,
    y: TAB.height,
  },
  size: Size {
    width: GRID.width,
    height: TAB.height,
  },
};

impl Target {
  pub fn at(position: Point<u32>) -> Result<Self, Never> {
    let Ok(point) = picture(position);

    for (panel, _, area) in TABS {
      match area.contains(point) {
        Ok(Containment::Inside) => return Ok(Self::Tab(panel)),
        Ok(Containment::Outside) => {}
      }
    }

    Ok(match CONTROL.contains(point) {
      Ok(Containment::Inside) => Self::Control,
      Ok(Containment::Outside) => Self::Outside,
    })
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextAction {
  Insert(char),
  Delete,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DocumentAction {
  Editor,
  Reader,
  Back,
  Open,
  Save,
  Previous,
  Next,
  Approve,
  Deny,
  Revoke,
  Deliver,
  Restart,
  Move,
  ChangeDesk,
  Dismiss,
  Copy,
  Paste,
  Capture,
  Preview,
  Text(TextAction),
}
