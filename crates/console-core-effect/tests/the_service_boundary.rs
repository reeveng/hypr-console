//! One borrowed transport for the duration of a typed call.

use console_core_effect::{
  portable::{Effect, ScopeError},
  remote_procedure_call::{Access, Call, Failure, Grant, Operation, Reply, Session, Tagged},
  request::Request,
  socket::{ByteCount, Connection, Network, Read},
};
use console_core_time::Duration;

struct Fetch;

impl Request for Fetch {
  type Reply = u8;
  type Error = Fault;
}

const CALL: Call = Call {
  grant: Grant(4),
  operation: Operation(8),
  deadline: Duration::from_secs(3),
  request_limit: ByteCount(1),
  reply_limit: ByteCount(1),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
  Denied,
  Revoked,
  Cancelled,
  TooLarge,
  Missing,
  Cleanup,
  Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
  Check,
  Open,
  Exchange,
  Close,
}

#[derive(Default)]
struct Peer {
  turns: Vec<Turn>,
  observations: Vec<Result<Duration, Fault>>,
  reply: Option<Reply<Fetch>>,
  cleanup: Option<Fault>,
  last_id: u64,
  active: Option<(Connection, Operation)>,
}

impl Network for Peer {
  type Endpoint = Call;
  type Error = Fault;

  fn connect(&mut self, target: Call) -> Result<Connection, Fault> {
    (target.grant == CALL.grant)
      .then_some(())
      .ok_or(Fault::Denied)?;
    self.active.is_none().then_some(()).ok_or(Fault::Denied)?;
    let id = self.last_id.checked_add(1).ok_or(Fault::TooLarge)?;
    let connection = Connection(id);
    self.last_id = id;
    self.active = Some((connection, target.operation));
    self.turns.push(Turn::Open);
    Ok(connection)
  }

  fn send(&mut self, _: Connection, _: &[u8]) -> Result<ByteCount, Fault> {
    Err(Fault::Unsupported)
  }

  fn receive(&mut self, _: Connection, _: &mut [u8]) -> Result<Read, Fault> {
    Err(Fault::Unsupported)
  }

  fn disconnect(&mut self, connection: Connection) -> Result<(), Fault> {
    (self.active.map(|(current, _)| current) == Some(connection))
      .then_some(())
      .ok_or(Fault::Revoked)?;
    self.active = None;
    self.turns.push(Turn::Close);

    match self.cleanup {
      Some(error) => Err(error),
      None => Ok(()),
    }
  }
}

impl Session<Fetch> for Peer {
  fn check(&mut self, call: Call) -> Result<Duration, Fault> {
    self.turns.push(Turn::Check);

    (call.grant == CALL.grant)
      .then_some(())
      .ok_or(Fault::Denied)?;

    match self.observations.pop() {
      Some(observation) => observation,
      None => Ok(Duration::ZERO),
    }
  }

  fn endpoint(&mut self, call: Call) -> Result<Call, Fault> {
    Ok(call)
  }

  fn exchange_on(
    &mut self,
    connection: Connection,
    call: Call,
    _: Fetch,
  ) -> Result<Reply<Fetch>, Fault> {
    (self.active == Some((connection, call.operation)))
      .then_some(())
      .ok_or(Fault::Revoked)?;
    self.turns.push(Turn::Exchange);

    (call.request_limit.min(call.reply_limit) >= ByteCount(1))
      .then_some(())
      .ok_or(Fault::TooLarge)?;
    Ok(match self.reply.take() {
      Some(custom) => custom,
      None => Tagged {
        id: call.operation,
        value: Ok(9),
      },
    })
  }
}

#[test]
fn a_stale_handle_cannot_exchange_or_disconnect_the_active_call() -> Result<(), Fault> {
  let mut peer = Peer::default();
  let stale = peer.connect(CALL)?;
  peer.disconnect(stale)?;
  let current = peer.connect(CALL)?;
  assert!(matches!(
    peer.exchange_on(stale, CALL, Fetch),
    Err(Fault::Revoked)
  ));
  assert_eq!(peer.disconnect(stale), Err(Fault::Revoked));
  assert_eq!(peer.turns, [Turn::Open, Turn::Close, Turn::Open]);
  peer.disconnect(current)?;
  assert_eq!(peer.active, None);
  assert_eq!(
    peer.turns,
    [Turn::Open, Turn::Close, Turn::Open, Turn::Close]
  );
  Ok(())
}

#[test]
fn denial_and_expiry_precede_acquisition() {
  let mut peer = Peer::default();
  let denied = Call {
    grant: Grant(5),
    ..CALL
  };
  let work = denied.scoped(Fetch);
  assert!(peer.turns.is_empty());
  assert_eq!(
    work.run(&mut peer),
    Err(ScopeError::Acquire(Access::Provider(Fault::Denied)))
  );
  peer.observations.push(Ok(CALL.deadline));
  assert_eq!(
    CALL.scoped(Fetch).run(&mut peer),
    Err(ScopeError::Acquire(Access::Expired))
  );
  assert_eq!(peer.turns, [Turn::Check, Turn::Check]);
}

#[test]
fn cancellation_after_connect_still_closes_the_socket() {
  let mut peer = Peer {
    observations: vec![Err(Fault::Cancelled), Ok(Duration::ZERO)],
    ..Peer::default()
  };
  assert_eq!(
    CALL.scoped(Fetch).run(&mut peer),
    Err(ScopeError::Use(Failure::Transport(Access::Provider(
      Fault::Cancelled
    ))))
  );
  assert_eq!(
    peer.turns,
    [Turn::Check, Turn::Open, Turn::Check, Turn::Close]
  );
}

#[test]
fn revocation_and_timeout_withhold_a_previously_authorized_reply() {
  for (observation, failure) in [
    (Err(Fault::Revoked), Access::Provider(Fault::Revoked)),
    (Ok(CALL.deadline), Access::Expired),
  ] {
    let mut peer = Peer {
      observations: vec![observation, Ok(Duration::ZERO), Ok(Duration::ZERO)],
      ..Peer::default()
    };
    assert_eq!(
      CALL.scoped(Fetch).run(&mut peer),
      Err(ScopeError::Use(Failure::Transport(failure)))
    );
    assert_eq!(
      peer.turns,
      [
        Turn::Check,
        Turn::Open,
        Turn::Check,
        Turn::Exchange,
        Turn::Check,
        Turn::Close
      ]
    );
  }
}

#[test]
fn stale_and_remote_failures_keep_their_identity_through_cleanup() {
  let mut peer = Peer {
    cleanup: Some(Fault::Cleanup),
    reply: Some(Tagged {
      id: Operation(7),
      value: Err(Fault::Missing),
    }),
    ..Peer::default()
  };
  assert_eq!(
    CALL.scoped(Fetch).run(&mut peer),
    Err(ScopeError::UseAndRelease(
      Failure::Stale,
      Access::Provider(Fault::Cleanup)
    ))
  );
  peer.cleanup = None;
  let next = Call {
    operation: Operation(9),
    ..CALL
  };
  peer.reply = Some(Tagged {
    id: next.operation,
    value: Err(Fault::Missing),
  });
  assert_eq!(
    next.scoped(Fetch).run(&mut peer),
    Err(ScopeError::Use(Failure::Remote(Fault::Missing)))
  );
  let final_call = Call {
    operation: Operation(10),
    ..CALL
  };
  assert_eq!(final_call.scoped(Fetch).run(&mut peer), Ok(9));
}

#[test]
fn the_provider_observes_the_reply_budget() {
  let mut peer = Peer::default();
  let limited = Call {
    reply_limit: ByteCount(0),
    ..CALL
  };
  assert_eq!(
    limited.scoped(Fetch).run(&mut peer),
    Err(ScopeError::Use(Failure::Transport(Access::Provider(
      Fault::TooLarge
    ))))
  );
  assert_eq!(peer.turns.last(), Some(&Turn::Close));
}
