//! One subscription per socket. Only the handshake uses a request serial.
//! Unsolicited frames may follow once the first snapshot has been published.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_program_contract::services::desktop::observation::Cursor;

use super::super::{Error, Reply, Workspace, reply_for, workspace_reply};

pub(super) const SERIAL: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Session {
  Handshake,
  Publishing(Cursor),
  Following(Cursor),
  Closed,
}

pub(super) enum Outcome {
  Frame(Result<(u64, Reply), Error>),
  Published(Result<(), Error>),
}

#[derive(Debug)]
pub(super) enum Work {
  Subscribe(Duration),
  Receive,
  Publish(Workspace),
  Reject(Error),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Subscribe(_) | Self::Receive => {
        &[Service::Events, Service::Clock, Service::Diagnostics]
      }
      Self::Publish(_) => &[Service::Channels],
      Self::Reject(_) => &[],
    })
  }
}

type Turn = SingleTransition<Session, Work>;

#[doc = "Owner = The watch fiber owns one socket, a bounded frame buffer and one publication slot."]
#[doc = "Lifetime = 1 socket until interruption or failure, with one shared deadline for the handshake."]
#[doc = "Cost = 1 frame or publication per transition, bounded by the relay reply limit."]
#[doc = "Failure = Retire the socket before reporting stale and classifying the failure."]
#[doc = "Recovery = A new socket requires a fresh handshake even after a successful publication."]
#[doc = "Late events = Closed sessions ignore replies and serials are checked in the receiving phase."]
#[doc = "Authorize Initialize by watch owner -> Subscribe"]
#[doc = "Authorize Frame by relay socket -> Publish, Reject"]
#[doc = "Authorize Published by publication slot -> Receive, Reject"]
impl SingleEffectMachine for Session {
  type State = Self;
  type Input = Duration;
  type Request = Outcome;
  type Effect = Work;

  fn initialize(deadline: &Duration, _: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::Handshake,
      effect: Some(Work::Subscribe(*deadline)),
    })
  }

  fn handle(state: Self, outcome: Outcome) -> Result<Turn, Never> {
    let (cursor, result) = match (state, outcome) {
      (Self::Handshake, Outcome::Frame(frame)) => {
        (Cursor::default(), frame.and_then(first_workspace))
      }
      (Self::Following(cursor), Outcome::Frame(frame)) => {
        (cursor, frame.and_then(workspace_reply))
      }
      (Self::Publishing(cursor), Outcome::Published(Ok(()))) => {
        return Ok(Turn {
          state: Self::Following(cursor),
          effect: Some(Work::Receive),
        });
      }
      (Self::Publishing(cursor), Outcome::Published(Err(fault))) => (cursor, Err(fault)),
      (Self::Handshake | Self::Following(_), Outcome::Published(_))
      | (Self::Publishing(_), Outcome::Frame(_))
      | (Self::Closed, _) => {
        return Ok(Turn {
          state,
          effect: None,
        });
      }
    };

    publication(cursor, result)
  }
}

fn publication(mut cursor: Cursor, result: Result<Workspace, Error>) -> Result<Turn, Never> {
  Ok(
    match result.and_then(|workspace| workspace.accepted(&mut cursor)) {
      Ok(workspace) => Turn {
        state: Session::Publishing(cursor),
        effect: Some(Work::Publish(workspace)),
      },
      Err(fault) => Turn {
        state: Session::Closed,
        effect: Some(Work::Reject(fault)),
      },
    },
  )
}

fn first_workspace(frame: (u64, Reply)) -> Result<Workspace, Error> {
  let reply = reply_for(SERIAL, frame)?;

  match reply {
    Reply::Workspace(workspace) => Ok(workspace),
    Reply::Pong | Reply::Failure(_) => Err(Error::InvalidReply),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn snapshot(serial: u64) -> Result<Outcome, Never> {
    Ok(Outcome::Frame(Ok((
      serial,
      Reply::Workspace(Workspace::Stale),
    ))))
  }

  #[test]
  fn stale_does_not_reset_a_cursor_but_reconnection_does() {
    let fresh = |serial, generation, revision| {
      Outcome::Frame(Ok((
        serial,
        Reply::Workspace(Workspace::Fresh {
          generation,
          revision,
          snapshot: console_compositor::workspace_snapshot::Snapshot {
            focused: None,
            layers: Vec::new(),
            front: None,
            workspaces: Vec::new(),
            clients: Vec::new(),
            monitors: Vec::new(),
          },
        }),
      )))
    };
    let mut session = Session::Handshake;
    for (generation, revision) in [(2, 3), (2, 1), (1, 8)] {
      let Ok(start) = Session::initialize(&Duration::from_secs(2), Some(session));
      session = start.state;
      assert!(matches!(
        session.observe(fresh(SERIAL, 2, 3)),
        Ok(Some(Work::Publish(_)))
      ));
      let Ok(_) = session.observe(Outcome::Published(Ok(())));
      let Ok(stale) = snapshot(0);
      let Ok(_) = session.observe(stale);
      let Ok(_) = session.observe(Outcome::Published(Ok(())));
      assert!(matches!(
        session.observe(fresh(0, generation, revision)),
        Ok(Some(Work::Reject(Error::InvalidReply)))
      ));
      assert_eq!(session, Session::Closed);
    }
  }

  #[test]
  fn publication_must_settle_before_the_next_frame_can_be_read() {
    let deadline = Duration::from_secs(2);
    let Ok(start) = Session::initialize(&deadline, Some(Session::Following(Cursor::default())));
    assert!(matches!(start.effect, Some(Work::Subscribe(until)) if until == deadline));
    let mut session = start.state;
    let Ok(first) = snapshot(SERIAL);
    let Ok(publish) = session.observe(first);
    assert!(matches!(publish, Some(Work::Publish(Workspace::Stale))));
    let Ok(early) = snapshot(0);
    assert!(matches!(session.observe(early), Ok(None)));
    assert_eq!(session, Session::Publishing(Cursor::default()));
    let Ok(read) = session.observe(Outcome::Published(Ok(())));
    assert!(matches!(read, Some(Work::Receive)));
    let Ok(update) = snapshot(0);
    let Ok(next) = session.observe(update);
    assert!(matches!(next, Some(Work::Publish(Workspace::Stale))));
    let Ok(rejected) = session.observe(Outcome::Published(Err(Error::Closed)));
    assert!(matches!(rejected, Some(Work::Reject(Error::Closed))));
    assert_eq!(session, Session::Closed);
    assert!(matches!(
      session.observe(Outcome::Published(Ok(()))),
      Ok(None)
    ));
  }

  #[test]
  fn a_late_handshake_or_premature_update_closes_only_its_socket() {
    for (mut session, serial) in [
      (Session::Handshake, 0),
      (Session::Following(Cursor::default()), SERIAL),
    ] {
      let Ok(wrong) = snapshot(serial);
      let Ok(rejected) = session.observe(wrong);
      assert!(matches!(rejected, Some(Work::Reject(Error::InvalidReply))));
      assert_eq!(session, Session::Closed);
      let Ok(late) = snapshot(SERIAL);
      assert!(matches!(session.observe(late), Ok(None)));
    }
  }
}
