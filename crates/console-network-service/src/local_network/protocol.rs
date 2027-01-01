//! One isolated LAN exchange per socket. Probes finish on an offer. Downloads
//! must lease the configured address, resolve the pinned server and receive one
//! complete block, in that order. The driver commits a turn only after sending
//! its command. A failed send ends this socket's scope without publishing data.

use super::{Error, dhcp, resolver};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};

pub(super) const CLIENT: [u8; 4] = [10, 0, 2, 15];
pub(super) const GATEWAY: [u8; 4] = [10, 0, 2, 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
  Stall,
  Replace,
  Fetch(u16, Resource),
  Reconnect(u16),
}

impl Attempt {
  pub(super) fn transaction(self) -> Result<[u8; 4], Never> {
    Ok(match self {
      Self::Stall => *b"NET1",
      Self::Replace => *b"NET2",
      Self::Fetch(port, _) | Self::Reconnect(port) => u32::from(port).to_be_bytes(),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
  Token,
  First,
  Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Response {
  Reachable,
  Value([u8; 4]),
  Part([u8; 40]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Goal {
  Reconnect,
  Download(Resource),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
  Waiting(Attempt),
  Leasing(u16, Goal),
  Resolving(u16, Goal),
  Fetching(Resource),
  Answer(Response),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
  Discover(Attempt),
  Lease(u16),
  Resolve(u16),
  Fetch(Resource),
  Acknowledge(u16),
}

impl EffectDependencies for Command {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Fetch(_)
      | Self::Discover(_)
      | Self::Lease(_)
      | Self::Resolve(_)
      | Self::Acknowledge(_) => &[Service::Network],
    })
  }
}

pub(super) struct Datagram<'a> {
  pub(super) address: [u8; 4],
  pub(super) port: u16,
  pub(super) bytes: &'a [u8],
}

type Turn = SingleTransition<Result<Phase, Error>, Command>;

#[doc = "A reply is decoded against the current phase before it can enter the machine."]
#[doc = "Invalid packets fail the exchange. Unrelated or stale traffic has no effect."]
pub(super) enum Reply {
  Unrelated,
  Offer([u8; 4]),
  Lease,
  Resolution,
  Block(u16, Response),
}

#[doc = "Owner = the exchange holds one socket for one attempt"]
#[doc = "Lifetime = 1 turn per datagram within the host deadline and poll budget"]
#[doc = "Cost = 1 receive and at most one send per turn"]
#[doc = "Failure = discard the proposed phase if the send fails and retire the socket"]
#[doc = "Recovery = start a new exchange with a fresh transaction after device retirement"]
#[doc = "Late events = ignore unrelated traffic and preserve terminal results"]
#[doc = "Authorize Initialize by the link owner -> Discover"]
#[doc = "Authorize Ok by the peer matching the phase and transaction -> Lease, Resolve, Fetch, Acknowledge"]
#[doc = "Authorize Err by the socket driver -> none"]
impl SingleEffectMachine for Reply {
  type Input = Attempt;
  type State = Result<Phase, Error>;
  type Effect = Command;
  type Request = Result<Self, Error>;

  fn initialize(attempt: &Attempt, previous: Option<Self::State>) -> Result<Turn, Never> {
    Ok(match previous {
      None => SingleTransition {
        state: Ok(Phase::Waiting(*attempt)),
        effect: Some(Command::Discover(*attempt)),
      },
      Some(state) => SingleTransition {
        state,
        effect: None,
      },
    })
  }

  fn handle(state: Self::State, reply: Self::Request) -> Result<Turn, Never> {
    match (state, reply) {
      (Ok(Phase::Answer(answer)), _) => Ok(SingleTransition {
        state: Ok(Phase::Answer(answer)),
        effect: None,
      }),
      (Err(error), _) | (Ok(_), Err(error)) => Ok(SingleTransition {
        state: Err(error),
        effect: None,
      }),
      (Ok(phase), Ok(event)) => event.transition(phase),
    }
  }
}

impl Reply {
  fn transition(self, phase: Phase) -> Result<Turn, Never> {
    let (next, effect) = match (phase, self) {
      (Phase::Waiting(attempt), Self::Offer(address)) => return Self::offer(attempt, address),
      (Phase::Leasing(port, resource), Self::Lease) => (
        Phase::Resolving(port, resource),
        Some(Command::Resolve(port)),
      ),
      (Phase::Resolving(_, Goal::Reconnect), Self::Resolution) => {
        (Phase::Answer(Response::Reachable), None)
      }
      (Phase::Resolving(_, Goal::Download(resource)), Self::Resolution) => {
        (Phase::Fetching(resource), Some(Command::Fetch(resource)))
      }
      (Phase::Fetching(_), Self::Block(port, answer)) => {
        (Phase::Answer(answer), Some(Command::Acknowledge(port)))
      }
      (
        _,
        Self::Unrelated | Self::Offer(_) | Self::Lease | Self::Resolution | Self::Block(..),
      ) => (phase, None),
    };

    Ok(SingleTransition {
      state: Ok(next),
      effect,
    })
  }

  fn offer(attempt: Attempt, address: [u8; 4]) -> Result<Turn, Never> {
    let (state, effect) = match (attempt, address) {
      (Attempt::Replace | Attempt::Stall, _) => {
        (Ok(Phase::Answer(Response::Value(address))), None)
      }
      (Attempt::Fetch(port, resource), CLIENT) => (
        Ok(Phase::Leasing(port, Goal::Download(resource))),
        Some(Command::Lease(port)),
      ),
      (Attempt::Reconnect(port), CLIENT) => (
        Ok(Phase::Leasing(port, Goal::Reconnect)),
        Some(Command::Lease(port)),
      ),
      (Attempt::Fetch(..) | Attempt::Reconnect(_), _) => (Err(Error::Socket), None),
    };

    Ok(SingleTransition { state, effect })
  }
}

impl Datagram<'_> {
  pub(super) fn apply(self, phase: Phase) -> Result<Turn, Never> {
    Reply::handle(Ok(phase), self.decode(phase))
  }

  fn decode(self, phase: Phase) -> Result<Reply, Error> {
    match (phase, self.address, self.port) {
      (Phase::Waiting(attempt), GATEWAY, 67) => self.offer(attempt),
      (Phase::Leasing(port, _), GATEWAY, 67) => self.lease(port),
      (Phase::Resolving(port, _), _, _) => self.resolution(port),
      (Phase::Fetching(resource), resolver::SERVER, _) => self.block(resource),
      (Phase::Waiting(_) | Phase::Leasing(..) | Phase::Fetching(_) | Phase::Answer(_), _, _) => {
        Ok(Reply::Unrelated)
      }
    }
  }

  fn offer(self, attempt: Attempt) -> Result<Reply, Error> {
    let Ok(transaction) = attempt.transaction();
    let offer = dhcp::offer(self.bytes, transaction)?;

    Ok(match offer {
      Some(address) => Reply::Offer(address),
      None => Reply::Unrelated,
    })
  }

  fn lease(self, port: u16) -> Result<Reply, Error> {
    let leased = dhcp::acknowledge(self.bytes, u32::from(port).to_be_bytes())?;

    Ok(match leased {
      Some(CLIENT) => Reply::Lease,
      Some(_) | None => Reply::Unrelated,
    })
  }

  fn resolution(self, port: u16) -> Result<Reply, Error> {
    use console_core_networking::wire::{InternetAddress, InternetEndpoint};
    let Ok(address) = InternetAddress::v4(self.address);
    let Ok(source) = InternetEndpoint::new(address, self.port);
    let resolved = resolver::resolve(port, source, self.bytes)?;

    Ok(match resolved {
      Some(resolver::SERVER) => Reply::Resolution,
      Some(_) | None => Reply::Unrelated,
    })
  }

  fn block(self, resource: Resource) -> Result<Reply, Error> {
    let body = match (self.port, self.bytes) {
      (53, _) => return Ok(Reply::Unrelated),
      (1.., [0, 3, 0, 1, body @ ..]) => body,
      (0, _) | (1.., _) => return Err(Error::Frame),
    };
    let answer = resource.decode(body)?;

    Ok(Reply::Block(self.port, answer))
  }
}

impl Resource {
  fn decode(self, body: &[u8]) -> Result<Response, Error> {
    match self {
      Self::Token => body
        .try_into()
        .map(Response::Value)
        .map_err(|_| Error::Frame),
      Self::First | Self::Last => body
        .try_into()
        .map(Response::Part)
        .map_err(|_| Error::Frame),
    }
  }
}

pub(super) trait Socket {
  fn receive(&mut self) -> Result<Option<Datagram<'_>>, Error>;

  fn send(&mut self, command: Command) -> Result<(), Error>;
}

#[must_use = "run the effect on a socket to complete the protocol turn"]
fn submit<Provider: Socket>(turn: Turn) -> impl Effect<Phase, Error, Provider> {
  move |socket: &mut Provider| {
    let phase = turn.state?;

    match turn.effect {
      Some(command) => socket.send(command)?,
      None => {}
    }

    Ok(phase)
  }
}

#[must_use = "run the effect on a socket to complete the protocol turn"]
pub(super) fn poll<Provider: Socket>(
  attempt: Attempt,
  phase: Option<Phase>,
) -> impl Effect<Phase, Error, Provider> {
  move |socket: &mut Provider| match phase {
    None => {
      let Ok(start) = Reply::initialize(&attempt, None);
      submit(start).run(socket)
    }
    Some(done @ Phase::Answer(_)) => Ok(done),
    Some(active) => advance(active, socket),
  }
}

fn advance(active: Phase, socket: &mut impl Socket) -> Result<Phase, Error> {
  let incoming = socket.receive()?;
  let packet = match incoming {
    Some(packet) => packet,
    None => return Ok(active),
  };
  let Ok(turn) = packet.apply(active);
  submit(turn).run(socket)
}
