//! Share one logind watch across hardware sources. A suspension may leave every
//! monitor connected without generating a device event. A gap on the system bus
//! can also hide the entire sleep cycle, so refresh once on reconnection.

use super::{Attempt, Publisher, Worker, monitor::Work, refresh, start};
use console_bus::connection::{Bus, ConnectionError, Effect, LocalBus};
use console_core_effect::{Cause, LiveClock};
use console_core_never::Never;
use console_core_reconnect::Round;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_logind_client::{SleepSignal, sleep_match, sleep_signal};
use console_operating_system::latch::Wakeups;
use console_program_contract::EventGroup;
use std::{io, os::fd::OwnedFd};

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
  Sleep(SleepSignal),
  Lost,
  Connected,
}

#[doc = "Reject unknown services."]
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
      (_, Input::Sleep(SleepSignal::Preparing)) => (Self::Suspended, None),
      (_, Input::Lost) => (Self::Disconnected, None),
      (Self::Disconnected, Input::Connected)
      | (
        Self::Unknown | Self::Suspended | Self::Disconnected,
        Input::Sleep(SleepSignal::Resumed),
      ) => (Self::Active, Some(Work::Refresh)),
      (Self::Active, Input::Sleep(SleepSignal::Resumed))
      | (Self::Active | Self::Unknown | Self::Suspended, Input::Connected) => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Sleep {
  fn update(&mut self, input: Input, say: &Publisher) -> Result<Round, Never> {
    let Ok(work) = self.observe(input);

    match work {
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
    let Ok(rule) = sleep_match();
    Bus::subscribe(&rule).run(&mut bus)?;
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
      let Ok(received) = sleep_signal(&message);
      input = received.map(Input::Sleep);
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
  use console_operating_system::latch;

  #[test]
  fn each_resume_or_bus_gap_publishes_one_snapshot_request_per_group() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let Ok(initial) = Sleep::initialize(&(), None);
    let mut sleep = initial.state;
    assert_eq!(sleep.update(Input::Connected, &say), Ok(Round::Another));

    use SleepSignal::{Preparing, Resumed};

    for signal in [Resumed, Resumed, Preparing, Preparing, Resumed] {
      assert_eq!(sleep.update(Input::Sleep(signal), &say), Ok(Round::Another));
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
