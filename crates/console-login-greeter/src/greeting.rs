//! What the greeter decides: a press moves the cursor or draws the pattern, a
//! finger draws it across the dots, Login or a lifted finger hands the letters
//! to the login window, and what the window answers is what the screen says
//! next.
//!
//! While a pattern is being checked a press or a touch does nothing, so a
//! second Login cannot race the first. A refusal clears the pattern and keeps the cursor
//! where it was, because the hand that drew it is about to draw it again.
//!
//! The bar over the ring is a machine of its own, `console_status_bar::lock_screen`,
//! held beside the greeting and handed what is its: what the machine read, a tap
//! that landed on it, and the pad while the pad is on it. Up from a dot with
//! nothing above it is the pad going onto the bar, and a finger put down on the
//! ring takes away a row the bar had down.

use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service, Transition};
use console_input_event_devices::presses::ButtonPress;
use console_login_pattern::{Clicked, Direction, LOGIN_SIZE, Pattern, Target, Touch};
use console_login_window::protocol::{FromGreeter, ToGreeter};
use console_program_contract::{Effect, Event, Exit};
use console_status_bar::lock_screen::{LockScreenBar, LockScreenBarEffect, LockScreenBarEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
  Waiting,
  Fell,
  Checking,
  Failed(String),
  Message(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
  pub pattern: Pattern,
  pub status: Status,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreeterState {
  pub greeting: Greeting,
  pub bar: LockScreenBar,
  pub fingerprint: Fingerprint,
  pub fingerprint_focus: FingerprintFocus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintFocus {
  Initial,
  Elsewhere,
  Focused,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fingerprint {
  #[default]
  Hidden,
  Available,
  Scanning,
  Retry,
}

pub const FINGERPRINT_BUTTON: Point<i32> = Point { x: 220, y: 451 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternFocus {
  Dot,
  Submit,
}

impl GreeterState {
  #[must_use]
  pub fn pattern_focus(&self) -> Result<PatternFocus, Never> {
    Ok(match self.greeting.pattern.at {
      Target::Dot(_) => PatternFocus::Dot,
      Target::Login => PatternFocus::Submit,
    })
  }
}

pub const FINGERPRINT_SIZE: Size<u32> = Size {
  width: LOGIN_SIZE.width,
  height: 54,
};

#[derive(PartialEq, Eq)]
enum FingerprintHit {
  Inside,
  Outside,
}

impl From<bool> for FingerprintHit {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

fn fingerprint_hit(at: Point<i32>) -> Result<FingerprintHit, Never> {
  let inside = at.x.abs_diff(FINGERPRINT_BUTTON.x)
    <= ::core::primitive::u32::wrapping_div(FINGERPRINT_SIZE.width, 2)
    && at.y.abs_diff(FINGERPRINT_BUTTON.y)
      <= ::core::primitive::u32::wrapping_div(FINGERPRINT_SIZE.height, 2);

  Ok(FingerprintHit::from(inside))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreeterEvent {
  Pressed(ButtonPress),
  Touched(Touch),
  Received(ToGreeter),
  Bar(LockScreenBarEvent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreeterEffect {
  Send(FromGreeter),
  Bar(LockScreenBarEffect),
}

impl EffectDependencies for GreeterEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Send(_) => &[Service::Session],
      Self::Bar(effect) => return effect.services(),
    })
  }
}

pub struct Greeter;

impl Machine for Greeter {
  type Input = Status;
  type State = GreeterState;
  type Request = Event<GreeterEvent>;
  type Effect = Effect<GreeterEffect>;

  fn initialize(
    status: &Status,
    _previous: Option<GreeterState>,
    _effects: &mut Effects,
  ) -> Result<GreeterState, Never> {
    let Ok(pattern) = Pattern::new();

    Ok(GreeterState {
      greeting: Greeting {
        pattern,
        status: status.clone(),
      },
      bar: LockScreenBar::default(),
      fingerprint: Fingerprint::Hidden,
      fingerprint_focus: FingerprintFocus::Initial,
    })
  }

  fn handle(
    state: GreeterState,
    event: Event<GreeterEvent>,
    effects: &mut Effects,
  ) -> Result<GreeterState, Never> {
    match (&state.greeting.status, event) {
      (_, Event::Custom(GreeterEvent::Received(received))) => on_reply(state, received, effects),
      (_, Event::Custom(GreeterEvent::Bar(asked))) => barred(state, asked, effects),
      (Status::Checking, Event::Custom(GreeterEvent::Pressed(_) | GreeterEvent::Touched(_))) => {
        Ok(state)
      }
      (
        Status::Waiting | Status::Fell | Status::Failed(_) | Status::Message(_),
        Event::Custom(GreeterEvent::Pressed(press)),
      ) => on_pad(state, press, effects),
      (
        Status::Waiting | Status::Fell | Status::Failed(_) | Status::Message(_),
        Event::Custom(GreeterEvent::Touched(touch)),
      ) => on_touch(state, touch, effects),
      (
        _,
        Event::Opened
        | Event::Modified(_)
        | Event::Tick(..)
        | Event::Replied(_)
        | Event::Written(_)
        | Event::Chosen(_)
        | Event::Stopping,
      ) => Ok(state),
    }
  }
}

type Effects = Queue<Effect<GreeterEffect>>;

fn on_touch(
  state: GreeterState,
  touch: Touch,
  effects: &mut Effects,
) -> Result<GreeterState, Never> {
  let mut touching = match touch {
    Touch::Down(at) => {
      let Ok(mut dismissed) = barred(state, LockScreenBarEvent::Dismissed, effects);
      dismissed.fingerprint_focus = FingerprintFocus::Elsewhere;
      let Ok(hit) = fingerprint_hit(at);

      match (dismissed.fingerprint, hit) {
        (
          Fingerprint::Available | Fingerprint::Scanning | Fingerprint::Retry,
          FingerprintHit::Inside,
        ) => {
          dismissed.fingerprint_focus = FingerprintFocus::Focused;
          return scan(dismissed, effects);
        }
        (Fingerprint::Hidden, _) | (_, FingerprintHit::Outside) => dismissed,
      }
    }
    Touch::Moved(_) | Touch::Up | Touch::Cancelled => state,
  };
  let Ok(clicked) = touching.greeting.pattern.touch(touch);
  let Ok(greeting) = on_click(touching.greeting, clicked, effects);
  touching.greeting = greeting;

  Ok(touching)
}

fn barred(
  mut state: GreeterState,
  asked: LockScreenBarEvent,
  effects: &mut Effects,
) -> Result<GreeterState, Never> {
  match (&asked, state.fingerprint_focus) {
    (LockScreenBarEvent::Tapped(_), FingerprintFocus::Initial) => {
      state.fingerprint_focus = FingerprintFocus::Elsewhere;
    }
    _ => {}
  }

  let Ok(Transition {
    state: bar,
    effects: wanted,
  }) = LockScreenBar::transition(state.bar, asked);

  for effect in wanted {
    let Ok(()) = effects.offer(Effect::Custom(GreeterEffect::Bar(effect)));
  }

  Ok(GreeterState { bar, ..state })
}

fn on_pad(
  mut state: GreeterState,
  press: ButtonPress,
  effects: &mut Effects,
) -> Result<GreeterState, Never> {
  let Ok(pattern_focus) = on_pad_pattern_focus(&mut state);

  match (
    state.bar.focus,
    state.fingerprint_focus,
    press,
    pattern_focus,
    state.fingerprint,
  ) {
    (Some(_), _, _, _, _) => barred(state, LockScreenBarEvent::Pressed(press), effects),
    (None, FingerprintFocus::Focused, ButtonPress::Choose, _, _) => scan(state, effects),
    (None, FingerprintFocus::Focused, ButtonPress::Up | ButtonPress::Back, _, _) => {
      Ok(GreeterState {
        fingerprint_focus: FingerprintFocus::Elsewhere,
        ..state
      })
    }
    (
      None,
      FingerprintFocus::Focused,
      ButtonPress::Left | ButtonPress::Right | ButtonPress::Down,
      _,
      _,
    ) => Ok(state),
    (
      None,
      FingerprintFocus::Initial | FingerprintFocus::Elsewhere,
      ButtonPress::Down,
      PatternFocus::Submit,
      Fingerprint::Available | Fingerprint::Scanning | Fingerprint::Retry,
    ) => Ok(GreeterState {
      fingerprint_focus: FingerprintFocus::Focused,
      ..state
    }),
    (None, FingerprintFocus::Initial | FingerprintFocus::Elsewhere, ButtonPress::Up, _, _) => {
      let Ok(pattern) = state.greeting.pattern.moved(Direction::Up);

      match Equality::from(pattern.at == state.greeting.pattern.at) {
        Equality::Equal => barred(state, LockScreenBarEvent::Entered, effects),
        Equality::Unequal => Ok(GreeterState {
          greeting: Greeting {
            pattern,
            ..state.greeting
          },
          ..state
        }),
      }
    }
    (
      None,
      FingerprintFocus::Initial | FingerprintFocus::Elsewhere,
      ButtonPress::Down
      | ButtonPress::Left
      | ButtonPress::Right
      | ButtonPress::Back
      | ButtonPress::Choose,
      _,
      _,
    ) => {
      let Ok(greeting) = on_press(state.greeting, press, effects);

      Ok(GreeterState { greeting, ..state })
    }
  }
}

fn on_pad_pattern_focus(state: &mut GreeterState) -> Result<PatternFocus, Never> {
  state.fingerprint_focus = match state.fingerprint_focus {
    FingerprintFocus::Initial | FingerprintFocus::Elsewhere => FingerprintFocus::Elsewhere,
    FingerprintFocus::Focused => FingerprintFocus::Focused,
  };
  state.pattern_focus()
}

fn scan(mut state: GreeterState, effects: &mut Effects) -> Result<GreeterState, Never> {
  match state.fingerprint {
    Fingerprint::Available | Fingerprint::Retry => {
      let Ok(pattern) = state.greeting.pattern.lifted();
      let Ok(()) = effects.offer(Effect::Custom(GreeterEffect::Send(
        FromGreeter::Fingerprint,
      )));

      state.greeting.pattern = pattern;
      state.fingerprint = Fingerprint::Scanning;
    }
    Fingerprint::Hidden | Fingerprint::Scanning => {}
  }

  Ok(state)
}

fn moved(greeting: Greeting, direction: Direction) -> Result<Greeting, Never> {
  let Ok(pattern) = greeting.pattern.moved(direction);

  Ok(Greeting {
    pattern,
    ..greeting
  })
}

fn on_press(
  greeting: Greeting,
  press: ButtonPress,
  effects: &mut Effects,
) -> Result<Greeting, Never> {
  match press {
    ButtonPress::Up => moved(greeting, Direction::Up),
    ButtonPress::Down => moved(greeting, Direction::Down),
    ButtonPress::Left => moved(greeting, Direction::Left),
    ButtonPress::Right => moved(greeting, Direction::Right),
    ButtonPress::Back => {
      let Ok(pattern) = greeting.pattern.undone();

      Ok(Greeting {
        pattern,
        ..greeting
      })
    }
    ButtonPress::Choose => {
      let Ok(clicked) = greeting.pattern.click();

      on_click(greeting, clicked, effects)
    }
  }
}

fn on_click(
  greeting: Greeting,
  clicked: Clicked,
  effects: &mut Effects,
) -> Result<Greeting, Never> {
  match clicked {
    Clicked::Traced(pattern) => Ok(Greeting {
      pattern,
      ..greeting
    }),
    Clicked::Submitted(secret) => {
      let Ok(spelled) = secret.as_str();
      let login = FromGreeter::Login(spelled.to_string());
      let Ok(pattern) = greeting.pattern.lifted();
      let Ok(()) = effects.offer(Effect::Custom(GreeterEffect::Send(login)));

      Ok(Greeting {
        pattern,
        status: Status::Checking,
      })
    }
  }
}

fn on_reply(
  state: GreeterState,
  received: ToGreeter,
  effects: &mut Effects,
) -> Result<GreeterState, Never> {
  match received {
    ToGreeter::Welcome => {
      let Ok(()) = effects.offer(Effect::Stop(Exit::Success));

      Ok(state)
    }
    ToGreeter::Failed(why) => {
      let Ok(cleared) = state.greeting.pattern.cleared();

      Ok(GreeterState {
        greeting: Greeting {
          pattern: cleared,
          status: Status::Failed(why),
        },
        ..state
      })
    }
    ToGreeter::Message(text) => Ok(GreeterState {
      greeting: Greeting {
        status: Status::Message(text),
        ..state.greeting
      },
      ..state
    }),
    ToGreeter::FingerprintAvailable => match (state.fingerprint, state.fingerprint_focus) {
      (Fingerprint::Hidden, FingerprintFocus::Initial) => scan(
        GreeterState {
          fingerprint: Fingerprint::Available,
          fingerprint_focus: FingerprintFocus::Focused,
          ..state
        },
        effects,
      ),
      (Fingerprint::Hidden, FingerprintFocus::Elsewhere | FingerprintFocus::Focused) => {
        Ok(GreeterState {
          fingerprint: Fingerprint::Available,
          ..state
        })
      }
      (Fingerprint::Available | Fingerprint::Scanning | Fingerprint::Retry, _) => Ok(state),
    },
    ToGreeter::FingerprintFailed => Ok(GreeterState {
      fingerprint: Fingerprint::Retry,
      ..state
    }),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine::{run, run_from};
  use console_login_pattern::{DOTS, Target};
  use console_status_bar::lock_screen::{Menu, Power};
  use console_status_bar::showing::BarAction;

  fn press_events(presses: &[ButtonPress]) -> Result<Vec<Event<GreeterEvent>>, Never> {
    Ok(
      presses
        .iter()
        .map(|press| Event::Custom(GreeterEvent::Pressed(*press)))
        .collect(),
    )
  }

  #[test]
  fn a_pattern_ending_at_login_is_handed_to_the_window_as_its_letters() {
    let Ok(events) = press_events(&[
      ButtonPress::Choose,
      ButtonPress::Right,
      ButtonPress::Choose,
      ButtonPress::Down,
      ButtonPress::Down,
      ButtonPress::Down,
      ButtonPress::Down,
      ButtonPress::Choose,
    ]);
    let Ok(trace) = run::<Greeter>(&Status::Waiting, &events);
    let Ok(effects) = trace.effects();

    assert_eq!(trace.state.greeting.status, Status::Checking);
    assert_eq!(
      effects,
      vec![Effect::Custom(GreeterEffect::Send(FromGreeter::Login(
        String::from("ab")
      )))]
    );
  }

  #[test]
  fn a_finger_drawn_over_the_dots_and_lifted_is_handed_to_the_window() -> Result<(), &'static str>
  {
    let over = |key: char| DOTS.iter().find(|dot| dot.key == key).map(|dot| dot.centre);
    let a = over('a').ok_or("no dot for a")?;
    let e = over('e').ok_or("no dot for e")?;
    let c = over('c').ok_or("no dot for c")?;
    let touches = [Touch::Down(a), Touch::Moved(e), Touch::Moved(c), Touch::Up];
    let events: Vec<Event<GreeterEvent>> = touches
      .iter()
      .map(|touch| Event::Custom(GreeterEvent::Touched(*touch)))
      .collect();
    let Ok(trace) = run::<Greeter>(&Status::Waiting, &events);
    let Ok(effects) = trace.effects();

    assert_eq!(trace.state.greeting.status, Status::Checking);
    assert_eq!(trace.state.greeting.pattern.finger, None);
    assert_eq!(
      effects,
      vec![Effect::Custom(GreeterEffect::Send(FromGreeter::Login(
        String::from("aec")
      )))]
    );

    Ok(())
  }

  #[test]
  fn a_press_while_checking_does_nothing() {
    let Ok(start) = Pattern::new();
    let checking = GreeterState {
      greeting: Greeting {
        pattern: start.clone(),
        status: Status::Checking,
      },
      bar: LockScreenBar::default(),
      fingerprint: Fingerprint::Hidden,
      fingerprint_focus: FingerprintFocus::Elsewhere,
    };
    let Ok(events) = press_events(&[ButtonPress::Up, ButtonPress::Choose]);
    let Ok(trace) = run_from::<Greeter>(checking.clone(), &events);

    assert_eq!(trace.state, checking);
  }

  #[test]
  fn the_fingerprint_button_requires_enrollment_and_leaves_pattern_input_live() {
    let tapped = Event::Custom(GreeterEvent::Touched(Touch::Down(FINGERPRINT_BUTTON)));
    let Ok(hidden) = run::<Greeter>(&Status::Waiting, std::slice::from_ref(&tapped));
    let Ok(effects) = hidden.effects();

    assert!(effects.is_empty());

    let events = [
      Event::Custom(GreeterEvent::Received(ToGreeter::FingerprintAvailable)),
      tapped,
      Event::Custom(GreeterEvent::Touched(Touch::Down(Point { x: 220, y: 18 }))),
      Event::Custom(GreeterEvent::Received(ToGreeter::FingerprintFailed)),
      Event::Custom(GreeterEvent::Touched(Touch::Up)),
    ];
    let Ok(retried) = run::<Greeter>(&Status::Waiting, &events);
    let Ok(effects_2) = retried.effects();

    assert_eq!(retried.state.fingerprint, Fingerprint::Retry);
    assert_eq!(retried.state.fingerprint_focus, FingerprintFocus::Elsewhere);
    assert_eq!(retried.state.greeting.status, Status::Checking);
    assert_eq!(
      effects_2,
      vec![
        Effect::Custom(GreeterEffect::Send(FromGreeter::Fingerprint)),
        Effect::Custom(GreeterEffect::Send(FromGreeter::Login("a".to_owned()))),
      ]
    );
  }

  #[test]
  fn an_idle_greeter_focuses_and_starts_fingerprint_as_soon_as_it_is_available() {
    let available = Event::Custom(GreeterEvent::Received(ToGreeter::FingerprintAvailable));
    let Ok(trace) = run::<Greeter>(&Status::Waiting, &[available.clone(), available]);
    let Ok(effects) = trace.effects();

    assert_eq!(trace.state.fingerprint_focus, FingerprintFocus::Focused);
    assert_eq!(trace.state.fingerprint, Fingerprint::Scanning);
    assert_eq!(
      effects,
      vec![Effect::Custom(GreeterEffect::Send(
        FromGreeter::Fingerprint
      ))]
    );
  }

  #[test]
  fn late_fingerprint_availability_does_not_interrupt_a_pattern_in_progress() {
    let events = [
      Event::Custom(GreeterEvent::Pressed(ButtonPress::Choose)),
      Event::Custom(GreeterEvent::Received(ToGreeter::FingerprintAvailable)),
    ];
    let Ok(trace) = run::<Greeter>(&Status::Waiting, &events);
    let Ok(effects) = trace.effects();

    assert_eq!(trace.state.fingerprint_focus, FingerprintFocus::Elsewhere);
    assert_eq!(trace.state.fingerprint, Fingerprint::Available);
    assert_eq!(trace.state.greeting.pattern.path, vec![0]);
    assert!(effects.is_empty());
  }

  #[test]
  fn a_refusal_clears_the_pattern_and_keeps_the_cursor() {
    let drawn = GreeterState {
      greeting: Greeting {
        pattern: Pattern {
          at: Target::Login,
          path: vec![1, 2],
          finger: None,
        },
        status: Status::Checking,
      },
      bar: LockScreenBar::default(),
      fingerprint: Fingerprint::Hidden,
      fingerprint_focus: FingerprintFocus::Elsewhere,
    };
    let events = [Event::Custom(GreeterEvent::Received(ToGreeter::Failed(
      String::from("no"),
    )))];
    let Ok(trace) = run_from::<Greeter>(drawn, &events);

    assert_eq!(
      trace.state.greeting.pattern,
      Pattern {
        at: Target::Login,
        path: Vec::new(),
        finger: None
      }
    );
    assert_eq!(
      trace.state.greeting.status,
      Status::Failed(String::from("no"))
    );
  }

  #[test]
  fn a_welcome_stops_the_greeter() {
    let Ok(start) = Pattern::new();
    let checking = GreeterState {
      greeting: Greeting {
        pattern: start,
        status: Status::Checking,
      },
      bar: LockScreenBar::default(),
      fingerprint: Fingerprint::Hidden,
      fingerprint_focus: FingerprintFocus::Elsewhere,
    };
    let Ok(trace) = run_from::<Greeter>(
      checking,
      &[Event::Custom(GreeterEvent::Received(ToGreeter::Welcome))],
    );
    let Ok(effects) = trace.effects();

    assert_eq!(effects, vec![Effect::Stop(Exit::Success)]);
  }

  #[test]
  fn a_desktop_that_fell_is_said_on_the_first_screen() {
    let Ok(trace) = run::<Greeter>(&Status::Fell, &[]);

    assert_eq!(trace.state.greeting.status, Status::Fell);
  }

  fn at_the_top() -> Result<GreeterState, Never> {
    let Ok(trace) = run::<Greeter>(&Status::Waiting, &[]);

    Ok(trace.state)
  }

  #[test]
  fn up_from_the_top_of_the_ring_is_the_bar_and_the_ring_keeps_its_place() {
    let Ok(state) = at_the_top();
    let Ok(events) = press_events(&[ButtonPress::Up, ButtonPress::Right]);
    let Ok(trace) = run_from::<Greeter>(state.clone(), &events);

    assert_eq!(trace.state.bar.focus, Some(BarAction::Menu(Menu::Power)));
    assert_eq!(
      trace.state.greeting, state.greeting,
      "a press on the bar moved the ring as well"
    );
  }

  #[test]
  fn up_from_lower_on_the_ring_is_still_the_ring() {
    let Ok(state) = at_the_top();
    let Ok(events) = press_events(&[ButtonPress::Down, ButtonPress::Down, ButtonPress::Up]);
    let Ok(trace) = run_from::<Greeter>(state, &events);

    assert_eq!(trace.state.bar.focus, None);
    assert_ne!(trace.state.greeting.pattern.at, Target::Login);
  }

  #[test]
  fn b_on_the_bar_hands_the_pad_back_to_the_ring_where_it_left_it() {
    let Ok(state) = at_the_top();
    let Ok(events) = press_events(&[ButtonPress::Up, ButtonPress::Back, ButtonPress::Choose]);
    let Ok(trace) = run_from::<Greeter>(state.clone(), &events);

    assert_eq!(trace.state.bar.focus, None);
    assert_eq!(
      trace.state.greeting.pattern.path,
      vec![0],
      "A after B did not join the dot the pad was on"
    );
  }

  #[test]
  fn shut_down_chosen_with_the_pad_is_asked_for_and_nothing_is_sent_to_the_window() {
    let Ok(state) = at_the_top();
    let Ok(events) = press_events(&[
      ButtonPress::Up,
      ButtonPress::Right,
      ButtonPress::Choose,
      ButtonPress::Right,
      ButtonPress::Right,
      ButtonPress::Choose,
    ]);
    let Ok(trace) = run_from::<Greeter>(state, &events);
    let Ok(effects) = trace.effects();

    assert_eq!(
      effects,
      vec![Effect::Custom(GreeterEffect::Bar(
        LockScreenBarEffect::Power(Power::ShutDown)
      ))]
    );
  }

  #[test]
  fn a_finger_put_down_on_the_ring_takes_a_row_away_and_still_draws() -> Result<(), &'static str>
  {
    let Ok(state) = at_the_top();
    let a = DOTS.first().map(|dot| dot.centre).ok_or("no dots")?;
    let events = [
      Event::Custom(GreeterEvent::Bar(LockScreenBarEvent::Tapped(
        BarAction::Menu(Menu::Power),
      ))),
      Event::Custom(GreeterEvent::Touched(Touch::Down(a))),
    ];
    let Ok(trace) = run_from::<Greeter>(state, &events);

    assert_eq!(trace.state.bar.menu, None);
    assert_eq!(trace.state.greeting.pattern.path, vec![0]);

    Ok(())
  }
}
