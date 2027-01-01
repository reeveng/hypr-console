//! Route input against the visible layout for this turn. The driver applies
//! commands in order after the last event, so every redraw sees the final pose.

use super::{Command, Next, Showing, Touch};
use console_core_geometry::Point;
use console_core_pointer::{EdgeAction, EdgeSwipe, Swipe};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, batch::Batch,
};
use console_panel_user_interface::ui::surface::{Activation, KeyPressKind, Keyboard, PhysicalKeyPress, PointerEvent};
use console_input_configuration::{
  bindings::{Chord, Focus},
  panel,
};
use console_application_overview::{
  Chose, Dragged, Hit, Key, Overview, Stroke, Wandered, activate, carried, chose, dropped, hit,
  resized,
};

impl EffectDependencies for Next {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Redraw | Self::PutAway => &[Service::Display],
      Self::Open(_) => &[
        Service::Display,
        Service::Console,
        Service::Compositor,
        Service::Events,
        Service::Clock,
        Service::WorkQueue,
      ],
      Self::Ask(_) => &[
        Service::Display,
        Service::Console,
        Service::Compositor,
        Service::WorkQueue,
      ],
      Self::AskAndPutAway(_) => &[Service::Display, Service::Console, Service::Compositor],
    })
  }
}

pub(super) enum Input {
  Command(Command),
  Pointer(PointerEvent),
  Key(Key),
}

pub(super) fn key(keys: &panel::Keys, press: PhysicalKeyPress) -> Result<Option<Key>, Never> {
  let chord = Chord {
    code: press.code,
    depressed: press.depressed_modifiers,
  };
  let Ok(command) = keys.command(chord, press.translated.key, Focus::Navigation);

  use panel::Command::*;

  match command {
    Left => Ok(Some(Key::Left)),
    Right => Ok(Some(Key::Right)),
    Up => Ok(Some(Key::Up)),
    Down => Ok(Some(Key::Down)),
    Activate | More | Cancel | Back | PageUp | PageDown | PreviousTab | NextTab | Prefix
    | Forward | Backward | Shift | Count(_) | Other => selection(command, press.translated.kind),
  }
}

fn selection(command: panel::Command, kind: KeyPressKind) -> Result<Option<Key>, Never> {
  use panel::Command::*;

  Ok(match (command, kind) {
    (Activate, KeyPressKind::Initial) => Some(Key::Choose),
    (More, KeyPressKind::Initial) => Some(Key::More),
    (Cancel | Back, KeyPressKind::Initial) => Some(Key::Back),
    (Activate | More | Cancel | Back, KeyPressKind::Repeated)
    | (
      Left | Right | Up | Down | PageUp | PageDown | PreviousTab | NextTab | Prefix | Forward
      | Backward | Shift | Count(_) | Other,
      _,
    ) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::ui::surface::{KeyPress, Keysym};
  use console_input_configuration::{application::Registry, bindings::Tasks};
  use console_input_event_devices::KeyCode;
  use console_operating_system::Effect;

  fn press(code: KeyCode, key: Keysym) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::unmodified(key);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: 0,
      translated,
    })
  }

  #[test]
  fn overview_honors_disabled_actions_and_physical_remaps()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.console-overview.panel-more" = "keyboard: x"
      "app.console-overview.panel-activate" = ""
      "app.console-overview.panel-cancel" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new(console_device_visibility::OVERVIEW, tasks);
    let Ok(keys) = panel::configured().run(&mut registry);
    let Ok(remapped) = press(KeyCode::KEY_X, Keysym::q);
    let Ok(old) = press(KeyCode::KEY_F18, Keysym::F18);
    let Ok(enter) = press(KeyCode::KEY_ENTER, Keysym::Return);
    let Ok(cancel) = press(KeyCode::KEY_ESC, Keysym::Escape);

    assert_eq!(key(&keys, remapped), Ok(Some(Key::More)));
    assert_eq!(key(&keys, old), Ok(None));
    assert_eq!(key(&keys, enter), Ok(None));
    assert_eq!(key(&keys, cancel), Ok(None));
    Ok(())
  }

  #[test]
  fn directions_repeat_but_choosing_and_dropping_do_not() {
    let Ok(mut right) = press(KeyCode::KEY_RIGHT, Keysym::Right);
    let Ok(mut enter) = press(KeyCode::KEY_ENTER, Keysym::Return);
    let Ok(mut more) = press(KeyCode::KEY_F18, Keysym::F18);
    assert_eq!(key(&panel::DEFAULTS, enter), Ok(Some(Key::Choose)));
    assert_eq!(key(&panel::DEFAULTS, more), Ok(Some(Key::More)));
    enter.translated.kind = KeyPressKind::Repeated;
    more.translated.kind = KeyPressKind::Repeated;
    right.translated.kind = KeyPressKind::Repeated;
    assert_eq!(key(&panel::DEFAULTS, right), Ok(Some(Key::Right)));
    assert_eq!(key(&panel::DEFAULTS, enter), Ok(None));
    assert_eq!(key(&panel::DEFAULTS, more), Ok(None));
  }
}

pub(super) fn stepped(
  showing: &mut Showing,
  asked: Command,
  pointer: Vec<PointerEvent>,
  pressed: impl Iterator<Item = Key>,
) -> Result<Vec<Next>, Never> {
  let inputs = std::iter::once(Input::Command(asked))
    .chain(pointer.into_iter().map(Input::Pointer))
    .chain(pressed.map(Input::Key));
  let mut commands = Vec::new();
  let mut repaint = Batch::Empty;

  for request in inputs {
    let Ok(next) = Showing::apply_to(showing, request);
    let Ok(()) = queue(next, &mut commands, &mut repaint);
  }

  match commands.as_slice() {
    [] => {
      let Ok(pending) = repaint.flush();
      commands.extend(pending.map(|()| Next::Redraw));
    }
    [_, ..] => {}
  }

  Ok(commands)
}

#[doc = "An explicit show wins over a simultaneous swipe. Every command repaints."]
fn queue(
  next: Option<Next>,
  commands: &mut Vec<Next>,
  repaint: &mut Batch<()>,
) -> Result<(), Never> {
  match (next, commands.as_slice()) {
    (None, _) | (Some(Next::Open(_)), [_, ..]) => {}
    (Some(Next::Redraw), _) => return repaint.accumulate(()),
    (Some(command), _) => commands.push(command),
  }

  Ok(())
}

impl Default for Showing {
  fn default() -> Self {
    Self::Edge {
      swipe: EdgeSwipe::default(),
    }
  }
}

#[doc = "Owner = the overview owns focus and gesture state"]
#[doc = "Lifetime = 1 turn per input event"]
#[doc = "Cost = 1 command per input"]
#[doc = "Failure = ignore unsupported commands"]
#[doc = "Recovery = open again from the edge"]
#[doc = "Late events = route input only through the current view"]
#[doc = "Authorize Initialize by overview driver -> none"]
#[doc = "Authorize Command by control socket -> Open"]
#[doc = "Authorize Key by keyboard -> Ask, AskAndPutAway, PutAway, Redraw"]
#[doc = "Authorize Pointer by pointer driver -> Open, Ask, AskAndPutAway, PutAway, Redraw"]
impl SingleEffectMachine for Showing {
  type Input = ();
  type State = Self;
  type Request = Input;
  type Effect = Next;

  fn initialize((): &(), previous: Option<Self>) -> Result<SingleTransition<Self, Next>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(saved) => saved,
        None => Self::default(),
      },
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Input) -> Result<SingleTransition<Self, Next>, Never> {
    let Ok(effect) = match (&mut state, request) {
      (Self::Edge { .. }, Input::Command(Command::Show)) => Ok(Some(Next::Open(Keyboard::Takes))),
      (Self::Edge { swipe }, Input::Pointer(event)) => from_edge(swipe, event),
      (Self::Open { laid, touch, .. }, Input::Pointer(event)) => {
        Gesture::apply_to(touch, (laid, event))
      }
      (Self::Open { laid, choosing, .. }, Input::Key(key)) => {
        let Ok((after, did)) = chose(laid, choosing, key);
        **choosing = after;
        chosen(did, Some(Next::Redraw))
      }
      (_, Input::Command(_)) | (Self::Edge { .. }, Input::Key(_)) => Ok(None),
    };

    Ok(SingleTransition { state, effect })
  }
}

fn chosen(did: Chose, stay: Option<Next>) -> Result<Option<Next>, Never> {
  Ok(match did {
    Chose::Stay => stay,
    Chose::Ask(script) => Some(Next::Ask(script)),
    Chose::AskAndPutAway(script) => Some(Next::AskAndPutAway(script)),
    Chose::PutAway => Some(Next::PutAway),
  })
}

#[doc = "Open on demand so the eventual drop can focus another tile."]
fn from_edge(swipe: &mut EdgeSwipe, event: PointerEvent) -> Result<Option<Next>, Never> {
  let Ok(action) = swipe.observe((Swipe::Up, event));
  Ok(match action {
    Some(EdgeAction::Swiped) => Some(Next::Open(Keyboard::OnDemand)),
    Some(EdgeAction::Released { .. }) | None => None,
  })
}

pub(super) struct Gesture<'a>(std::marker::PhantomData<&'a Overview>);

type GestureTurn = SingleTransition<Touch, Next>;

#[doc = "Owner = the open overview owns its active touch"]
#[doc = "Lifetime = 1 turn per pointer event"]
#[doc = "Cost = 1 action per gesture step"]
#[doc = "Failure = discard a gesture with no target"]
#[doc = "Recovery = start again on the next press"]
#[doc = "Late events = apply a release only to the current gesture"]
#[doc = "Authorize Initialize by overview driver -> none"]
#[doc = "Authorize Request by pointer driver -> Ask, AskAndPutAway, PutAway, Redraw"]
#[doc = "Forbid Open"]
impl<'a> SingleEffectMachine for Gesture<'a> {
  type Input = ();
  type State = Touch;
  type Request = (&'a Overview, PointerEvent);
  type Effect = Next;

  fn initialize((): &(), _: Option<Touch>) -> Result<GestureTurn, Never> {
    Ok(GestureTurn {
      state: Touch::Lifted,
      effect: None,
    })
  }

  fn handle(state: Touch, (laid, event): Self::Request) -> Result<GestureTurn, Never> {
    match (state, event) {
      (Touch::Lifted, PointerEvent::Down { at }) => {
        let point = Point { x: at.0, y: at.1 };
        let Ok(on) = hit(laid, point);
        let stroke = Stroke {
          from: point,
          at: point,
        };
        Ok(GestureTurn {
          state: Touch::Pressed { stroke, on },
          effect: None,
        })
      }
      (touch, PointerEvent::Moved { at }) => moved(touch, Point { x: at.0, y: at.1 }),
      (touch, PointerEvent::Up) | (touch @ Touch::Dragging(_), PointerEvent::Left) => {
        released(laid, touch)
      }
      (touch, PointerEvent::Left | PointerEvent::Cancelled) => cancelled(touch),
      (
        touch,
        PointerEvent::Down { .. } | PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. },
      ) => Ok(GestureTurn {
        state: touch,
        effect: None,
      }),
    }
  }
}

fn moved(touch: Touch, at: Point<f64>) -> Result<GestureTurn, Never> {
  let state = match touch {
    Touch::Lifted => {
      return Ok(GestureTurn {
        state: Touch::Lifted,
        effect: None,
      });
    }
    Touch::Pressed { stroke, on } => return pressed_moved(Stroke { at, ..stroke }, on),
    Touch::Dragging(mut held) => {
      held.stroke.at = at;
      Touch::Dragging(held)
    }
    Touch::Resizing { divider, stroke } => Touch::Resizing {
      divider,
      stroke: Stroke { at, ..stroke },
    },
  };

  Ok(GestureTurn {
    state,
    effect: Some(Next::Redraw),
  })
}

fn pressed_moved(stroke: Stroke, on: Hit) -> Result<GestureTurn, Never> {
  let Ok(wandered) = stroke.wandered();

  let state = match (wandered, on) {
    (Wandered::No, target) => {
      return Ok(GestureTurn {
        state: Touch::Pressed { stroke, on: target },
        effect: None,
      });
    }
    (Wandered::Yes, Hit::Tile { address, frame, .. }) => Touch::Dragging(Dragged {
      address,
      frame,
      stroke,
    }),
    (Wandered::Yes, Hit::Divider(divider)) => Touch::Resizing { divider, stroke },
    (Wandered::Yes, Hit::Card(_) | Hit::Close | Hit::None) => return swiped(stroke),
  };

  Ok(GestureTurn {
    state,
    effect: Some(Next::Redraw),
  })
}

fn swiped(stroke: Stroke) -> Result<GestureTurn, Never> {
  let Ok(direction) = stroke.swipe();
  let effect = match direction {
    Some(Swipe::Down) => Some(Next::PutAway),
    Some(Swipe::Up | Swipe::Left | Swipe::Right) | None => None,
  };

  Ok(GestureTurn {
    state: Touch::Lifted,
    effect,
  })
}

fn released(laid: &Overview, touch: Touch) -> Result<GestureTurn, Never> {
  let effect = match touch {
    Touch::Lifted => None,
    Touch::Pressed { on, .. } => {
      let Ok(did) = activate(Activation::At(&on), None);
      let Ok(next) = chosen(did, None);
      next
    }
    Touch::Dragging(held) => {
      let Ok(landed) = dropped(laid, &held.address, held.stroke.at);
      let Ok(asked) = carried(&held.address, landed);
      Some(asked.map_or(Next::Redraw, Next::Ask))
    }
    Touch::Resizing { divider, stroke } => {
      let Ok(script) = resized(laid, &divider, stroke);
      Some(Next::Ask(script))
    }
  };

  Ok(GestureTurn {
    state: Touch::Lifted,
    effect,
  })
}

fn cancelled(touch: Touch) -> Result<GestureTurn, Never> {
  let effect = match touch {
    Touch::Dragging(_) | Touch::Resizing { .. } => Some(Next::Redraw),
    Touch::Lifted | Touch::Pressed { .. } => None,
  };

  Ok(GestureTurn {
    state: Touch::Lifted,
    effect,
  })
}
