//! The decisions between a control request, a decoded frame and the next wake.

mod loads;
mod playback;

use loads::{Load, Loads};
pub use playback::Frame;
use playback::{Playback, Update};
use std::io;
use std::marker::PhantomData;
use std::path::PathBuf;
use console_operating_system_waiting::clock::Instant;

use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, SingleEffectMachine,
};
use console_core_time::Duration;
use console_wallpaper_client::{Motion, Request};

use crate::picture::Prepared;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
  Still,
  Moving(Duration),
}

pub enum Activation {
  Unchanged,
  Modified(Timing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);

pub struct Decoded {
  pub ticket: Ticket,
  pub result: Result<Prepared, LoadFault>,
}

#[derive(Debug)]
pub enum LoadFault {
  Decode(io::Error),
  Replaced,
  WorkerStopped,
}

impl std::fmt::Display for LoadFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Decode(fault) => write!(to, "{fault}"),
      Self::Replaced => write!(to, "wallpaper load was superseded by a newer request"),
      Self::WorkerStopped => write!(to, "wallpaper decoder stopped"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
  Waiting,
  Dirty,
  Ready,
}

pub enum Event<Peer> {
  Command(Peer, Request),
  Decoded(Decoded),
  Activated(Peer, Activation, Instant),
  Woke(Instant, Display),
  Advanced(Timing, Instant),
}

pub enum Effect<Peer> {
  Decode(Ticket, PathBuf, Motion),
  Cancel,
  Display(DisplayEffect<Peer>),
  Reply(Peer, Result<(), LoadFault>),
  Stop,
}

pub enum DisplayEffect<Peer> {
  Install(Peer, Prepared),
  Clear([u8; 3]),
  ReadStatus(Peer),
  Frame(Frame),
}

impl<Peer> EffectDependencies for Effect<Peer> {
  fn services(&self) -> Result<&'static [Service], Never> {
    use DisplayEffect::{Clear, Install, ReadStatus};

    Ok(match self {
      Self::Decode(..) => &[Service::FileSystem],
      Self::Display(DisplayEffect::Frame(frame)) => return frame.services(),
      Self::Display(Clear(_) | ReadStatus(_)) => &[Service::Display],
      Self::Display(Install(..)) => &[Service::Clock],
      Self::Reply(..) | Self::Cancel | Self::Stop => &[],
    })
  }
}

pub struct Paper<Peer>(PhantomData<fn() -> Peer>);

pub struct Session<Peer> {
  loads: Loads<Peer>,
  playback: Playback,
}

pub enum State<Peer> {
  Running(Session<Peer>),
  Stopped,
}

impl<Peer> State<Peer> {
  pub fn wait(&self, display: Display, now: Instant) -> Result<Option<Duration>, Never> {
    match self {
      Self::Running(session) => session.playback.wait(display, now),
      Self::Stopped => Ok(None),
    }
  }
}

#[doc = "Owner = the wallpaper session owns playback and the current decode ticket"]
#[doc = "Lifetime = 1 turn per session event"]
#[doc = "Cost = 1 active load per session"]
#[doc = "Failure = reply to the peer on decode failure"]
#[doc = "Recovery = replace or cancel the pending load"]
#[doc = "Late events = discard stale tickets and ignore events after stop"]
#[doc = "Authorize Initialize by display driver -> Display"]
#[doc = "Authorize Activated by display driver -> Display, Reply"]
#[doc = "Authorize Advanced by frame driver -> Display"]
#[doc = "Authorize Command by connected peer -> Cancel, Decode, Display, Reply, Stop"]
#[doc = "Authorize Decoded by decoder -> Reply, Display"]
#[doc = "Authorize Woke by display driver -> Display"]
impl<Peer> MultiEffectMachine for Paper<Peer> {
  type Input = ();
  type State = State<Peer>;
  type Request = Event<Peer>;
  type Effect = Effect<Peer>;

  fn initialize(
    (): &(),
    _: Option<State<Peer>>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State<Peer>, Never> {
    let Ok(loads) = Loads::initialize(&(), None, effects);
    let Ok(initial) = Playback::initialize(&(), None);
    let Ok(()) = effects.offer_all(
      initial
        .effect
        .map(|frame| Effect::Display(DisplayEffect::Frame(frame))),
    );

    Ok(State::Running(Session {
      loads,
      playback: initial.state,
    }))
  }

  fn handle(
    state: State<Peer>,
    event: Event<Peer>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State<Peer>, Never> {
    match state {
      State::Running(session) => session.dispatch(event, effects),
      State::Stopped => Ok(State::Stopped),
    }
  }
}

impl<Peer> Session<Peer> {
  fn dispatch(
    mut self,
    event: Event<Peer>,
    effects: &mut impl EffectCollector<Effect<Peer>>,
  ) -> Result<State<Peer>, Never> {
    match event {
      Event::Command(peer, request) => return self.command(peer, request, effects),
      Event::Decoded(decoded) => {
        let Ok(next) = Loads::handle(self.loads, Load::Finished(decoded), effects);
        self.loads = next;
      }
      Event::Activated(peer, activation, now) => {
        let Ok(()) = self.activated(activation, now, effects);
        let Ok(()) = effects.offer(Effect::Reply(peer, Ok(())));
      }
      Event::Advanced(timing, now) => {
        let Ok(()) = self.update(Update::Advanced(timing, now), effects);
      }
      Event::Woke(now, display) => {
        let Ok(()) = self.update(Update::Woke(now, display), effects);
      }
    }

    Ok(State::Running(self))
  }

  fn command(
    mut self,
    peer: Peer,
    request: Request,
    effects: &mut impl EffectCollector<Effect<Peer>>,
  ) -> Result<State<Peer>, Never> {
    match request {
      Request::Show(path, motion) => {
        let Ok(next) = Loads::handle(self.loads, Load::Show(peer, path, motion), effects);
        self.loads = next;
      }
      Request::Query => {
        let Ok(()) = effects.offer(Effect::Display(DisplayEffect::ReadStatus(peer)));
      }
      Request::Clear(color) => {
        let Ok(next) = Loads::handle(self.loads, Load::Cancel, effects);
        self.loads = next;
        let Ok(()) = effects.offer(Effect::Display(DisplayEffect::Clear(color)));
        let Ok(()) = self.update(Update::Clear, effects);
        let Ok(()) = effects.offer(Effect::Reply(peer, Ok(())));
      }
      Request::Quit => {
        let Ok(_cancelled) = Loads::handle(self.loads, Load::Cancel, effects);
        let Ok(()) = effects.offer_all([Effect::Reply(peer, Ok(())), Effect::Stop]);
        return Ok(State::Stopped);
      }
    }

    Ok(State::Running(self))
  }

  fn activated(
    &mut self,
    activation: Activation,
    now: Instant,
    effects: &mut impl EffectCollector<Effect<Peer>>,
  ) -> Result<(), Never> {
    match activation {
      Activation::Unchanged => Ok(()),
      Activation::Modified(timing) => self.update(Update::Changed(timing, now), effects),
    }
  }

  fn update(
    &mut self,
    request: Update,
    effects: &mut impl EffectCollector<Effect<Peer>>,
  ) -> Result<(), Never> {
    let Ok(frame) = self.playback.observe(request);
    effects.offer_all(frame.map(|action| Effect::Display(DisplayEffect::Frame(action))))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn test_now() -> Result<Instant, Never> {
    Ok({
      let Ok(now) =
        console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
      now
    })
  }

  fn playing(now: Instant) -> Result<State<&'static str>, Never> {
    let Ok(initial) = Paper::initial_transition(&(), None);
    let activation = Activation::Modified(Timing::Moving(Duration::ZERO));
    let Ok(start) =
      Paper::transition(initial.state, Event::Activated("original", activation, now));
    assert!(matches!(
      start.effects.as_slice(),
      [
        Effect::Display(DisplayEffect::Frame(Frame::Present)),
        Effect::Reply("original", Ok(()))
      ]
    ));
    Ok(start.state)
  }

  fn loading(peer: &'static str, now: Instant) -> Result<State<&'static str>, Never> {
    let Ok(state) = playing(now);
    let request = Request::Show(PathBuf::from("/new.webp"), Motion::Play);
    let Ok(start) = Paper::transition(state, Event::Command(peer, request));
    assert!(matches!(
      start.effects.as_slice(),
      [Effect::Decode(Ticket(1), _, Motion::Play)]
    ));
    Ok(start.state)
  }

  #[test]
  fn a_blocked_output_does_not_keep_the_decoder_awake() {
    let Ok(now) = test_now();
    let Ok(state) = playing(now);
    assert_eq!(state.wait(Display::Waiting, now), Ok(None));
    let Ok(blocked) = Paper::transition(state, Event::Woke(now, Display::Waiting));
    assert!(blocked.effects.is_empty());
    let Ok(moving) = Paper::transition(blocked.state, Event::Woke(now, Display::Ready));
    assert!(matches!(
      moving.effects.as_slice(),
      [Effect::Display(DisplayEffect::Frame(Frame::Advance))]
    ));
  }

  #[test]
  fn a_failed_load_preserves_the_existing_animation_deadline() -> io::Result<()> {
    let Ok(now) = test_now();
    let Ok(pending) = loading("wallpaper-client", now);
    let Ok(step) = Paper::transition(
      pending,
      Event::Decoded(Decoded {
        ticket: Ticket(1),
        result: Err(LoadFault::Decode(io::Error::from(
          io::ErrorKind::InvalidData,
        ))),
      }),
    );
    assert_eq!(
      step.state.wait(Display::Ready, now),
      Ok(Some(Duration::ZERO))
    );
    assert!(matches!(
      step.state,
      State::Running(Session {
        loads: Loads::Idle(Ticket(1)),
        ..
      })
    ));
    assert!(matches!(
      step.effects.as_slice(),
      [Effect::Reply("wallpaper-client", Err(LoadFault::Decode(_)))]
    ));

    Ok(())
  }

  #[test]
  fn the_old_animation_keeps_playing_and_a_displaced_result_is_ignored() -> io::Result<()> {
    let Ok(now) = test_now();
    let Ok(first) = loading("first-wallpaper-client", now);
    let Ok(older_frame) = Paper::transition(first, Event::Woke(now, Display::Ready));
    assert!(matches!(
      older_frame.effects.as_slice(),
      [Effect::Display(DisplayEffect::Frame(Frame::Advance))]
    ));
    let delay = Duration::from_millis(32);
    let Ok(advanced) = Paper::transition(
      older_frame.state,
      Event::Advanced(Timing::Moving(delay), now),
    );
    assert!(matches!(
      advanced.effects.as_slice(),
      [Effect::Display(DisplayEffect::Frame(Frame::Present))]
    ));
    let Ok(newer) = Paper::transition(
      advanced.state,
      Event::Command(
        "second-wallpaper-client",
        Request::Show(PathBuf::from("/second.webp"), Motion::Play),
      ),
    );
    assert!(matches!(
      newer.effects.as_slice(),
      [
        Effect::Reply("first-wallpaper-client", Err(LoadFault::Replaced)),
        Effect::Decode(Ticket(2), _, Motion::Play)
      ]
    ));
    let Ok(stale) = Paper::transition(
      newer.state,
      Event::Decoded(Decoded {
        ticket: Ticket(1),
        result: Ok(Prepared::Reuse(Motion::Play)),
      }),
    );
    assert!(stale.effects.is_empty());
    let Ok(current) = Paper::transition(
      stale.state,
      Event::Decoded(Decoded {
        ticket: Ticket(2),
        result: Ok(Prepared::Reuse(Motion::Play)),
      }),
    );
    assert!(matches!(
      current.effects.as_slice(),
      [Effect::Display(DisplayEffect::Install(
        "second-wallpaper-client",
        Prepared::Reuse(Motion::Play)
      ))]
    ));

    let Ok(reused) = Paper::transition(
      current.state,
      Event::Activated("second-wallpaper-client", Activation::Unchanged, now),
    );
    assert!(matches!(
      reused.effects.as_slice(),
      [Effect::Reply("second-wallpaper-client", Ok(()))]
    ));
    assert_eq!(reused.state.wait(Display::Ready, now), Ok(Some(delay)));

    Ok(())
  }

  #[test]
  fn clear_cancels_the_load_before_presenting_and_revokes_both_replies() {
    let Ok(now) = test_now();
    let Ok(state) = loading("loading", now);
    let Ok(due) = Paper::transition(state, Event::Woke(now, Display::Ready));
    let Ok(clear) = Paper::transition(
      due.state,
      Event::Command("clear", Request::Clear([1, 2, 3])),
    );
    assert!(matches!(
      clear.effects.as_slice(),
      [
        Effect::Cancel,
        Effect::Reply("loading", Err(LoadFault::Replaced)),
        Effect::Display(DisplayEffect::Clear([1, 2, 3])),
        Effect::Display(DisplayEffect::Frame(Frame::Present)),
        Effect::Reply("clear", Ok(())),
      ]
    ));

    let Ok(late) = Paper::transition(
      clear.state,
      Event::Advanced(Timing::Moving(Duration::ZERO), now),
    );
    assert!(late.effects.is_empty());
    assert_eq!(late.state.wait(Display::Ready, now), Ok(None));
    let Ok(stale) = Paper::transition(
      late.state,
      Event::Decoded(Decoded {
        ticket: Ticket(1),
        result: Ok(Prepared::Reuse(Motion::Play)),
      }),
    );
    assert!(stale.effects.is_empty());
    let Ok(next) = Paper::transition(
      stale.state,
      Event::Command(
        "next",
        Request::Show(PathBuf::from("/next.webp"), Motion::Play),
      ),
    );
    assert!(matches!(
      next.effects.as_slice(),
      [Effect::Decode(Ticket(2), _, _)]
    ));
  }

  #[test]
  fn quit_settles_both_clients_and_silences_the_session() {
    let Ok(now) = test_now();
    let Ok(state) = loading("loading", now);
    let Ok(quit) = Paper::transition(state, Event::Command("quit", Request::Quit));
    assert!(matches!(
      quit.effects.as_slice(),
      [
        Effect::Cancel,
        Effect::Reply("loading", Err(LoadFault::Replaced)),
        Effect::Reply("quit", Ok(())),
        Effect::Stop,
      ]
    ));
    let mut stopped = quit.state;

    for event in [
      Event::Decoded(Decoded {
        ticket: Ticket(1),
        result: Err(LoadFault::WorkerStopped),
      }),
      Event::Woke(now, Display::Dirty),
      Event::Activated("late", Activation::Modified(Timing::Still), now),
      Event::Command("query", Request::Query),
    ] {
      let Ok(late) = Paper::transition(stopped, event);
      assert!(late.effects.is_empty());
      assert_eq!(late.state.wait(Display::Dirty, now), Ok(None));
      stopped = late.state;
    }
  }

  #[test]
  fn only_a_ready_output_consumes_the_deadline_and_only_once() {
    let Ok(now) = test_now();
    let Ok(mut state) = playing(now);

    for (display, expected) in [
      (Display::Dirty, Some(Frame::Present)),
      (Display::Waiting, None),
      (Display::Ready, Some(Frame::Advance)),
      (Display::Ready, None),
    ] {
      let Ok(step) = Paper::transition(state, Event::Woke(now, display));

      match expected {
        Some(frame) => {
          assert!(
            matches!(step.effects.as_slice(), [Effect::Display(DisplayEffect::Frame(actual))] if *actual == frame)
          )
        }
        None => assert!(step.effects.is_empty()),
      }

      state = step.state;
    }

    assert_eq!(state.wait(Display::Ready, now), Ok(None));
    let delay = Duration::from_millis(10);
    let Ok(reply) = Paper::transition(state, Event::Advanced(Timing::Moving(delay), now));
    let Ok(early) = Paper::transition(reply.state, Event::Woke(now, Display::Ready));
    assert!(early.effects.is_empty());
    assert_eq!(early.state.wait(Display::Ready, now), Ok(Some(delay)));
  }
}
