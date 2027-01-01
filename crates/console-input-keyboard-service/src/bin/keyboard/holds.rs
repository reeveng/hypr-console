//! Select one repeat source across the controller and touch screen. KeyRepeat
//! owns cadence and acceleration. The driver performs each activation inline
//! and returns its mode before the next input. Hiding can stop a hold during
//! activation, in which case the returning mode has nothing to update.

use console_operating_system_waiting::clock::Instant;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_input_keyboard_service::gamepad::{Change, Element, KeyboardCommand};
use console_input_keyboard_service::key_repeat::{KeyRepeat, Press, RepeatMode, TYPING};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Source {
  Controller(Element),
  Touch,
}

type Schedule = KeyRepeat<Source, Work>;

#[derive(Debug)]
pub(super) enum Holds {
  Ready(Schedule),
  Activating(Schedule),
}

impl Default for Holds {
  fn default() -> Self {
    Self::Ready(Schedule::default())
  }
}

pub(super) enum Input {
  Controller(Change, Instant),
  Touch { key: u32, now: Instant },
  Lift,
  Tick(Instant),
}

pub(super) enum Request {
  Input(Input),
  Activated(RepeatMode),
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Work {
  Command(KeyboardCommand),
  Key(u32),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Command(_) => &[
        Service::Input,
        Service::Clock,
        Service::Memory,
        Service::Display,
      ],
      Self::Key(_) => &[Service::Input, Service::Clock, Service::Memory],
    })
  }
}

type Turn = SingleTransition<Holds, Work>;

#[doc = "Owner = keyboard hold schedule"]
#[doc = "Lifetime = 1 key hold until stop or release"]
#[doc = "Cost = 1 key or command per input"]
#[doc = "Failure = Stop clears the schedule"]
#[doc = "Recovery = Resume from a new press"]
#[doc = "Late events = Only activating keys accept a repeat mode"]
#[doc = "Authorize Initialize by keyboard host -> none"]
#[doc = "Authorize Activated by key handler -> none"]
#[doc = "Authorize Input by keyboard input -> Key, Command"]
#[doc = "Authorize Stop by keyboard host -> none"]
impl SingleEffectMachine for Holds {
  type State = Self;
  type Input = ();
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::default().silent()
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match (state, request) {
      (Self::Ready(_) | Self::Activating(_), Request::Stop) => Self::default().silent(),
      (Self::Activating(schedule), Request::Activated(mode)) => Self::activated(schedule, mode),
      (waiting @ Self::Ready(_), Request::Activated(_))
      | (waiting @ Self::Activating(_), Request::Input(_)) => waiting.silent(),
      (Self::Ready(schedule), Request::Input(input)) => Self::input(schedule, input),
    }
  }
}

impl Holds {
  fn input(mut schedule: Schedule, request: Input) -> Result<Turn, Never> {
    let Ok(work) = Self::schedule(&mut schedule, request);

    match work {
      None => Self::Ready(schedule).silent(),
      Some(action) => Ok(Turn {
        state: Self::Activating(schedule),
        effect: Some(action),
      }),
    }
  }

  fn schedule(schedule: &mut Schedule, request: Input) -> Result<Option<Work>, Never> {
    match request {
      Input::Controller(change, now) => Self::controller(schedule, change, now),
      Input::Touch { key, now } => {
        let work = Work::Key(key);
        let Ok(_) = schedule.pressed(Source::Touch, work, TYPING, now);
        Ok(Some(work))
      }
      Input::Lift => {
        let Ok(()) = schedule.released(Source::Touch);
        Ok(None)
      }
      Input::Tick(now) => schedule.due(now),
    }
  }

  fn controller(
    schedule: &mut Schedule,
    change: Change,
    now: Instant,
  ) -> Result<Option<Work>, Never> {
    match change {
      Change::Released { element } => {
        let Ok(()) = schedule.released(Source::Controller(element));
        Ok(None)
      }
      Change::Pressed { element, command } => {
        let Ok(cadence) = command.cadence();
        let work = Work::Command(command);
        let Ok(press) = schedule.pressed(Source::Controller(element), work, cadence, now);
        Ok(match press {
          Press::New => Some(work),
          Press::AlreadyDown => None,
        })
      }
    }
  }

  fn activated(mut schedule: Schedule, mode: RepeatMode) -> Result<Turn, Never> {
    let Ok(()) = match mode {
      RepeatMode::Deleting => schedule.deleting(),
      RepeatMode::Repeating => Ok(()),
      RepeatMode::Once => schedule.stop(),
    };
    Self::Ready(schedule).silent()
  }

  fn silent(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  pub(super) fn stop(&mut self) -> Result<(), Never> {
    let Ok(_) = Self::apply_to(self, Request::Stop);
    Ok(())
  }

  pub(super) fn until(&self, now: Instant) -> Result<Option<Duration>, Never> {
    match self {
      Self::Ready(schedule) => schedule.until(now),
      Self::Activating(_) => Ok(None),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_input_keyboard_service::key_repeat::MOVING;

  const RIGHT: Element = Element::Button("dpad-right");

  fn now() -> Result<Instant, Never> {
    console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time())
  }

  fn move_right(at: Instant) -> Result<Request, Never> {
    Ok(Request::Input(Input::Controller(
      Change::Pressed {
        element: RIGHT,
        command: KeyboardCommand::Right,
      },
      at,
    )))
  }

  #[test]
  fn a_controller_repeat_keeps_its_deadline_until_the_matching_release()
  -> Result<(), &'static str> {
    let Ok(at) = now();
    let due = at.checked_add(MOVING.delay).ok_or("clock range")?;
    let mut holds = Holds::default();
    let Ok(press) = move_right(at);
    let Ok(duplicate) = move_right(due);
    let command = Some(Work::Command(KeyboardCommand::Right));
    assert_eq!(Holds::apply_to(&mut holds, press), Ok(command));
    assert_eq!(holds.until(at), Ok(None));
    assert_eq!(
      Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Repeating)),
      Ok(None)
    );
    assert_eq!(holds.until(at), Ok(Some(MOVING.delay)));
    assert_eq!(Holds::apply_to(&mut holds, duplicate), Ok(None));
    assert_eq!(
      Holds::apply_to(&mut holds, Request::Input(Input::Lift)),
      Ok(None)
    );
    assert_eq!(
      Holds::apply_to(&mut holds, Request::Input(Input::Tick(due))),
      Ok(command)
    );
    let Ok(_) = Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Repeating));
    assert_eq!(holds.until(due), Ok(Some(MOVING.interval)));
    let release = Input::Controller(Change::Released { element: RIGHT }, due);
    assert_eq!(
      Holds::apply_to(&mut holds, Request::Input(release)),
      Ok(None)
    );
    assert_eq!(holds.until(due), Ok(None));
    Ok(())
  }

  #[test]
  fn touch_takes_over_and_lifting_at_the_deadline_prevents_a_repeat() -> Result<(), &'static str>
  {
    let Ok(at) = now();
    let due = at.checked_add(TYPING.delay).ok_or("clock range")?;
    let mut holds = Holds::default();
    let Ok(press) = move_right(at);
    let Ok(_) = Holds::apply_to(&mut holds, press);
    let Ok(_) = Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Repeating));
    let touch = Request::Input(Input::Touch { key: 7, now: at });
    assert_eq!(Holds::apply_to(&mut holds, touch), Ok(Some(Work::Key(7))));
    let Ok(_) = Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Deleting));
    let release = Input::Controller(Change::Released { element: RIGHT }, at);
    let Ok(_) = Holds::apply_to(&mut holds, Request::Input(release));
    assert_eq!(holds.until(at), Ok(Some(TYPING.delay)));
    let Ok(_) = Holds::apply_to(&mut holds, Request::Input(Input::Lift));
    assert_eq!(
      Holds::apply_to(&mut holds, Request::Input(Input::Tick(due))),
      Ok(None)
    );
    assert_eq!(holds.until(at), Ok(None));
    Ok(())
  }

  #[test]
  fn a_key_can_stop_repeating_after_a_layout_change() -> Result<(), &'static str> {
    let Ok(at) = now();
    let due = at.checked_add(TYPING.delay).ok_or("clock range")?;
    let mut holds = Holds::default();
    let touch = Request::Input(Input::Touch { key: 3, now: at });
    let Ok(_) = Holds::apply_to(&mut holds, touch);
    let Ok(_) = Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Repeating));
    let tick = Request::Input(Input::Tick(due));
    assert_eq!(Holds::apply_to(&mut holds, tick), Ok(Some(Work::Key(3))));
    let Ok(_) = Holds::apply_to(&mut holds, Request::Activated(RepeatMode::Once));
    assert_eq!(holds.until(due), Ok(None));
    Ok(())
  }

  #[test]
  fn hiding_during_activation_prevents_the_reply_from_restarting_the_hold() {
    let Ok(at) = now();

    for mode in [
      RepeatMode::Once,
      RepeatMode::Repeating,
      RepeatMode::Deleting,
    ] {
      let mut holds = Holds::default();
      let Ok(press) = move_right(at);
      let Ok(_) = Holds::apply_to(&mut holds, press);
      let Ok(()) = holds.stop();
      assert_eq!(
        Holds::apply_to(&mut holds, Request::Activated(mode)),
        Ok(None)
      );
      assert_eq!(holds.until(at), Ok(None));
    }
  }
}
