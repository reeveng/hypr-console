//! One outstanding operation per socket. Delivery owns its event until the
//! destination accepts it, including while a bounded mailbox is full.

use super::{
  Change, Delivery, Destination, Message, REPLY_DEADLINE, Received, Reconnect, Round, deliver,
  disconnected, retired,
};
use console_core_bounded_reads::{Line, LineEnding, LinePart};
use console_core_effect::portable::Effect;
use console_core_effect::{Step, iterate_effect};
use console_core_iteration::Endless;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_linux_interprocess_communication::unix_stream::receive_line;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Reader {
  Delivering,
  Reading,
  Closing,
  Done(Round),
}

enum Reply {
  Delivered(Delivery),
  Read(Frame),
  Cancelled,
  Closed(Round),
}

enum Frame {
  Published(Change),
  Ignored,
  Lost,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
  Deliver(Received),
  Read,
  Disconnect,
  Retire,
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Deliver(_) => &[
        Service::Events,
        Service::Clock,
        Service::Scheduler,
        Service::Channels,
      ],
      Self::Read => &[
        Service::Events,
        Service::Clock,
        Service::Network,
        Service::Scheduler,
        Service::Channels,
      ],
      Self::Disconnect | Self::Retire => &[Service::Events, Service::Network],
    })
  }
}

type Turn = SingleTransition<Reader, Action>;

#[doc = "Owner = The reconnect worker owns the socket, frame buffer and pending event."]
#[doc = "Lifetime = 1 established connection until loss, cancellation or destination closure"]
#[doc = "Cost = 1 bounded frame or delivery per turn with no queue of pending events"]
#[doc = "Failure = An incomplete or unreadable frame disconnects the writer."]
#[doc = "Recovery = The reconnect policy starts a fresh reader and announces it before replay."]
#[doc = "Late events = Synchronous replies belong to one socket and only advance its pending phase."]
#[doc = "Authorize Initialize by reconnect worker -> Deliver"]
#[doc = "Authorize Delivered by event destination -> Read, Retire"]
#[doc = "Authorize Read by socket reader -> Deliver, Read, Disconnect"]
#[doc = "Authorize Cancelled by subscription owner -> Retire"]
#[doc = "Authorize Closed by connection owner -> none"]
impl SingleEffectMachine for Reader {
  type Input = ();
  type State = Self;
  type Request = Reply;
  type Effect = Action;

  fn initialize((): &(), previous: Option<Self>) -> Result<Turn, Never> {
    Ok(match previous {
      None => Turn {
        state: Self::Delivering,
        effect: Some(Action::Deliver(Received::Connected)),
      },
      Some(state) => Turn {
        state,
        effect: None,
      },
    })
  }

  fn handle(state: Self, reply: Reply) -> Result<Turn, Never> {
    let (next, effect) = match (state, reply) {
      (Self::Reading, Reply::Read(frame)) => return frame.advance(),
      (Self::Delivering, Reply::Delivered(Delivery::Sent)) => (Self::Reading, Some(Action::Read)),
      (Self::Delivering, Reply::Delivered(Delivery::Closed))
      | (Self::Reading | Self::Delivering, Reply::Cancelled) => {
        (Self::Closing, Some(Action::Retire))
      }
      (Self::Closing, Reply::Closed(outcome)) => (Self::Done(outcome), None),
      _ => (state, None),
    };
    Ok(Turn {
      state: next,
      effect,
    })
  }
}

impl Frame {
  fn advance(self) -> Result<Turn, Never> {
    let (state, action) = match self {
      Self::Published(change) => (Reader::Delivering, Action::Deliver(Received::Event(change))),
      Self::Ignored => (Reader::Reading, Action::Read),
      Self::Lost => (Reader::Closing, Action::Disconnect),
    };
    Ok(Turn {
      state,
      effect: Some(action),
    })
  }

  fn decode(bytes: &[u8]) -> Result<Self, Never> {
    let line = match std::str::from_utf8(bytes) {
      Ok(line) => match line.strip_suffix('\r') {
        Some(stripped) => stripped,
        None => line,
      },
      Err(fault) => {
        console_core_logging::debug!("console-events: decoding a reply from the pool: {fault}");
        return Ok(Self::Lost);
      }
    };
    Self::message(line)
  }

  fn message(line: &str) -> Result<Self, Never> {
    let Ok(message) = console_device_events_wire::decoded(line);

    Ok(match message {
      Some(Message::Publish(change)) => Self::Published(change),
      Some(Message::Subscribe(_) | Message::Unsubscribe(_)) | None => Self::Ignored,
    })
  }
}

struct Session<'a> {
  input: BufReader<UnixStream>,
  frame: Line,
  desired: &'a Reconnect,
  destination: &'a Destination,
  stopped: &'a Receiver<()>,
}

impl Session<'_> {
  fn perform(&mut self, action: Action) -> Result<Reply, Never> {
    match action {
      Action::Disconnect => disconnected(self.desired).map(Reply::Closed),
      Action::Retire => retired(self.desired).map(Reply::Closed),
      Action::Read => self.unless_stopped(Self::read),
      Action::Deliver(event) => self.unless_stopped(|session| {
        deliver(session.desired, session.destination, session.stopped, event)
          .map(Reply::Delivered)
      }),
    }
  }

  fn unless_stopped(
    &mut self,
    work: impl FnOnce(&mut Self) -> Result<Reply, Never>,
  ) -> Result<Reply, Never> {
    match self.stopped.try_recv() {
      Ok(()) | Err(TryRecvError::Disconnected) => Ok(Reply::Cancelled),
      Err(TryRecvError::Empty) => work(self),
    }
  }

  fn read(&mut self) -> Result<Reply, Never> {
    match receive_line(&mut self.frame, None, REPLY_DEADLINE).run(&mut self.input) {
      Ok(LinePart::Complete) => {}
      Ok(LinePart::End | LinePart::Partial) => return Ok(Reply::Read(Frame::Lost)),
      Err(fault) => {
        console_core_logging::debug!("console-events: reading from the pool: {fault}");
        return Ok(Reply::Read(Frame::Lost));
      }
    }

    let Ok(bytes) = self.frame.bytes();
    Frame::decode(bytes).map(Reply::Read)
  }
}

pub(super) fn read_events(
  reading: UnixStream,
  desired: &Reconnect,
  destination: &Destination,
  stopped: &Receiver<()>,
) -> Result<Round, Never> {
  let Ok(frame) = Line::new(
    console_device_events_wire::REPLY_BYTES,
    LineEnding::Required,
  );
  let mut session = Session {
    input: BufReader::new(reading),
    frame,
    desired,
    destination,
    stopped,
  };
  let Ok(first) = Reader::initialize(&(), None);
  let ended = iterate_effect(first, advance).run(&mut session);

  match ended {
    Ok(Reader::Done(round)) => Ok(round),
    Ok(Reader::Closing | Reader::Delivering | Reader::Reading) => disconnected(desired),
    Err(fault) => {
      console_core_logging::debug!("console-events: subscription reader stopped: {fault}");
      disconnected(desired)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn advance<'a>(turn: Turn) -> impl Effect<Step<Turn, Reader>, Endless, Session<'a>> {
  move |session: &mut Session<'a>| {
    let work = Reader::resume(turn, 32, |action| {
      move |reader: &mut Session<'a>| reader.perform(action)
    });

    Ok(match work.run(session) {
      Err(pending) => Step::Again(pending),
      Ok(state) => Step::Halt(state),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_program_contract::EventGroup;

  #[derive(Debug)]
  struct MissingEvent;

  #[must_use = "this effect does nothing until it is run"]
  fn destination_closes(action: Action) -> impl Effect<Reply, Never, Vec<Action>> {
    move |trace: &mut Vec<Action>| {
      let reply = match action {
        Action::Deliver(Received::Connected) => Reply::Delivered(Delivery::Sent),
        Action::Deliver(Received::Event(_)) => Reply::Delivered(Delivery::Closed),
        Action::Read => {
          let Ok(frame) = Frame::decode(b"publish wifi joined\r");
          Reply::Read(frame)
        }
        Action::Retire => Reply::Closed(Round::Finished),
        Action::Disconnect => Reply::Closed(Round::Another),
      };
      trace.push(action);
      Ok(reply)
    }
  }

  #[test]
  fn a_suspended_delivery_is_not_read_ahead_or_replayed() -> Result<(), MissingEvent> {
    let published = Change {
      event_group: EventGroup::Wifi,
      text: String::from("joined"),
    };
    let mut actions = Vec::new();
    let pending = match Reader::program((), None, 2, destination_closes).run(&mut actions) {
      Err(turn) => turn,
      Ok(_) => return Err(MissingEvent),
    };
    assert_eq!(
      actions,
      [Action::Deliver(Received::Connected), Action::Read]
    );
    assert_eq!(pending.state, Reader::Delivering);
    let ended = Reader::resume(pending, 2, destination_closes).run(&mut actions);
    assert_eq!(ended, Ok(Reader::Done(Round::Finished)));
    assert_eq!(
      actions,
      [
        Action::Deliver(Received::Connected),
        Action::Read,
        Action::Deliver(Received::Event(published)),
        Action::Retire,
      ]
    );
    Ok(())
  }

  #[test]
  fn ignored_frames_continue_but_connection_loss_disconnects_once() {
    let mut state = Reader::Reading;
    assert_eq!(
      state.observe(Reply::Read(Frame::Ignored)),
      Ok(Some(Action::Read))
    );
    assert_eq!(
      state.observe(Reply::Read(Frame::Lost)),
      Ok(Some(Action::Disconnect))
    );
    assert_eq!(state.observe(Reply::Read(Frame::Lost)), Ok(None));
    assert_eq!(state.observe(Reply::Closed(Round::Another)), Ok(None));
    assert_eq!(state, Reader::Done(Round::Another));
  }

  #[test]
  fn cancellation_in_either_phase_prevents_another_read() {
    for mut state in [Reader::Delivering, Reader::Reading] {
      assert_eq!(state.observe(Reply::Cancelled), Ok(Some(Action::Retire)));
      assert_eq!(state.observe(Reply::Read(Frame::Ignored)), Ok(None));
      assert_eq!(state.observe(Reply::Closed(Round::Finished)), Ok(None));
      assert_eq!(state.observe(Reply::Delivered(Delivery::Sent)), Ok(None));
      assert_eq!(state.observe(Reply::Cancelled), Ok(None));
      assert_eq!(state, Reader::Done(Round::Finished));
    }
  }
}
