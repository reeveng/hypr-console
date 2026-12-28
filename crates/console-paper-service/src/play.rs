//! The decisions between a control request, a decoded frame and the next wake.

use console_core_time::Duration;
use console_core_time::ElapsedTime;
use std::io;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::time::Instant;

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};
use console_paper_client::{Motion, Request};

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
  Present,
  Advance,
}

impl<Peer> EffectDependencies for Effect<Peer> {
  fn services(&self) -> Result<&'static [Service], Never> {
    use DisplayEffect::{Advance, Clear, Install, Present, ReadStatus};

    Ok(match self {
      Self::Decode(..) => &[Service::FileSystem],
      Self::Display(Clear(_) | Present | ReadStatus(_)) => &[Service::Display],
      Self::Display(Install(..) | Advance) => &[Service::Clock],
      Self::Reply(..) | Self::Cancel | Self::Stop => &[],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
  Still,
  Due(Instant),
}

impl Playback {
  fn with_timing(timing: Timing, now: Instant) -> Result<Self, Never> {
    Ok(match timing {
      Timing::Still => Self::Still,
      Timing::Moving(delay) => match now.checked_add(delay) {
        Some(next) => Self::Due(next),
        None => Self::Still,
      },
    })
  }

  pub fn wait(self, display: Display, now: Instant) -> Result<Option<Duration>, Never> {
    Ok(match (self, display) {
      (_, Display::Dirty) => Some(Duration::ZERO),
      (Self::Due(due), Display::Ready) => Some(due.time_since_or_zero(now)),
      (Self::Still, _) | (Self::Due(_), Display::Waiting) => None,
    })
  }
}

enum TicketMatch {
  Current,
  Other,
}

fn ticket_match<Peer>(
  pending: &Option<Pending<Peer>>,
  ticket: Ticket,
) -> Result<TicketMatch, Never> {
  Ok(match pending {
    Some(pending_2) => match pending_2.ticket.0.cmp(&ticket.0) {
      std::cmp::Ordering::Equal => TicketMatch::Current,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => TicketMatch::Other,
    },
    None => TicketMatch::Other,
  })
}

pub struct Paper<Peer>(PhantomData<fn() -> Peer>);

struct Pending<Peer> {
  peer: Peer,
  ticket: Ticket,
}

pub struct State<Peer> {
  playback: Playback,
  last: Ticket,
  pending: Option<Pending<Peer>>,
}

impl<Peer> State<Peer> {
  pub fn wait(&self, display: Display, now: Instant) -> Result<Option<Duration>, Never> {
    self.playback.wait(display, now)
  }

  fn cancel(&mut self, effects: &mut Queue<Effect<Peer>>) -> Result<(), Never> {
    match self.pending.take() {
      Some(pending) => {
        let Ok(()) = effects.offer_all([
          Effect::Cancel,
          Effect::Reply(pending.peer, Err(LoadFault::Replaced)),
        ]);
      }
      None => {}
    }

    Ok(())
  }

  fn load(
    &mut self,
    peer: Peer,
    path: PathBuf,
    motion: Motion,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    let next = Ticket(self.last.0.wrapping_add(1));
    self.last = next;

    match self.pending.replace(Pending { peer, ticket: next }) {
      Some(older) => {
        let Ok(()) = effects.offer(Effect::Reply(older.peer, Err(LoadFault::Replaced)));
      }
      None => {}
    }

    effects.offer(Effect::Decode(next, path, motion))
  }

  fn decoded(
    &mut self,
    decoded: Decoded,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    match ticket_match(&self.pending, decoded.ticket) {
      Ok(TicketMatch::Current) => self.install_decoded(decoded, effects),
      Ok(TicketMatch::Other) => Ok(()),
    }
  }

  fn install_decoded(
    &mut self,
    decoded: Decoded,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    match (self.pending.take(), decoded.result) {
      (Some(pending), Ok(prepared)) => effects.offer(Effect::Display(DisplayEffect::Install(
        pending.peer,
        prepared,
      ))),
      (Some(pending), Err(fault)) => effects.offer(Effect::Reply(pending.peer, Err(fault))),
      (None, _) => Ok(()),
    }
  }

  fn commanded(
    &mut self,
    peer: Peer,
    request: Request,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    match request {
      Request::Show(path, motion) => self.load(peer, path, motion, effects),
      Request::Clear(color) => self.cleared(peer, color, effects),
      Request::Query => effects.offer(Effect::Display(DisplayEffect::ReadStatus(peer))),
      Request::Quit => self.quit(peer, effects),
    }
  }

  fn cleared(
    &mut self,
    peer: Peer,
    color: [u8; 3],
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    let Ok(()) = self.cancel(effects);

    self.playback = Playback::Still;
    effects.offer_all([
      Effect::Display(DisplayEffect::Clear(color)),
      Effect::Display(DisplayEffect::Present),
      Effect::Reply(peer, Ok(())),
    ])
  }

  fn quit(&mut self, peer: Peer, effects: &mut Queue<Effect<Peer>>) -> Result<(), Never> {
    let Ok(()) = self.cancel(effects);

    effects.offer_all([Effect::Reply(peer, Ok(())), Effect::Stop])
  }

  fn activated(
    &mut self,
    peer: Peer,
    activation: Activation,
    now: Instant,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    match activation {
      Activation::Unchanged => effects.offer(Effect::Reply(peer, Ok(()))),
      Activation::Modified(timing) => {
        let Ok(scheduled) = Playback::with_timing(timing, now);

        self.playback = scheduled;
        effects.offer_all([
          Effect::Display(DisplayEffect::Present),
          Effect::Reply(peer, Ok(())),
        ])
      }
    }
  }

  fn advanced(
    &mut self,
    timing: Timing,
    now: Instant,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    let Ok(scheduled) = Playback::with_timing(timing, now);

    self.playback = scheduled;
    effects.offer(Effect::Display(DisplayEffect::Present))
  }

  fn woke(
    &self,
    now: Instant,
    display: Display,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<(), Never> {
    match (self.playback, display) {
      (_, Display::Dirty) => effects.offer(Effect::Display(DisplayEffect::Present)),
      (Playback::Due(due), Display::Ready) => match now.cmp(&due) {
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
          effects.offer(Effect::Display(DisplayEffect::Advance))
        }
        std::cmp::Ordering::Less => Ok(()),
      },
      (Playback::Still, Display::Ready | Display::Waiting)
      | (Playback::Due(_), Display::Waiting) => Ok(()),
    }
  }
}

impl<Peer> Machine for Paper<Peer> {
  type Input = ();
  type State = State<Peer>;
  type Request = Event<Peer>;
  type Effect = Effect<Peer>;

  fn initialize(
    (): &(),
    _previous: Option<State<Peer>>,
    _effects: &mut Queue<Effect<Peer>>,
  ) -> Result<State<Peer>, Never> {
    Ok(State {
      playback: Playback::Still,
      last: Ticket(0),
      pending: None,
    })
  }

  fn handle(
    mut state: State<Peer>,
    event: Event<Peer>,
    effects: &mut Queue<Effect<Peer>>,
  ) -> Result<State<Peer>, Never> {
    let Ok(()) = match event {
      Event::Command(peer, request) => state.commanded(peer, request, effects),
      Event::Decoded(decoded) => state.decoded(decoded, effects),
      Event::Activated(peer, activation, now) => state.activated(peer, activation, now, effects),
      Event::Advanced(timing, now) => state.advanced(timing, now, effects),
      Event::Woke(now, display) => state.woke(now, display, effects),
    };

    Ok(state)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn test_now() -> Result<Instant, Never> {
    Ok({
      let Ok(now) =
        console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
      now
    })
  }

  #[test]
  fn a_blocked_output_does_not_keep_the_decoder_awake() {
    let Ok(now) = test_now();
    let playback = Playback::Due(now);
    let state = State::<()> {
      playback,
      last: Ticket(0),
      pending: None,
    };
    assert_eq!(playback.wait(Display::Waiting, now), Ok(None));
    let Ok(blocked) = Paper::transition(state, Event::Woke(now, Display::Waiting));
    assert!(blocked.effects.is_empty());
    let Ok(moving) = Paper::transition(blocked.state, Event::Woke(now, Display::Ready));
    assert!(matches!(
      moving.effects.as_slice(),
      [Effect::Display(DisplayEffect::Advance)]
    ));
  }

  #[test]
  fn a_failed_load_preserves_the_existing_animation_deadline() -> io::Result<()> {
    let Ok(now) = test_now();
    let state = State {
      playback: Playback::Due(now),
      last: Ticket(1),
      pending: Some(Pending {
        ticket: Ticket(1),
        peer: "wallpaper-client",
      }),
    };
    let Ok(step) = Paper::transition(
      state,
      Event::Decoded(Decoded {
        ticket: Ticket(1),
        result: Err(LoadFault::Decode(io::Error::from(
          io::ErrorKind::InvalidData,
        ))),
      }),
    );
    assert_eq!(step.state.playback, Playback::Due(now));
    assert!(step.state.pending.is_none());
    assert!(matches!(
      step.effects.as_slice(),
      [Effect::Reply("wallpaper-client", Err(LoadFault::Decode(_)))]
    ));

    Ok(())
  }

  #[test]
  fn the_old_animation_keeps_playing_and_a_displaced_result_is_ignored() -> io::Result<()> {
    let Ok(now) = test_now();
    let state = State {
      playback: Playback::Due(now),
      last: Ticket(0),
      pending: None,
    };
    let Ok(first) = Paper::transition(
      state,
      Event::Command(
        "first-wallpaper-client",
        Request::Show(PathBuf::from("/first.webp"), Motion::Play),
      ),
    );
    assert!(matches!(
      first.effects.as_slice(),
      [Effect::Decode(Ticket(1), _, Motion::Play)]
    ));
    let Ok(older_frame) = Paper::transition(first.state, Event::Woke(now, Display::Ready));
    assert!(matches!(
      older_frame.effects.as_slice(),
      [Effect::Display(DisplayEffect::Advance)]
    ));
    let Ok(newer) = Paper::transition(
      older_frame.state,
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

    Ok(())
  }
}
