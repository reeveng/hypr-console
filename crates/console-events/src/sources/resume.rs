//! Share one logind watch across hardware sources. A suspension may leave every
//! monitor connected without generating a device event. A gap on the system bus
//! can also hide the entire sleep cycle, so refresh once on reconnection.

use super::{Attempt, Publisher, Worker, monitor::Work, refresh, start};
use console_bus::connection::{Bus, ConnectionError, Effect, LocalBus};
use console_bus::messages::{Kind, Message, Truth, Value};
use console_core_effect::{Cause, LiveClock};
use console_core_never::Never;
use console_core_reconnect::Round;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_operating_system_linux::latch::Wakeups;
use console_program_contract::EventGroup;
use std::{io, os::fd::OwnedFd};

const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const MEMBER: &str = "PrepareForSleep";
const GROUPS: [EventGroup; 5] = [
  EventGroup::Sound,
  EventGroup::Battery,
  EventGroup::Network,
  EventGroup::Wifi,
  EventGroup::Bluetooth,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sleep {
  Unknown,
  Suspended,
  Active,
  Disconnected,
}

#[derive(Clone, Copy)]
enum Input {
  Preparing,
  Resumed,
  Lost,
  Connected,
}

impl SingleEffectMachine for Sleep {
  type State = Self;
  type Input = ();
  type Request = Input;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Unknown,
      effect: None,
    })
  }

  fn handle(state: Self, request: Input) -> Result<SingleTransition<Self, Work>, Never> {
    let (next, effect) = match (state, request) {
      (_, Input::Preparing) => (Self::Suspended, None),
      (_, Input::Lost) => (Self::Disconnected, None),
      (Self::Disconnected, Input::Connected)
      | (Self::Unknown | Self::Suspended | Self::Disconnected, Input::Resumed) => {
        (Self::Active, Some(Work::Refresh))
      }
      (Self::Active, Input::Resumed)
      | (Self::Active | Self::Unknown | Self::Suspended, Input::Connected) => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn signal(message: &Message) -> Result<Option<Input>, Never> {
  Ok(
    match (
      message.kind,
      message.path.as_deref(),
      message.interface.as_deref(),
      message.member.as_deref(),
      message.values.as_slice(),
    ) {
      (Kind::Signal, Some(PATH), Some(MANAGER), Some(MEMBER), [Value::Truth(Truth::Yes)]) => {
        Some(Input::Preparing)
      }
      (Kind::Signal, Some(PATH), Some(MANAGER), Some(MEMBER), [Value::Truth(Truth::No)]) => {
        Some(Input::Resumed)
      }
      _ => None,
    },
  )
}

impl Sleep {
  fn update(&mut self, input: Input, say: &Publisher) -> Result<Round, Never> {
    let Ok(next) = Self::handle(*self, input);
    *self = next.state;

    match next.effect {
      None => {}
      Some(Work::Refresh) => {
        for group in &GROUPS {
          match refresh(group, say) {
            Ok(()) => {}
            Err(_closed) => return Ok(Round::Finished),
          }
        }
      }
    }

    Ok(Round::Another)
  }

  fn listen(&mut self, stop: &OwnedFd, say: &Publisher) -> Result<Round, ConnectionError> {
    let mut bus = Bus::system_until(stop).run(&mut LocalBus)?;
    Bus::subscribe(&format!(
      "type='signal',sender='org.freedesktop.login1',path='{PATH}',interface='{MANAGER}',member='{MEMBER}'"
    )).run(&mut bus)?;
    let mut input = Some(Input::Connected);

    #[cfg_attr(
      dylint_lib = "explicit054_no_loop",
      expect(
        explicit054_no_loop,
        reason = "the stop descriptor interrupts the blocking bus receive"
      )
    )]
    loop {
      match input {
        Some(observed) => match self.update(observed, say) {
          Ok(Round::Finished) => return Ok(Round::Finished),
          Ok(Round::Another) => {}
        },
        None => {}
      }

      let message = Bus::receive().run(&mut bus)?;
      let Ok(received) = signal(&message);
      input = received;
    }
  }

  fn attempt(&mut self, stop: &OwnedFd, say: &Publisher) -> Attempt {
    match self.listen(stop, say) {
      Ok(round) => Ok(round),
      Err(ConnectionError::Stopped) => Err(Cause::Interrupt),
      Err(fault) => {
        match self {
          Self::Disconnected => {}
          Self::Unknown | Self::Active | Self::Suspended => {
            console_core_logging::warn!("resume watch interrupted: {fault}")
          }
        }

        let Ok(round) = self.update(Input::Lost, say);
        Ok(round)
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn watch<Dependency: Wakeups>(
  clock: LiveClock,
  say: Publisher,
) -> impl Effect<Worker, io::Error, Dependency> {
  let Ok(initial) = Sleep::initialize(&(), None);
  let mut sleep = initial.state;
  start(clock, move |stop| sleep.attempt(stop, &say))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_linux::latch;

  #[test]
  fn each_resume_or_bus_gap_publishes_one_snapshot_request_per_group() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let Ok(initial) = Sleep::initialize(&(), None);
    let mut sleep = initial.state;
    let mut message = Message {
      kind: Kind::Signal,
      path: Some(PATH.to_owned()),
      interface: Some(MANAGER.to_owned()),
      member: Some(MEMBER.to_owned()),
      ..Message::default()
    };
    assert_eq!(sleep.update(Input::Connected, &say), Ok(Round::Another));
    assert!(matches!(signal(&message), Ok(None)));

    for value in [Truth::No, Truth::No, Truth::Yes, Truth::Yes, Truth::No] {
      message.values = vec![Value::Truth(value)];
      let Ok(observation) = signal(&message);
      let input = observation.ok_or(io::ErrorKind::InvalidData)?;
      assert_eq!(sleep.update(input, &say), Ok(Round::Another));
    }

    for input in [Input::Lost, Input::Lost, Input::Connected, Input::Connected] {
      assert_eq!(sleep.update(input, &say), Ok(Round::Another));
    }

    let Ok(publications) = heard.try_iter();
    let groups = publications.map(|change| {
      assert_eq!(change.text, super::super::REFRESH);
      change.event_group
    });
    assert!(groups.eq((0..3).flat_map(|_| GROUPS)));

    Ok(())
  }
}
