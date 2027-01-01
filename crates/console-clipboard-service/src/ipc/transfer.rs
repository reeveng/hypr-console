use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::io::{self, IoSlice};
use std::os::unix::net::{UnixListener, UnixStream};

use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system::run_shared;
use console_operating_system::unix_stream::{self, Listeners, Mode};
use console_operating_system_descriptors::Conditions;

use super::{MAX_PNG_REQUEST, MAX_REQUEST, PNG_TIME, Reply, Request, TIMEOUT, decode_request};

pub(crate) struct Peer {
  stream: UnixStream,
  state: State,
}

enum State {
  Reading {
    accepted: Instant,
    deadline: Instant,
    bytes: Vec<u8>,
  },
  Handling,
  Writing {
    deadline: Instant,
    bytes: Bytes,
    offset: u64,
  },
  Finished,
  Oversized,
}

enum Update<'a> {
  Read { part: &'a [u8], room: u64 },
  End,
  Prepared { bytes: Bytes, deadline: Instant },
  Written(u64),
}

enum Effect {
  Answer(Bytes),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clipboard])
  }
}

struct Transfer<'a>(std::marker::PhantomData<&'a [u8]>);

type Turn = SingleTransition<State, Effect>;

#[doc = "Owner = clipboard client connection"]
#[doc = "Lifetime = 1 request through response deadline"]
#[doc = "Cost = 1 bounded read or write per event"]
#[doc = "Failure = Stop on a failed connection"]
#[doc = "Recovery = Open a fresh transfer"]
#[doc = "Late events = Accept prepared data only during handling"]
#[doc = "Authorize Initialize by connection owner -> none"]
#[doc = "Authorize End by request reader -> Answer"]
#[doc = "Authorize Prepared by clipboard handler -> none"]
#[doc = "Authorize Read by socket driver -> none"]
#[doc = "Authorize Written by socket driver -> none"]
impl<'a> SingleEffectMachine for Transfer<'a> {
  type Input = (Instant, Instant);
  type State = State;
  type Request = Update<'a>;
  type Effect = Effect;

  fn initialize(
    &(accepted, deadline): &Self::Input,
    _previous: Option<State>,
  ) -> Result<Turn, Never> {
    Ok(Turn {
      state: State::Reading {
        accepted,
        deadline,
        bytes: Vec::new(),
      },
      effect: None,
    })
  }

  fn handle(state: State, update: Update<'a>) -> Result<Turn, Never> {
    let next = match (state, update) {
      (
        State::Reading {
          accepted,
          deadline,
          bytes,
        },
        Update::Read { part, room },
      ) => {
        let Ok(next) = received(accepted, deadline, bytes, part, room);

        next
      }
      (State::Reading { bytes, .. }, Update::End) => {
        return Ok(Turn {
          state: State::Handling,
          effect: Some(Effect::Answer(Bytes::from(bytes))),
        });
      }
      (State::Handling, Update::Prepared { bytes, deadline }) => State::Writing {
        deadline,
        bytes,
        offset: 0,
      },
      (
        State::Writing {
          deadline,
          bytes,
          offset,
        },
        Update::Written(written),
      ) => {
        let advanced = offset.within_limits_add(written);
        let Ok(next) = written_state(bytes, deadline, advanced);
        next
      }
      (previous, _) => previous,
    };

    Ok(Turn {
      state: next,
      effect: None,
    })
  }
}

fn written_state(bytes: Bytes, deadline: Instant, offset: u64) -> Result<State, Never> {
  let Ok(length) = fixed_index(bytes.len());
  Ok(match offset.cmp(&length) {
    Ordering::Greater | Ordering::Equal => State::Finished,
    Ordering::Less => State::Writing {
      deadline,
      bytes,
      offset,
    },
  })
}

fn limits(
  first: Option<&u8>,
  accepted: Instant,
  deadline: Instant,
) -> Result<(u32, Instant), Never> {
  Ok(match first {
    Some(0x89) => (
      MAX_PNG_REQUEST,
      match accepted.checked_add(PNG_TIME) {
        Some(png_deadline) => png_deadline,
        None => deadline,
      },
    ),
    Some(_) | None => (MAX_REQUEST, deadline),
  })
}

fn received(
  accepted: Instant,
  deadline: Instant,
  mut bytes: Vec<u8>,
  part: &[u8],
  room: u64,
) -> Result<State, Never> {
  let Ok((maximum, expires)) = limits(bytes.first().or_else(|| part.first()), accepted, deadline);
  let Ok(used) = fixed_index(bytes.len());
  let Ok(incoming) = fixed_index(part.len());

  Ok(
    match (matches!(
      (
        incoming <= room,
        used.within_limits_add(incoming) <= u64::from(maximum)
      ),
      (true, true)
    ))
    .then_some(part)
    {
      Some(accepted_part) => {
        bytes.extend_from_slice(accepted_part);

        State::Reading {
          accepted,
          deadline: expires,
          bytes,
        }
      }
      None => State::Oversized,
    },
  )
}

impl Peer {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn accept<Dependency: Listeners>(
    listener: &UnixListener,
    now: Instant,
  ) -> impl super::Effect<Self, io::Error, Dependency> {
    move |sockets: &mut Dependency| {
      let (stream, _peer) = super::Effect::run(unix_stream::accept(listener), sockets)?;
      run_shared(unix_stream::stream_mode(Mode::Nonblocking), &stream)?;
      let deadline = now.checked_add(TIMEOUT).ok_or(io::ErrorKind::TimedOut)?;
      let Ok(turn) = Transfer::initialize(&(now, deadline), None);

      Ok(Self {
        stream,
        state: turn.state,
      })
    }
  }

  pub(crate) fn expires(&self) -> Result<Option<Instant>, Never> {
    Ok(match self.state {
      State::Reading { deadline, .. } | State::Writing { deadline, .. } => Some(deadline),
      State::Handling | State::Finished | State::Oversized => None,
    })
  }

  pub(crate) fn socket(&self) -> Result<(&UnixStream, Conditions), Never> {
    let interest = match self.state {
      State::Reading { .. } => Conditions::READABLE,
      State::Writing { .. } => Conditions::WRITABLE,
      State::Handling | State::Finished | State::Oversized => Conditions::EMPTY,
    };

    Ok((&self.stream, interest))
  }

  pub(crate) fn request_bytes(&self) -> Result<u64, Never> {
    Ok(match &self.state {
      State::Reading { bytes, .. } => {
        let Ok(used) = fixed_index(bytes.len());

        used
      }
      State::Handling | State::Writing { .. } | State::Finished | State::Oversized => 0,
    })
  }

  pub(crate) fn ready<Context>(
    mut self,
    room: u64,
    now: Instant,
    context: &mut Context,
    answer: impl FnOnce(&mut Context, Request) -> Result<Reply, Never>,
  ) -> io::Result<Option<Self>> {
    let mut chunk = [0_u8; 64 * 1024];
    let observed = self.observe(&mut chunk, room)?;

    let update = match observed {
      Some(update) => update,
      None => return self.pending(),
    };
    let Ok(turn) = Transfer::handle(self.state, update);
    self.state = turn.state;

    match turn.effect {
      Some(Effect::Answer(bytes)) => self.respond(bytes, now, context, answer),
      None => self.pending(),
    }
  }

  fn observe<'a>(&self, chunk: &'a mut [u8], room: u64) -> io::Result<Option<Update<'a>>> {
    match &self.state {
      State::Reading { .. } => read(&self.stream, chunk, room),
      State::Writing { bytes, offset, .. } => write(&self.stream, bytes, *offset),
      State::Handling | State::Finished | State::Oversized => Ok(None),
    }
  }

  fn respond<Context>(
    mut self,
    bytes: Bytes,
    now: Instant,
    context: &mut Context,
    answer: impl FnOnce(&mut Context, Request) -> Result<Reply, Never>,
  ) -> io::Result<Option<Self>> {
    let request = decode_request(bytes)?;
    let Ok(reply) = answer(context, request);
    let encoded = serde_json::to_vec(&reply)?;
    let deadline = now.checked_add(TIMEOUT).ok_or(io::ErrorKind::TimedOut)?;
    let response = Update::Prepared {
      bytes: Bytes::from(encoded),
      deadline,
    };
    let Ok(prepared) = Transfer::handle(self.state, response);
    self.state = prepared.state;
    self.pending()
  }

  fn pending(self) -> io::Result<Option<Self>> {
    match self.state {
      State::Reading { .. } | State::Writing { .. } => Ok(Some(self)),
      State::Handling | State::Finished => Ok(None),
      State::Oversized => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "clipboard request exceeds its byte limit",
      )),
    }
  }
}

fn read<'a>(
  stream: &UnixStream,
  chunk: &'a mut [u8],
  room: u64,
) -> io::Result<Option<Update<'a>>> {
  match run_shared(unix_stream::read_available(chunk), stream) {
    Ok([]) => Ok(Some(Update::End)),
    Ok(part) => Ok(Some(Update::Read { part, room })),
    Err(fault) => pending(fault),
  }
}

fn write(stream: &UnixStream, bytes: &[u8], offset: u64) -> io::Result<Option<Update<'static>>> {
  let Ok(position) = index(offset);
  let remaining = bytes.get(position..).ok_or(io::ErrorKind::InvalidData)?;

  let batch = [IoSlice::new(remaining)];

  match run_shared(unix_stream::write_vectored_available(&batch), stream) {
    Ok(0) => Err(io::Error::from(io::ErrorKind::WriteZero)),
    Ok(sent) => Ok(Some(Update::Written(sent))),
    Err(fault) => pending(fault),
  }
}

fn pending<'a>(fault: io::Error) -> io::Result<Option<Update<'a>>> {
  match (!matches!(
    fault.kind(),
    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
  ))
  .then_some(fault)
  {
    Some(failure) => Err(failure),
    None => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_answer_effect_waits_for_eof_and_partial_writes_keep_the_reply() {
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::run(
      console_core_time::monotonic_time(),
    );
    let Ok(opened) = Transfer::initialize(&(now, now), None);
    let Ok(fragment) = Transfer::handle(
      opened.state,
      Update::Read {
        part: b"a",
        room: 2,
      },
    );
    assert!(fragment.effect.is_none());
    let Ok(received) = Transfer::handle(
      fragment.state,
      Update::Read {
        part: b"b",
        room: 1,
      },
    );
    assert!(received.effect.is_none());

    let Ok(ended) = Transfer::handle(received.state, Update::End);
    assert!(matches!(ended.effect, Some(Effect::Answer(bytes)) if bytes.as_ref() == b"ab"));
    let Ok(prepared) = Transfer::handle(
      ended.state,
      Update::Prepared {
        bytes: Bytes::from(b"done".to_vec()),
        deadline: now,
      },
    );
    let Ok(partial) = Transfer::handle(prepared.state, Update::Written(1));
    assert!(matches!(partial.state, State::Writing { offset: 1, .. }));
    let Ok(complete) = Transfer::handle(partial.state, Update::Written(3));
    assert!(matches!(complete.state, State::Finished));
  }

  #[test]
  fn a_peer_cannot_append_past_the_shared_request_budget() {
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::run(
      console_core_time::monotonic_time(),
    );
    let Ok(opened) = Transfer::initialize(&(now, now), None);
    let Ok(refused) = Transfer::handle(
      opened.state,
      Update::Read {
        part: b"abc",
        room: 2,
      },
    );

    assert!(matches!(refused.state, State::Oversized));
    assert!(refused.effect.is_none());
  }
}
