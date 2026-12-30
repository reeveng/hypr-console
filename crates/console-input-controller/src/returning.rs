//! The way back out of Game Mode, which is the one thing on the front of the
//! machine this desktop keeps while Steam has the screen.
//!
//! Legion left is what leaves for Game Mode, so holding Legion left is what
//! comes back: one button for the door, whichever side of it you are on.
//!
//! A hold, and not the press, because that button is Steam's. Taken outright
//! it would cost Game Mode its own menu, which is where the library, the power
//! and the way out of a game are, and a machine that cannot quit a game is
//! worse off than one that takes a second to leave. So the press arrives at
//! Steam untouched and this is only about what happens if it is kept down.
//!
//! Held alone, because Steam's own shortcuts are that button and another one
//! together: holding Steam and B to make a game quit is someone staying in
//! Game Mode, and it takes longer than this does.
//!
//! Nothing here opens a device. What arrived is handed in and what to do about
//! it is handed back, the same way the rest of this crate is written.
//!
//! A gap longer than [`AWAY`] between two looks is the machine having been
//! asleep, so the hold is thrown away: it is a thumb that was on the button
//! when the lid came down, not a second of someone's intent.
//!
//! Leaving is `Effect::Spawn` and not `Effect::Run`, because a daemon that waited
//! to hear how it went would be holding a session open to watch it end.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;

use console_input_event_devices::{EventType, KeyCode};

use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition, effect_services};
use console_program_contract::{Command, Elapsed, Event, Subscription, Timer};

use crate::clock::Seconds;
use crate::effect::Effect;

pub const BUTTON: KeyCode = KeyCode::BTN_MODE;

pub const HELD_SECONDS: f64 = 1.0;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Returning {
  #[default]
  Loose,
  Pressed(Seconds),
  Shared,
  Left,
}

struct Hold;

enum Gesture {
  Press(Seconds),
  Release,
  Other,
  Tick(Seconds),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Leave;

effect_services! {
  Leave {
    Self => [],
  }
}

#[doc = "Owner = the controller owns the active return gesture"]
#[doc = "Lifetime = 1 turn per gesture event"]
#[doc = "Cost = 1 leave command per hold"]
#[doc = "Failure = cancel when the hold is released"]
#[doc = "Recovery = begin a new hold on press"]
#[doc = "Late events = ignore ticks without a held button"]
#[doc = "Authorize Initialize by controller -> none"]
#[doc = "Authorize Other by controller -> none"]
#[doc = "Authorize Press by controller -> none"]
#[doc = "Authorize Release by controller -> none"]
#[doc = "Authorize Tick by hold timer -> Leave"]
impl SingleEffectMachine for Hold {
  type Input = ();
  type State = Returning;
  type Request = Gesture;
  type Effect = Leave;

  fn initialize(
    _: &(),
    _: Option<Returning>,
  ) -> Result<SingleTransition<Returning, Leave>, Never> {
    Ok(SingleTransition {
      state: Returning::Loose,
      effect: None,
    })
  }

  fn handle(
    state: Returning,
    gesture: Gesture,
  ) -> Result<SingleTransition<Returning, Leave>, Never> {
    let next = match (state, gesture) {
      (_, Gesture::Press(at)) => Returning::Pressed(at),
      (_, Gesture::Release) => Returning::Loose,
      (Returning::Pressed(_), Gesture::Other) => Returning::Shared,
      (Returning::Pressed(since), Gesture::Tick(now)) => return Self::elapsed(since, now),
      (_, Gesture::Other | Gesture::Tick(_)) => state,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

impl Hold {
  fn elapsed(since: Seconds, now: Seconds) -> Result<SingleTransition<Returning, Leave>, Never> {
    Ok(match (now.0 - since.0).partial_cmp(&HELD_SECONDS) {
      Some(core::cmp::Ordering::Less) => SingleTransition {
        state: Returning::Pressed(since),
        effect: None,
      },
      Some(core::cmp::Ordering::Equal | core::cmp::Ordering::Greater) | None => {
        SingleTransition {
          state: Returning::Left,
          effect: Some(Leave),
        }
      }
    })
  }
}

impl Returning {
  pub fn saw(
    &mut self,
    kind: EventType,
    code: u16,
    value: i32,
    now: Seconds,
  ) -> Result<(), Never> {
    let gesture = match (kind == EventType::KEY, code == BUTTON.0, value) {
      (true, true, 1) => Gesture::Press(now),
      (true, true, 0) => Gesture::Release,
      (true, false, 1) => Gesture::Other,
      _ => return Ok(()),
    };
    let Ok(_) = Hold::apply_to(self, gesture);

    Ok(())
  }

  pub fn loosed(&mut self) -> Result<(), Never> {
    let Ok(_) = Hold::apply_to(self, Gesture::Release);

    Ok(())
  }

  pub fn turn(&mut self, now: Seconds) -> Result<Option<Effect>, Never> {
    let Ok(leave) = Hold::apply_to(self, Gesture::Tick(now));

    match leave {
      Some(Leave) => {
        let Ok(desktop) = InternalProgram::SessionDesktop.path();
        let Ok(runs) = Effect::run(&[desktop]);

        Ok(Some(runs))
      }
      None => Ok(None),
    }
  }
}

pub const LOOK: Timer = Timer {
  name: "the pad",
  interval: Duration::from_millis(16),
};

pub const AWAY: Elapsed = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReturningEvent {
  Saw {
    kind: EventType,
    code: u16,
    value: i32,
    at: Elapsed,
  },
  Closed,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coming {
  pub returning: Returning,
  pub woke: Option<Elapsed>,
}

pub struct Return;

#[doc = "Owner = the return watcher owns the hold timer"]
#[doc = "Lifetime = 1 turn per controller event"]
#[doc = "Cost = 1 timer per watcher"]
#[doc = "Failure = release the held state on device loss"]
#[doc = "Recovery = observe a new press after reconnect"]
#[doc = "Late events = ticks act only on a live hold"]
#[doc = "Authorize Initialize by watcher -> Subscribe"]
#[doc = "Authorize Chosen by controller -> none"]
#[doc = "Authorize Custom by controller -> none"]
#[doc = "Authorize Modified by controller -> none"]
#[doc = "Authorize Opened by controller -> none"]
#[doc = "Authorize Replied by controller -> none"]
#[doc = "Authorize Stopping by controller -> none"]
#[doc = "Authorize Tick by hold timer -> Spawn"]
#[doc = "Authorize Written by controller -> none"]
#[doc = "Forbid Custom, Fork, Interrupt, Notify, Print, Prompt, Run, Stop, Stream, Unsubscribe, Write"]
impl SingleEffectMachine for Return {
  type Input = ();
  type State = Coming;
  type Request = Event<ReturningEvent>;
  type Effect = console_program_contract::Effect<Never>;

  fn initialize(
    _: &(),
    _: Option<Coming>,
  ) -> Result<SingleTransition<Coming, Self::Effect>, Never> {
    #[cfg_attr(
      dylint_lib = "explicit043_no_unmatched_listen",
      allow(
        explicit043_no_unmatched_listen,
        reason = "a held button is measured on this clock, and watching for one is the whole of what this program does for as long as it runs"
      )
    )]
    let opening = SingleTransition {
      state: Coming::default(),
      effect: Some(console_program_contract::Effect::Subscribe(
        Subscription::Timer(LOOK),
      )),
    };

    Ok(opening)
  }

  fn handle(
    mut state: Coming,
    event: Event<ReturningEvent>,
  ) -> Result<SingleTransition<Coming, Self::Effect>, Never> {
    let effect = match event {
      Event::Custom(ReturningEvent::Saw {
        kind,
        code,
        value,
        at,
      }) => {
        let Ok(()) = state
          .returning
          .saw(kind, code, value, Seconds(at.as_secs_f64()));

        None
      }
      Event::Custom(ReturningEvent::Closed) => {
        let Ok(()) = state.returning.loosed();

        None
      }
      Event::Tick(_, since) => {
        let Ok(work) = state.ticked(since);

        work
      }
      Event::Opened
      | Event::Modified(_)
      | Event::Replied(_)
      | Event::Written(_)
      | Event::Chosen(_)
      | Event::Stopping => None,
    };

    Ok(SingleTransition { state, effect })
  }
}

impl Coming {
  fn ticked(
    &mut self,
    since: Elapsed,
  ) -> Result<Option<console_program_contract::Effect<Never>>, Never> {
    match self
      .woke
      .map(|was| since.within_limits_subtract(was).cmp(&AWAY))
    {
      Some(core::cmp::Ordering::Greater) => {
        let Ok(()) = self.returning.loosed();
      }
      Some(core::cmp::Ordering::Equal | core::cmp::Ordering::Less) | None => {}
    }

    self.woke = Some(since);

    let Ok(leave) = Hold::apply_to(
      &mut self.returning,
      Gesture::Tick(Seconds(since.as_secs_f64())),
    );

    match leave {
      Some(Leave) => {
        let Ok(desktop) = Command::internal(InternalProgram::SessionDesktop, &[]);

        Ok(Some(console_program_contract::Effect::Spawn(desktop)))
      }
      None => Ok(None),
    }
  }
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::{Queued, run};
  use console_core_time::DurationArithmetic;

  use super::*;

  fn held(seconds: Seconds) -> Result<Option<Effect>, Never> {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));

    returning.turn(Seconds(1000.0 + seconds.0))
  }

  fn way_back() -> Result<Option<Effect>, Never> {
    let Ok(desktop) = InternalProgram::SessionDesktop.path();
    let Ok(run) = Effect::run(&[desktop]);

    Ok(Some(run))
  }

  #[test]
  fn a_press_is_not_a_way_out() {
    assert_eq!(held(Seconds(HELD_SECONDS / 2.0)), Ok(None));
  }

  #[test]
  fn held_on_its_own_it_comes_back_to_the_desktop() {
    assert_eq!(held(Seconds(HELD_SECONDS)), way_back());
  }

  #[test]
  fn held_with_another_button_it_is_steams_chord_and_not_a_way_out() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));
    let Ok(()) = returning.saw(EventType::KEY, KeyCode::BTN_EAST.0, 1, Seconds(1000.1));
    assert_eq!(returning.turn(Seconds(1000.0 + HELD_SECONDS)), Ok(None));
  }

  #[test]
  fn a_stick_pushed_while_it_is_held_is_not_another_button() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));
    let Ok(()) = returning.saw(EventType::ABSOLUTE, 0, 4000, Seconds(1000.1));
    assert_eq!(returning.turn(Seconds(1000.0 + HELD_SECONDS)), way_back());
  }

  #[test]
  fn it_is_said_once_however_long_the_button_is_kept_down() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));
    assert_eq!(returning.turn(Seconds(1001.0)), way_back());
    assert_eq!(returning.turn(Seconds(1002.0)), Ok(None));
    assert_eq!(returning.turn(Seconds(1010.0)), Ok(None));
  }

  #[test]
  fn letting_go_puts_it_back_the_way_it_was() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));
    let Ok(()) = returning.saw(EventType::KEY, KeyCode::BTN_EAST.0, 1, Seconds(1000.1));
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 0, Seconds(1000.2));
    assert_eq!(returning, Returning::default());
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1001.0));
    assert_eq!(returning.turn(Seconds(1002.0)), way_back());
  }

  #[test]
  fn another_button_on_its_own_is_nothing_to_do_with_this() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, KeyCode::BTN_EAST.0, 1, Seconds(1000.0));
    assert_eq!(returning, Returning::default());
  }

  #[test]
  fn a_pad_that_went_away_takes_the_hold_with_it() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(1000.0));
    let Ok(()) = returning.loosed();
    assert_eq!(returning.turn(Seconds(1002.0)), Ok(None));
  }

  #[test]
  fn repeating_a_held_key_does_not_restart_the_clock() {
    let mut returning = Returning::default();
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 1, Seconds(0.0));
    let Ok(()) = returning.saw(EventType::KEY, BUTTON.0, 2, Seconds(0.8));

    assert_eq!(returning.turn(Seconds(HELD_SECONDS)), way_back());
    assert_eq!(returning, Returning::Left);
  }

  const BEGAN: Duration = Duration::from_secs(10);
  const PRESSED: Event<ReturningEvent> = Event::Custom(ReturningEvent::Saw {
    kind: EventType::KEY,
    code: BUTTON.0,
    value: 1,
    at: BEGAN,
  });
  const WOKE_AS_PRESSED: Event<ReturningEvent> = Event::Tick(LOOK, BEGAN);
  const WOKE_TWO_SECONDS_ON: Event<ReturningEvent> = Event::Tick(LOOK, Duration::from_secs(12));
  const WOKE_AN_HOUR_ON: Event<ReturningEvent> = Event::Tick(LOOK, Duration::from_secs(3600));
  const WOKE_A_LOOK_AFTER_THAT: Event<ReturningEvent> =
    Event::Tick(LOOK, Duration::from_millis(3_600_016));

  fn ticks((from, to): (Elapsed, Elapsed)) -> Result<Vec<Event<ReturningEvent>>, Never> {
    let span = match to.checked_sub(from) {
      Some(span) => span,
      None => return Ok(Vec::new()),
    };
    let intervals = match span.as_millis().checked_div(LOOK.interval.as_millis()) {
      Some(intervals) => intervals,
      None => return Ok(Vec::new()),
    };
    let Ok(many) = console_core_number_conversion::fitted::<_, u32>(intervals);

    Ok(
      (0..=many)
        .map(|step| {
          Event::Tick(
            LOOK,
            from.within_limits_add(LOOK.interval.within_limits_multiply(step)),
          )
        })
        .collect(),
    )
  }

  fn started() -> Result<Vec<console_program_contract::Effect<Never>>, Never> {
    let Ok(desktop) = Command::internal(InternalProgram::SessionDesktop, &[]);

    Ok(vec![console_program_contract::Effect::Spawn(desktop)])
  }

  #[test]
  fn half_a_second_of_holding_it_is_not_the_door_and_a_second_is() {
    let mut words = vec![Event::Opened, PRESSED];

    let Ok(first) = ticks((BEGAN, BEGAN.within_limits_add(Duration::from_millis(500))));

    words.extend(first);

    let Ok(half) = run::<Queued<Return>>(&(), &words);
    let Ok(effects) = half.effects();

    assert!(
      effects.is_empty(),
      "half a second of holding it left for the desktop"
    );

    let Ok(rest) = ticks((
      BEGAN.within_limits_add(Duration::from_millis(500)),
      BEGAN.within_limits_add(Duration::from_millis(1_100)),
    ));

    words.extend(rest);

    let Ok(whole) = run::<Queued<Return>>(&(), &words);

    assert_eq!(whole.effects(), started());
  }

  #[test]
  fn the_door_is_opened_once_however_long_it_is_kept_down() {
    let mut words = vec![Event::Opened, PRESSED];

    let Ok(held) = ticks((BEGAN, BEGAN.within_limits_add(Duration::from_secs(10))));

    words.extend(held);

    let Ok(said) = run::<Queued<Return>>(&(), &words);

    assert_eq!(said.effects(), started());
  }

  #[test]
  fn steams_chord_never_reaches_the_door() {
    let Ok(said) = run::<Queued<Return>>(
      &(),
      &[
        PRESSED,
        Event::Custom(ReturningEvent::Saw {
          kind: EventType::KEY,
          code: KeyCode::BTN_EAST.0,
          value: 1,
          at: Duration::from_millis(10_100),
        }),
        WOKE_TWO_SECONDS_ON,
      ],
    );
    let Ok(effects) = said.effects();

    assert!(effects.is_empty());
  }

  #[test]
  fn a_pad_that_went_away_mid_hold_is_a_hold_that_never_happened() {
    let Ok(said) = run::<Queued<Return>>(
      &(),
      &[
        PRESSED,
        Event::Custom(ReturningEvent::Closed),
        WOKE_TWO_SECONDS_ON,
      ],
    );
    let Ok(effects) = said.effects();

    assert!(effects.is_empty());
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit043_no_unmatched_listen",
    allow(
      explicit043_no_unmatched_listen,
      reason = "the subscription is named as what the program is expected to ask for, and nothing is subscribed to here"
    )
  )]
  fn it_asks_to_be_woken_and_wants_nothing_else_said_to_it() {
    let Ok(said) = run::<Queued<Return>>(&(), &[]);

    assert_eq!(
      said.initialized,
      vec![console_program_contract::Effect::Subscribe(
        Subscription::Timer(LOOK)
      )]
    );
  }

  #[test]
  fn a_hold_that_spans_a_sleep_is_a_thumb_and_not_a_press() {
    let Ok(said) = run::<Queued<Return>>(
      &(),
      &[
        WOKE_AS_PRESSED,
        PRESSED,
        WOKE_AN_HOUR_ON,
        WOKE_A_LOOK_AFTER_THAT,
      ],
    );

    let Ok(effects) = said.effects();

    assert!(
      effects.is_empty(),
      "a button held across a sleep left for the desktop on the way back"
    );
  }
}
