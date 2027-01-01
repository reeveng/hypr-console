//! Each event belongs to the currently visible surface. Opening the sheet
//! consumes the edge press. Selection then owns either a drag or two corners.

use super::{After, Next, Selection, SelectionStart, Showing};
use console_application_control_center::selection::{Corners, Drag, Prompt, Purpose};
use console_application_control_center::{Sheet, Tapped, hit_test};
use console_core_geometry::{Point, Size};
use console_device_internal_programs::InternalProgram;
use console_core_pointer::{EdgeAction, EdgeSwipe, PointerEvent, Swipe};
use console_panel_user_interface::ui::shapes::Covers;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_panel_user_interface::ui::surface::Activation;
use console_panel_user_interface::layer_input::{Action, Direction};

impl EffectDependencies for Next {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Repaint | Self::Dismiss(After::Nothing) => &[Service::Display],
      Self::Open | Self::Select(..) => &[Service::Configuration, Service::Display],
      Self::Dismiss(After::TakeScreenshot) => {
        &[Service::Display, Service::Channels, Service::Notifications]
      }
      Self::Capture(..) => &[
        Service::Compositor,
        Service::Display,
        Service::Channels,
        Service::Notifications,
      ],
      Self::Dismiss(After::Launch(_)) => &[Service::Display, Service::Process, Service::Console],
    })
  }
}

pub(super) enum Input {
  Shortcut,
  Pointer(PointerEvent),
  Key(Action),
}

impl Default for Showing {
  fn default() -> Self {
    Self::Edge {
      swipe: EdgeSwipe::default(),
    }
  }
}

#[doc = "Owner = control center gesture handler"]
#[doc = "Lifetime = 1 input event"]
#[doc = "Cost = 1 panel action per input"]
#[doc = "Failure = Ignore unrecognized gestures"]
#[doc = "Recovery = Repaint or dismiss the panel"]
#[doc = "Late events = Dispatch only against the current panel state"]
#[doc = "Authorize Initialize by panel host -> none"]
#[doc = "Authorize Request by panel input -> Select, Open, Dismiss, Repaint, Capture"]
impl SingleEffectMachine for Showing {
  type Input = ();
  type State = Self;
  type Request = (Input, Option<Size<u32>>);
  type Effect = Next;

  fn initialize((): &(), _: Option<Self>) -> Result<SingleTransition<Self, Next>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    (input, room): Self::Request,
  ) -> Result<SingleTransition<Self, Next>, Never> {
    let Ok(effect) = match input {
      Input::Shortcut => shortcut(&state),
      Input::Pointer(event) => pointer(&mut state, event, room),
      Input::Key(key) => keyed(&mut state, key, room),
    };

    Ok(SingleTransition { state, effect })
  }
}

fn shortcut(showing: &Showing) -> Result<Option<Next>, Never> {
  Ok(match showing {
    Showing::Selecting {
      purpose: Purpose::Screenshot,
      ..
    } => None,
    Showing::Sheet { .. }
    | Showing::Edge { .. }
    | Showing::Selecting {
      purpose: Purpose::Text,
      ..
    } => Some(Next::Select(
      Purpose::Screenshot,
      SelectionStart::PickCorners,
    )),
  })
}

fn pointer(
  showing: &mut Showing,
  event: PointerEvent,
  room: Option<Size<u32>>,
) -> Result<Option<Next>, Never> {
  match showing {
    Showing::Edge { swipe } => {
      let Ok(action) = swipe.observe((Swipe::Down, event));
      Ok(match action {
        Some(EdgeAction::Swiped) => Some(Next::Open),
        Some(EdgeAction::Released { .. }) | None => None,
      })
    }
    Showing::Sheet {
      sheet,
      swipe,
      focused,
      ..
    } => sheet_pointer(sheet, swipe, *focused, event),
    Showing::Selecting {
      selection,
      purpose,
      prompt,
      ..
    } => selection.observe((*purpose, Pick::Pointer(**prompt, event), room)),
  }
}

fn sheet_pointer(
  sheet: &Sheet,
  swipe: &mut EdgeSwipe,
  focused: Tapped,
  event: PointerEvent,
) -> Result<Option<Next>, Never> {
  let Ok(action) = swipe.observe((Swipe::Up, event));

  match action {
    Some(EdgeAction::Swiped) => Ok(Some(Next::Dismiss(After::Nothing))),
    Some(EdgeAction::Released { from }) => activated(sheet, Activation::At(from), focused),
    None => Ok(None),
  }
}

fn keyed(
  showing: &mut Showing,
  key: Action,
  room: Option<Size<u32>>,
) -> Result<Option<Next>, Never> {
  match showing {
    Showing::Edge { .. } => Ok(None),
    Showing::Selecting {
      selection, purpose, ..
    } => selection.observe((*purpose, Pick::Key(key), room)),
    Showing::Sheet { sheet, focused, .. } => sheet_key(sheet, focused, key),
  }
}

fn sheet_key(sheet: &Sheet, focused: &mut Tapped, key: Action) -> Result<Option<Next>, Never> {
  let Ok(target) = match key {
    Action::Activate => return activated(sheet, Activation::Focused, *focused),
    Action::Cancel => return Ok(Some(Next::Dismiss(After::Nothing))),
    Action::Move(Direction::Left) | Action::Previous => left(*focused),
    Action::Move(Direction::Right) | Action::Next => right(*focused),
    Action::Move(Direction::Up) => up(*focused),
    Action::Move(Direction::Down) => down(*focused),
    Action::More => return Ok(None),
  };
  *focused = target;
  Ok(Some(Next::Repaint))
}

fn left(focused: Tapped) -> Result<Tapped, Never> {
  Ok(match focused {
    Tapped::Screenshot | Tapped::Outside => Tapped::TaskManager,
    Tapped::ScreenshotArea => Tapped::Screenshot,
    Tapped::CaptureText => Tapped::ScreenshotArea,
    Tapped::Close => Tapped::CaptureText,
    Tapped::TaskManager => Tapped::Close,
  })
}

fn right(focused: Tapped) -> Result<Tapped, Never> {
  Ok(match focused {
    Tapped::Screenshot => Tapped::ScreenshotArea,
    Tapped::ScreenshotArea => Tapped::CaptureText,
    Tapped::CaptureText => Tapped::Close,
    Tapped::Close => Tapped::TaskManager,
    Tapped::Outside | Tapped::TaskManager => Tapped::Screenshot,
  })
}

fn up(focused: Tapped) -> Result<Tapped, Never> {
  Ok(match focused {
    Tapped::Screenshot | Tapped::ScreenshotArea | Tapped::Outside => Tapped::TaskManager,
    Tapped::CaptureText => Tapped::Screenshot,
    Tapped::Close => Tapped::ScreenshotArea,
    Tapped::TaskManager => Tapped::CaptureText,
  })
}

fn down(focused: Tapped) -> Result<Tapped, Never> {
  Ok(match focused {
    Tapped::Screenshot | Tapped::Outside => Tapped::CaptureText,
    Tapped::ScreenshotArea => Tapped::Close,
    Tapped::CaptureText | Tapped::Close => Tapped::TaskManager,
    Tapped::TaskManager => Tapped::Screenshot,
  })
}

fn activated(
  sheet: &Sheet,
  activation: Activation<(f64, f64)>,
  focused: Tapped,
) -> Result<Option<Next>, Never> {
  let Ok(target) = activation.resolve(
    || Some(focused),
    |point| {
      let Ok(tapped) = hit_test(sheet, point);
      Some(tapped)
    },
  );

  match target {
    Some(Tapped::Screenshot) => Ok(Some(Next::Dismiss(After::TakeScreenshot))),
    Some(Tapped::ScreenshotArea) => Ok(Some(Next::Select(
      Purpose::Screenshot,
      SelectionStart::AwaitDrag,
    ))),
    Some(Tapped::CaptureText) => Ok(Some(Next::Select(Purpose::Text, SelectionStart::AwaitDrag))),
    Some(other) => launch(other),
    None => Ok(None),
  }
}

fn launch(target: Tapped) -> Result<Option<Next>, Never> {
  Ok(match target {
    Tapped::Close => Some(Next::Dismiss(After::Launch(InternalProgram::PutAway))),
    Tapped::TaskManager => Some(Next::Dismiss(After::Launch(InternalProgram::TaskManager))),
    Tapped::Outside => Some(Next::Dismiss(After::Nothing)),
    Tapped::Screenshot | Tapped::ScreenshotArea | Tapped::CaptureText => None,
  })
}

pub(super) enum Pick {
  Key(Action),
  Pointer(Prompt, PointerEvent),
}

type Turn = SingleTransition<Selection, Next>;

#[doc = "Owner = area selection overlay"]
#[doc = "Lifetime = 1 selection gesture"]
#[doc = "Cost = 1 capture or panel change per input"]
#[doc = "Failure = Dismiss an empty selection"]
#[doc = "Recovery = Start a new selection on the next request"]
#[doc = "Late events = Use only the active selection rectangle"]
#[doc = "Authorize Initialize by control center -> none"]
#[doc = "Authorize Request by selection input -> Capture, Dismiss, Repaint"]
#[doc = "Forbid Open, Select"]
impl SingleEffectMachine for Selection {
  type Input = (SelectionStart, Size<u32>);
  type State = Self;
  type Request = (Purpose, Pick, Option<Size<u32>>);
  type Effect = Next;

  fn initialize((start, room): &Self::Input, _: Option<Self>) -> Result<Turn, Never> {
    let state = match start {
      SelectionStart::AwaitDrag => Self::Ready,
      SelectionStart::PickCorners => {
        let Ok(corners) = Corners::centered(*room);
        Self::Corners(corners)
      }
    };
    Ok(Turn {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, (purpose, input, room): Self::Request) -> Result<Turn, Never> {
    match input {
      Pick::Key(Action::Cancel) => Ok(Turn {
        state: Self::Ready,
        effect: Some(Next::Dismiss(After::Nothing)),
      }),
      Pick::Key(key) => state.keyboard(purpose, key, room),
      Pick::Pointer(prompt, event) => state.pointer(purpose, prompt, event, room),
    }
  }
}

impl Selection {
  fn keyboard(
    self,
    purpose: Purpose,
    key: Action,
    room: Option<Size<u32>>,
  ) -> Result<Turn, Never> {
    match (self, purpose, room) {
      (Self::Ready, Purpose::Screenshot, Some(size)) => {
        let Ok(center) = Corners::centered(size);
        self.adjust(center, key, size)
      }
      (Self::Corners(corners), Purpose::Screenshot, Some(size)) => {
        self.adjust(corners, key, size)
      }
      (Self::Dragging(_), _, _) | (_, Purpose::Text, _) | (_, _, None) => self.unchanged(),
    }
  }

  fn adjust(self, mut corners: Corners, key: Action, size: Size<u32>) -> Result<Turn, Never> {
    let Ok(()) = match key {
      Action::Next | Action::Previous | Action::More => corners.toggle_fine(),
      Action::Activate => {
        let Ok(region) = corners.pick(size);
        return picked(corners, region);
      }
      Action::Move(by) => {
        let Ok(delta) = direction(by);
        corners.move_by(delta, size)
      }
      Action::Cancel => return self.unchanged(),
    };
    Self::Corners(corners).repaint()
  }

  fn pointer(
    self,
    purpose: Purpose,
    prompt: Prompt,
    event: PointerEvent,
    room: Option<Size<u32>>,
  ) -> Result<Turn, Never> {
    match (self, event) {
      (_, PointerEvent::Down { at: (x, y) }) => {
        let point = Point { x, y };
        Self::Dragging(Drag {
          from: point,
          at: point,
        })
        .unchanged()
      }
      (Self::Dragging(drag), PointerEvent::Moved { at: (x, y) }) => Self::Dragging(Drag {
        at: Point { x, y },
        ..drag
      })
      .repaint(),
      (Self::Dragging(drag), PointerEvent::Up) => released(drag, purpose, prompt, room),
      (
        Self::Dragging(_),
        PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. },
      ) => Self::Ready.repaint(),
      (Self::Ready | Self::Corners(_), _) | (_, PointerEvent::Scrolled { .. }) => {
        self.unchanged()
      }
    }
  }

  fn unchanged(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn repaint(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: Some(Next::Repaint),
    })
  }
}

fn direction(by: Direction) -> Result<Point<i32>, Never> {
  Ok(match by {
    Direction::Left => Point { x: -1, y: 0 },
    Direction::Right => Point { x: 1, y: 0 },
    Direction::Up => Point { x: 0, y: -1 },
    Direction::Down => Point { x: 0, y: 1 },
  })
}

fn picked(
  corners: Corners,
  region: Option<console_core_geometry::Rectangle<i32>>,
) -> Result<Turn, Never> {
  match region {
    Some(area) => Ok(Turn {
      state: Selection::Ready,
      effect: Some(Next::Capture(Purpose::Screenshot, area)),
    }),
    None => Selection::Corners(corners).repaint(),
  }
}

fn released(
  drag: Drag,
  purpose: Purpose,
  prompt: Prompt,
  room: Option<Size<u32>>,
) -> Result<Turn, Never> {
  let region = room.and_then(|size| {
    let Ok(found) = drag.region(size);
    found
  });
  let Ok(start) = prompt.cancels(drag.from);
  let Ok(end) = prompt.cancels(drag.at);
  let next = match (region, start, end) {
    (Some(area), _, _) => Next::Capture(purpose, area),
    (None, Covers::Yes, Covers::Yes) => Next::Dismiss(After::Nothing),
    (None, _, _) => Next::Repaint,
  };

  Ok(Turn {
    state: Selection::Ready,
    effect: Some(next),
  })
}
