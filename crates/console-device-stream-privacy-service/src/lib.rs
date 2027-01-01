//! OBS observations drive browser context switches and temporary desktop holds.

use console_core_time::Duration;

use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};
use console_program_contract::{Effect, Event, Subscription, Timer};

const POLL: Timer = Timer {
  name: "OBS",
  interval: Duration::from_secs(3),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
  Closed,
  Idle,
  Invalid,
  Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Obs {
  pub streaming: Output,
  pub recording: Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
  LogsChanged,
  State(Obs),
}

impl Obs {
  fn update_holds(
    self,
    effects: &mut impl EffectCollector<Effect<DesktopEffect>>,
  ) -> Result<(), Never> {
    match self.streaming {
      Output::Active => {
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Hold(
          Inhibition::Notifications,
        )));
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Hold(Inhibition::Screen)));
      }
      Output::Closed | Output::Idle => {
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Release));
      }
      Output::Invalid => {}
    }

    Ok(())
  }

  pub const CLOSED: Self = Self {
    streaming: Output::Closed,
    recording: Output::Closed,
  };
  pub const UNREADABLE: Self = Self {
    streaming: Output::Invalid,
    recording: Output::Invalid,
  };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
  Idle,
  Active,
}

impl Capture {
  fn observe(
    self,
    obs: Obs,
    effects: &mut impl EffectCollector<Effect<DesktopEffect>>,
  ) -> Result<Self, Never> {
    Ok(match (obs.streaming, obs.recording) {
      (Output::Active, _) | (_, Output::Active) => {
        match self {
          Self::Idle => {
            let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::SwitchBrowser));
          }
          Self::Active => {}
        }

        Self::Active
      }
      (Output::Invalid, _) | (_, Output::Invalid) => self,
      (Output::Closed | Output::Idle, Output::Closed | Output::Idle) => Self::Idle,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inhibition {
  Notifications,
  Screen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopEffect {
  Observe,
  SwitchBrowser,
  Hold(Inhibition),
  Release,
  Publish(Output),
}

impl EffectDependencies for DesktopEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Observe | Self::Publish(_) => &[Service::FileSystem],
      Self::SwitchBrowser => &[
        Service::Configuration,
        Service::FileSystem,
        Service::Process,
      ],
      Self::Hold(Inhibition::Notifications) => &[Service::Notifications],
      Self::Hold(Inhibition::Screen) => &[Service::Power],
      Self::Release => &[Service::Notifications, Service::Power],
    })
  }
}

pub struct StreamPrivacy;

#[doc = "Reject unknown services."]
#[doc = "Owner = the privacy observer owns its poll timer and published state"]
#[doc = "Lifetime = 1 turn per observation"]
#[doc = "Cost = 1 poll subscription per observer"]
#[doc = "Failure = publish closed output on shutdown"]
#[doc = "Recovery = poll again on a timer or log change"]
#[doc = "Late events = ignore unrelated timers and observations"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by privacy observer -> Custom"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by runtime -> Subscribe, Custom"]
#[doc = "Authorize Replied by runtime -> none"]
#[doc = "Authorize Stopping by runtime -> Unsubscribe, Custom"]
#[doc = "Authorize Tick by poll timer -> Custom"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Write"]
impl MultiEffectMachine for StreamPrivacy {
  type Input = ();
  type State = Capture;
  type Request = Event<Observation>;
  type Effect = Effect<DesktopEffect>;

  fn initialize(
    _: &(),
    _: Option<Capture>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Capture, Never> {
    Ok(Capture::Idle)
  }

  fn handle(
    capture: Capture,
    event: Event<Observation>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Capture, Never> {
    match event {
      Event::Opened => {
        let Ok(()) = effects.offer(Effect::Subscribe(Subscription::Timer(POLL)));
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Observe));
      }
      Event::Tick(POLL, _) | Event::Custom(Observation::LogsChanged) => {
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Observe));
      }
      Event::Custom(Observation::State(obs)) => {
        let Ok(()) = obs.update_holds(effects);
        let Ok(next) = capture.observe(obs, effects);
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Publish(obs.streaming)));
        return Ok(next);
      }
      Event::Stopping => {
        let Ok(()) = effects.offer(Effect::Unsubscribe(Subscription::Timer(POLL)));
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Release));
        let Ok(()) = effects.offer(Effect::Custom(DesktopEffect::Publish(Output::Closed)));
        return Ok(Capture::Idle);
      }
      Event::Tick(_, _)
      | Event::Modified(_)
      | Event::Replied(_)
      | Event::Written(_)
      | Event::Chosen(_) => {}
    }

    Ok(capture)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use DesktopEffect::{Hold, Publish, Release, SwitchBrowser};
  use Output::{Active, Closed, Idle, Invalid};

  #[test]
  fn the_browser_switches_once_until_both_outputs_stop() {
    let mut capture = Capture::Idle;

    for (streaming, recording, next, expected) in [
      (
        Active,
        Idle,
        Capture::Active,
        vec![
          Hold(Inhibition::Notifications),
          Hold(Inhibition::Screen),
          SwitchBrowser,
          Publish(Active),
        ],
      ),
      (
        Active,
        Active,
        Capture::Active,
        vec![
          Hold(Inhibition::Notifications),
          Hold(Inhibition::Screen),
          Publish(Active),
        ],
      ),
      (Idle, Active, Capture::Active, vec![Release, Publish(Idle)]),
      (Invalid, Invalid, Capture::Active, vec![Publish(Invalid)]),
      (Idle, Active, Capture::Active, vec![Release, Publish(Idle)]),
      (Idle, Idle, Capture::Idle, vec![Release, Publish(Idle)]),
      (
        Idle,
        Active,
        Capture::Active,
        vec![Release, SwitchBrowser, Publish(Idle)],
      ),
      (
        Closed,
        Closed,
        Capture::Idle,
        vec![Release, Publish(Closed)],
      ),
      (
        Active,
        Idle,
        Capture::Active,
        vec![
          Hold(Inhibition::Notifications),
          Hold(Inhibition::Screen),
          SwitchBrowser,
          Publish(Active),
        ],
      ),
    ] {
      let Ok(turn) = StreamPrivacy::transition(
        capture,
        Event::Custom(Observation::State(Obs {
          streaming,
          recording,
        })),
      );

      assert_eq!(turn.state, next);
      assert_eq!(
        turn.effects,
        expected.into_iter().map(Effect::Custom).collect::<Vec<_>>()
      );
      capture = turn.state;
    }
  }

  #[test]
  fn an_obs_log_change_requests_an_immediate_observation() {
    let Ok(updated) =
      StreamPrivacy::transition(Capture::Idle, Event::Custom(Observation::LogsChanged));
    assert_eq!(
      updated.effects,
      vec![Effect::Custom(DesktopEffect::Observe)]
    );
  }

  #[test]
  fn stopping_releases_the_stream_holds() {
    let Ok(stopping) = StreamPrivacy::transition(Capture::Active, Event::Stopping);

    assert_eq!(stopping.state, Capture::Idle);
    assert_eq!(
      stopping.effects,
      vec![
        Effect::Unsubscribe(Subscription::Timer(POLL)),
        Effect::Custom(Release),
        Effect::Custom(Publish(Closed)),
      ],
    );
  }
}
