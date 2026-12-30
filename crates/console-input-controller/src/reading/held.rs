//! Physical buttons contribute to chords. Mapped actions belong to their
//! original presses until release, even if the current mode or table changes.
//! Suspending input releases the actions. Losing a pad also forgets the chord.

use console_core_computer_concepts::Equality;
use console_core_number_conversion::index;
use core::cmp::Ordering;
use core::marker::PhantomData;
use std::collections::{BTreeSet, VecDeque};

use console_core_state_machine::{
  EffectCollector, MultiEffectMachine, Never, SingleEffectMachine,
};

use super::repeat::{self, Due, Repeat};
use super::{AT_ONCE, Mode, Pulled, Seconds, Table, Wake};
use crate::actions::{ButtonPress, MappedAction, RepeatMode};
use crate::buttons;
use crate::effect::Effect;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Held {
  physical: BTreeSet<&'static str>,
  mapped: VecDeque<(&'static str, MappedAction)>,
  repeat: Repeat,
}

pub(super) struct Press<'a> {
  pub button: &'static str,
  pub table: &'a Table,
  pub mode: Mode,
  pub pulled: Pulled,
}

pub(super) enum Request<'a> {
  Down(Press<'a>),
  Up(&'static str),
  Tick(Seconds),
  Suspend,
  Disconnected,
}

struct Buttons<'a>(PhantomData<&'a Table>);

#[doc = "Owner = the controller owns the active mappings and repeat timer"]
#[doc = "Lifetime = 1 turn per button observation"]
#[doc = "Cost = 1 release per held mapping on suspension"]
#[doc = "Failure = ignore unmapped buttons"]
#[doc = "Recovery = clear held actions and stop repeat on disconnect"]
#[doc = "Late events = ignore duplicate presses and unrelated releases"]
#[doc = "Authorize Initialize by controller -> none"]
#[doc = "Authorize Disconnected by device monitor -> Frame"]
#[doc = "Authorize Down by input device -> Dispatch, Frame, Run, Tell"]
#[doc = "Authorize Suspend by session driver -> Frame"]
#[doc = "Authorize Tick by repeat timer -> Dispatch, Frame, Run, Tell"]
#[doc = "Authorize Up by input device -> Frame"]
#[doc = "Forbid Input"]
impl<'a> MultiEffectMachine for Buttons<'a> {
  type State = Held;
  type Input = ();
  type Request = Request<'a>;
  type Effect = Effect;

  fn initialize(
    _: &(),
    _: Option<Held>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Held, Never> {
    Ok(Held::default())
  }

  fn handle(
    mut state: Held,
    request: Self::Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Held, Never> {
    let Ok(()) = match request {
      Request::Down(press) => state.press(press, effects),
      Request::Up(button) => state.release(button, effects),
      Request::Tick(elapsed) => state.tick(elapsed, effects),
      Request::Suspend => state.let_go(effects),
      Request::Disconnected => {
        state.physical.clear();
        state.let_go(effects)
      }
    };
    Ok(state)
  }
}

impl Held {
  pub(super) fn apply(&mut self, request: Request<'_>) -> Result<Vec<Effect>, Never> {
    let Ok(turn) = Buttons::transition(core::mem::take(self), request);
    *self = turn.state;
    Ok(turn.effects)
  }

  pub(super) fn wake(&self) -> Result<Wake, Never> {
    self.repeat.wake()
  }

  fn mapped_position(&self, button: &'static str) -> Result<Option<u32>, Never> {
    Ok(
      (0u32..)
        .zip(&self.mapped)
        .find_map(
          |(position, (name, _))| match Equality::from(*name == button) {
            Equality::Equal => Some(position),
            Equality::Unequal => None,
          },
        ),
    )
  }

  fn action(&self, button: &'static str) -> Result<Option<&MappedAction>, Never> {
    let Ok(position) = self.mapped_position(button);
    Ok(position.and_then(|at| {
      let Ok(slot) = index(at);
      self.mapped.get(slot).map(|(_, action)| action)
    }))
  }

  fn press(
    &mut self,
    press: Press<'_>,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Press {
      button,
      table,
      mode,
      pulled,
    } = press;
    let Ok(previous) = self.action(button);

    match previous {
      Some(_held) => return Ok(()),
      None => {}
    }

    let Ok(mut chord) = pulled.held_names();
    chord.extend(self.physical.iter().copied());
    let Ok(found) = buttons::job_for(table, mode, &chord, button);
    self.physical.insert(button);
    let action = match found {
      Some(job) => &job.action,
      None => return Ok(()),
    };
    let Ok(()) = self.remember(button, action);
    let Ok(acted) = buttons::acted(action, ButtonPress::Down);
    effects.offer_all(acted)
  }

  fn remember(&mut self, button: &'static str, action: &MappedAction) -> Result<(), Never> {
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(self.mapped.len());

    match count.cmp(&AT_ONCE) {
      Ordering::Equal | Ordering::Greater => return Ok(()),
      Ordering::Less => {}
    }

    self.mapped.push_back((button, action.clone()));
    let Ok(repeats) = action.repeats();

    match repeats {
      RepeatMode::WhileHeld => {
        let Ok(_) = self.repeat.observe(repeat::Request::Start(button));
      }
      RepeatMode::Once => {}
    }

    Ok(())
  }

  fn release(
    &mut self,
    button: &'static str,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    self.physical.remove(button);
    let Ok(position) = self.mapped_position(button);
    let matched = match position {
      Some(at) => {
        let Ok(slot) = index(at);
        self.mapped.remove(slot)
      }
      None => return Ok(()),
    };
    let action = match matched {
      Some((_, action)) => action,
      None => return Ok(()),
    };
    let Ok(_) = self.repeat.observe(repeat::Request::Release(button));
    let Ok(acted) = buttons::acted(&action, ButtonPress::Up);
    effects.offer_all(acted)
  }

  fn tick(
    &mut self,
    elapsed: Seconds,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Ok(due) = self.repeat.observe(repeat::Request::Tick(elapsed));
    let button = match due {
      Some(Due(button)) => button,
      None => return Ok(()),
    };
    let Ok(held) = self.action(button);

    match held {
      Some(action) => {
        let Ok(acted) = buttons::acted(action, ButtonPress::Down);
        effects.offer_all(acted)
      }
      None => Ok(()),
    }
  }

  fn let_go(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    let Ok(_) = self.repeat.observe(repeat::Request::Stop);

    for (_, action) in self.mapped.drain(..) {
      let Ok(acted) = buttons::acted(&action, ButtonPress::Up);
      let Ok(()) = effects.offer_all(acted);
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::actions::Action;
  use crate::reading::{STEP_AFTER, Trigger};

  fn down<'a>(
    table: &'a Table,
    button: &'static str,
    pulled: Pulled,
  ) -> Result<Request<'a>, Never> {
    Ok(Request::Down(Press {
      table,
      button,
      mode: Mode::Desktop,
      pulled,
    }))
  }

  #[test]
  fn repeated_unmapped_presses_share_one_physical_button_until_release() {
    let table = Table::default();
    let mut held = Held::default();

    for _ in 0..3 {
      let Ok(press) = down(&table, "l3", Pulled::default());
      assert_eq!(held.apply(press), Ok(Vec::new()));
    }

    assert_eq!(held.physical, BTreeSet::from(["l3"]));
    assert_eq!(held.apply(Request::Up("l3")), Ok(Vec::new()));
    assert_eq!(held, Held::default());
  }

  #[test]
  fn suspension_releases_actions_in_order_and_disconnect_also_clears_the_chord() {
    let table = Table::default();
    let mut held = Held::default();

    for button in ["a", "y"] {
      let Ok(press) = down(&table, button, Pulled::default());
      let Ok(_) = held.apply(press);
    }

    let Ok(first) = Action::Click.does(ButtonPress::Up);
    let Ok(second) = Action::MoreOptions.does(ButtonPress::Up);
    let Ok(turn) = Buttons::transition(held, Request::Suspend);
    assert_eq!(
      turn.effects,
      Vec::from_iter(first.into_iter().chain(second))
    );
    assert_eq!(turn.state.physical, BTreeSet::from(["a", "y"]));
    assert!(turn.state.mapped.is_empty());
    let Ok(lost) = Buttons::transition(turn.state, Request::Disconnected);
    assert_eq!(lost.state, Held::default());
    assert!(lost.effects.is_empty());
  }

  #[test]
  fn a_duplicate_press_and_an_unrelated_release_leave_the_original_repeat_running() {
    let table = Table::default();
    let mut held = Held::default();
    let pulled = Pulled {
      l2: Trigger::Pressed,
      r2: Trigger::Loose,
    };
    let Ok(start) = down(&table, "dpad-right", pulled);
    let Ok(brighter) = held.apply(start);
    assert_eq!(brighter.len(), 1);
    let half = Seconds(STEP_AFTER / 2.0);
    assert_eq!(held.apply(Request::Tick(half)), Ok(Vec::new()));
    let Ok(duplicate) = down(&table, "dpad-right", Pulled::default());
    assert_eq!(held.apply(duplicate), Ok(Vec::new()));
    let Ok(other) = down(&table, "a", Pulled::default());
    let Ok(_) = held.apply(other);
    let Ok(_) = held.apply(Request::Up("a"));
    assert_eq!(held.apply(Request::Tick(half)), Ok(brighter));
    let Ok(_) = held.apply(Request::Suspend);
    assert_eq!(held.wake(), Ok(Wake::OnInput));
    assert_eq!(held.apply(Request::Tick(Seconds(1.0))), Ok(Vec::new()));
  }
}
