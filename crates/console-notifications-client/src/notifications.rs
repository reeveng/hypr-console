//! What the notifications panel is looking at, and what a press does about it.
//!
//! The panel used to hold this in an actor whose whole job was to be reachable
//! from every closure that draws a row. What it holds is one of two things, so
//! the actor was the shape rather than the state, and it is here as a
//! `console_core_state_machine::MultiEffectMachine`: a press goes in, a place and a list of
//! effects comes out, and none of it needs a daemon or a screen.
//!
//! Dismissing goes back to the list before the row it dismissed has gone. The
//! daemon answers the call before it writes the file the panel reads, so a
//! panel that stayed on the row would be drawing a notification no one can act on.
//!
//! Both presses are a call on the bus, which is what `makoctl` was doing in
//! mako's words and is now `busctl` in ours. The arguments is built by
//! `crate::requests`, which is the one place the interface is spelled: a panel
//! that wrote out the name, the path and the member itself would be a second
//! opinion about what this desktop's own daemon is called.

use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::Command;

pub const UP: u32 = 0;

pub const DEEPER: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
  List,
  One(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationsEvent {
  Chosen(u32),
  Open { id: u32, raised: u64 },
  Back,
  Dismissed(u32),
  ClearAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationsEffect {
  Run(Command),
  Replace(u32),
  Refresh,
}

impl EffectDependencies for NotificationsEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Run(_) => &[Service::Process],
      Self::Replace(_) | Self::Refresh => &[Service::Panels],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
  Yes,
  No,
}

pub struct Notifications;

#[doc = "Owner = Notifications panel"]
#[doc = "Lifetime = 1 open panel"]
#[doc = "Cost = 1 selected destination and up to two effects per press"]
#[doc = "Failure = An unavailable daemon can leave the inbox unchanged."]
#[doc = "Recovery = Use the next inbox snapshot to refresh the list after a command."]
#[doc = "Late events = Commands return no state updates. Opening uses both notification id and raise time."]
#[doc = "Authorize Initialize by panel service -> none"]
#[doc = "Authorize Chosen by panel navigation -> Replace"]
#[doc = "Authorize Back by panel navigation -> Replace"]
#[doc = "Authorize Open by selected notification -> Run"]
#[doc = "Authorize Dismissed by notification row -> Run, Replace"]
#[doc = "Authorize ClearAll by list controls -> Run, Refresh"]
impl MultiEffectMachine for Notifications {
  type Input = ();
  type State = Destination;
  type Request = NotificationsEvent;
  type Effect = NotificationsEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Destination>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Destination, Never> {
    let Ok(opening) = initial();

    opening.offered(effects)
  }

  fn handle(
    state: Destination,
    event: NotificationsEvent,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Destination, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn initial() -> Result<Transition<Destination, NotificationsEffect>, Never> {
  let Ok(opening) = Transition::without_effects(Destination::List);

  Ok(opening)
}

fn decide(
  state: &Destination,
  event: &NotificationsEvent,
) -> Result<Transition<Destination, NotificationsEffect>, Never> {
  match event {
    NotificationsEvent::Chosen(id) => Transition::new(
      Destination::One(*id),
      vec![NotificationsEffect::Replace(DEEPER)],
    ),

    NotificationsEvent::Open { id, raised } => {
      let Ok(open) = crate::requests::opening_one(*id, *raised);

      Transition::new(Destination::List, vec![NotificationsEffect::Run(open)])
    }

    NotificationsEvent::Back => back(state),

    NotificationsEvent::Dismissed(id) => {
      let Ok(dismiss) = crate::requests::closing_one(*id);

      Transition::new(
        Destination::List,
        vec![
          NotificationsEffect::Run(dismiss),
          NotificationsEffect::Replace(UP),
        ],
      )
    }

    NotificationsEvent::ClearAll => {
      let Ok(clear) = crate::requests::clear_all();

      Transition::new(
        Destination::List,
        vec![
          NotificationsEffect::Run(clear),
          NotificationsEffect::Refresh,
        ],
      )
    }
  }
}

fn back(state: &Destination) -> Result<Transition<Destination, NotificationsEffect>, Never> {
  match state {
    Destination::One(_) => {
      Transition::new(Destination::List, vec![NotificationsEffect::Replace(UP)])
    }
    Destination::List => Transition::without_effects(*state),
  }
}

pub fn closes(state: &Destination) -> Result<Closes, Never> {
  Ok(match state {
    Destination::List => Closes::Yes,
    Destination::One(_) => Closes::No,
  })
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::run;

  use super::*;

  fn dismissing(id: u32) -> Result<NotificationsEffect, Never> {
    let Ok(runs) = crate::requests::closing_one(id);

    Ok(NotificationsEffect::Run(runs))
  }

  #[test]
  fn a_row_opens_onto_the_notification_it_names() {
    let Ok(said) = run::<Notifications>(&(), &[NotificationsEvent::Chosen(7)]);

    assert_eq!(said.state, Destination::One(7));
    assert_eq!(
      said.on(0),
      Ok(Some([NotificationsEffect::Replace(DEEPER)].as_slice()))
    );
  }

  #[test]
  fn back_out_of_a_notification_is_the_list_and_back_out_of_the_list_is_the_way_out() {
    let Ok(one) = run::<Notifications>(
      &(),
      &[NotificationsEvent::Chosen(7), NotificationsEvent::Back],
    );

    assert_eq!(one.state, Destination::List);
    assert_eq!(
      one.on(1),
      Ok(Some([NotificationsEffect::Replace(UP)].as_slice()))
    );
    assert_eq!(closes(&one.state), Ok(Closes::Yes));
    assert_eq!(closes(&Destination::One(7)), Ok(Closes::No));
  }

  #[test]
  fn opening_a_notification_uses_the_selected_instance() {
    let Ok(said) = run::<Notifications>(&(), &[NotificationsEvent::Open { id: 7, raised: 123 }]);
    let Ok(open) = crate::requests::opening_one(7, 123);

    assert_eq!(said.state, Destination::List);
    assert_eq!(
      said.on(0),
      Ok(Some([NotificationsEffect::Run(open)].as_slice()))
    );
  }

  #[test]
  fn dismissing_one_asks_the_daemon_and_comes_back_to_the_list() {
    let Ok(said) = run::<Notifications>(
      &(),
      &[
        NotificationsEvent::Chosen(7),
        NotificationsEvent::Dismissed(7),
      ],
    );

    let Ok(dismissing) = dismissing(7);

    assert_eq!(said.state, Destination::List);
    assert_eq!(
      said.on(1),
      Ok(Some(
        [dismissing, NotificationsEffect::Replace(UP)].as_slice()
      ))
    );
  }

  #[test]
  fn clearing_them_all_stays_where_it_is_and_draws_again() {
    let Ok(said) = run::<Notifications>(&(), &[NotificationsEvent::ClearAll]);
    let Ok(clear) = crate::requests::clear_all();

    assert_eq!(
      said.on(0),
      Ok(Some(
        [
          NotificationsEffect::Run(clear),
          NotificationsEffect::Refresh
        ]
        .as_slice()
      ))
    );
  }
}
