//! Packets exchanged with QEMU's restricted user-mode gateway over an
//! isolated socket pair, independent of the guest's packet encoder.
use super::{Error, NonZeroU64, Question, discover, gateway};
use crate::{Host, Link, Observation, ServiceError, Wait, WakeSignals, frames::Frames};
use console_core_effect::{Cause, portable::Effect};
use console_core_networking::time::Instant;
use core::cell::Cell;

const ROUTE_REQUEST: [u8; 60] = [
  0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x08, 0x06, 0x00, 0x01,
  0x08, 0x00, 0x06, 0x04, 0x00, 0x01, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x0a, 0x00, 0x02, 0x0f,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const ROUTE_REPLY: [u8; 64] = [
  0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x52, 0x55, 0x0a, 0x00, 0x02, 0x02, 0x08, 0x06, 0x00, 0x01,
  0x08, 0x00, 0x06, 0x04, 0x00, 0x02, 0x52, 0x55, 0x0a, 0x00, 0x02, 0x02, 0x0a, 0x00, 0x02, 0x02,
  0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x0a, 0x00, 0x02, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const DOCUMENT_REQUEST: [u8; 60] = [
  0x52, 0x55, 0x0a, 0x00, 0x02, 0x02, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x08, 0x00, 0x45, 0x00,
  0x00, 0x2e, 0x00, 0x00, 0x40, 0x00, 0x40, 0x01, 0x22, 0xbf, 0x0a, 0x00, 0x02, 0x0f, 0x0a, 0x00,
  0x02, 0x02, 0x08, 0x00, 0x55, 0x3c, 0x43, 0x4f, 0x00, 0x01, 0x43, 0x4f, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x01, 0x45, 0x58, 0x41, 0x4d, 0x50, 0x4c, 0x45, 0x31,
];
const DOCUMENT_REPLY: [u8; 60] = [
  0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x52, 0x55, 0x0a, 0x00, 0x02, 0x02, 0x08, 0x00, 0x45, 0x00,
  0x00, 0x2e, 0x00, 0x00, 0x40, 0x00, 0xff, 0x01, 0x63, 0xbe, 0x0a, 0x00, 0x02, 0x02, 0x0a, 0x00,
  0x02, 0x0f, 0x00, 0x00, 0x5d, 0x3c, 0x43, 0x4f, 0x00, 0x01, 0x43, 0x4f, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x01, 0x45, 0x58, 0x41, 0x4d, 0x50, 0x4c, 0x45, 0x31,
];

#[test]
fn the_only_route_is_the_pinned_gateway() -> Result<(), Error> {
  let mut sent = [0; 60];
  discover(&mut sent)?;
  assert_eq!(sent, ROUTE_REQUEST);
  gateway(&ROUTE_REPLY)?;
  assert_eq!(gateway(&ROUTE_REQUEST), Err(Error::Frame));

  for offset in [0, 6, 12, 21, 22, 28, 32, 38] {
    let mut broken = ROUTE_REPLY;
    let at = broken.get_mut(offset).ok_or(Error::Frame)?;
    *at ^= 1;
    assert_eq!(gateway(&broken), Err(Error::Frame));
  }

  Ok(())
}

#[test]
fn the_echo_checks_every_document_byte_and_the_full_request_number() -> Result<(), Error> {
  let Ok(question) = Question::new(*b"EXAMPLE1", NonZeroU64::MIN);
  let mut sent = [0; 60];
  question.write(&mut sent)?;
  assert_eq!(sent, DOCUMENT_REQUEST);
  assert_eq!(question.read(&DOCUMENT_REPLY), Ok(*b"EXAMPLE1"));
  assert_eq!(question.read(&DOCUMENT_REQUEST), Err(Error::Frame));
  let reused_sequence = NonZeroU64::new(0x1_0001).ok_or(Error::Frame)?;
  let Ok(fresh) = Question::new(*b"EXAMPLE1", reused_sequence);
  assert_eq!(fresh.read(&DOCUMENT_REPLY), Err(Error::Frame));

  for offset in 0..8 {
    let mut changed = *b"EXAMPLE1";
    let at = changed.get_mut(offset).ok_or(Error::Frame)?;
    *at ^= 1;
    let Ok(other) = Question::new(changed, NonZeroU64::MIN);
    assert_eq!(other.read(&DOCUMENT_REPLY), Err(Error::Frame));
  }

  Ok(())
}

#[test]
fn incomplete_or_corrupt_frames_never_confirm_delivery() -> Result<(), Error> {
  let Ok(question) = Question::new(*b"EXAMPLE1", NonZeroU64::MIN);

  for (offset, _) in DOCUMENT_REPLY.iter().enumerate() {
    let short = DOCUMENT_REPLY.get(..offset).ok_or(Error::Frame)?;
    assert_eq!(question.read(short), Err(Error::Frame));
    let mut broken = DOCUMENT_REPLY;
    let at = broken.get_mut(offset).ok_or(Error::Frame)?;
    *at ^= 1;
    assert_eq!(question.read(&broken), Err(Error::Frame));
  }

  Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
  Waiting,
  Drained,
  Closed,
}

#[derive(Clone, Copy)]
enum Run {
  Complete,
  Interrupted,
  FailedReset,
}

struct TestLink<'a> {
  run: Run,
  event: &'a Cell<Event>,
  frames: Frames,
}

struct Adapter<'a>(Option<TestLink<'a>>);

impl<'a> Host for Adapter<'a> {
  type Error = Error;
  type Link = TestLink<'a>;

  fn open_device(&mut self) -> Result<Self::Link, Error> {
    self.0.take().ok_or(Error::Socket)
  }

  fn close_device(link: Self::Link) -> Result<(), Error> {
    let before = link.event.replace(Event::Closed);

    match link.run {
      Run::Interrupted => assert_eq!(before, Event::Waiting),
      Run::Complete | Run::FailedReset => assert_eq!(before, Event::Drained),
    }

    match link.run {
      Run::FailedReset => Err(Error::Socket),
      Run::Interrupted | Run::Complete => Ok(()),
    }
  }
}

impl Link for TestLink<'_> {
  type Frames = Frames;
  type Error = Error;

  fn frames(&mut self) -> &mut Frames {
    &mut self.frames
  }

  fn wait(&mut self, _: &WakeSignals, _: Wait) -> Result<Observation, Error> {
    let submission = self.frames.submit().map_err(|_| Error::Frame)?;
    let (ticket, outgoing) = submission.ok_or(Error::Frame)?;
    let incoming: &[u8] = match <[u8; 60]>::try_from(outgoing) {
      Ok(ROUTE_REQUEST) => &ROUTE_REPLY,
      Ok(DOCUMENT_REQUEST) => match self.run {
        Run::Interrupted => return Ok(Observation::Shutdown),
        Run::Complete | Run::FailedReset => &DOCUMENT_REPLY,
      },
      Ok(_) => return Err(Error::Frame),
      Err(_bad_length) => return Err(Error::Frame),
    };
    self.frames.complete(ticket).map_err(|_| Error::Frame)?;
    self.frames.deliver(incoming).map_err(|_| Error::Frame)?;
    Ok(Observation::Ready(Instant::ZERO))
  }

  fn drain(&mut self) -> Result<(), Error> {
    assert_eq!(self.event.replace(Event::Drained), Event::Waiting);
    Ok(())
  }
}

#[test]
fn only_a_drained_and_retired_exchange_can_publish_the_document()
-> Result<(), super::Fault<Error>> {
  for run in [Run::Interrupted, Run::FailedReset, Run::Complete] {
    let event = Cell::new(Event::Waiting);
    let Ok(frames) = Frames::new(1);
    let mut adapter = Adapter(Some(TestLink {
      run,
      event: &event,
      frames,
    }));
    let result = super::echo(*b"EXAMPLE1", NonZeroU64::MIN).run(&mut adapter);
    assert_eq!(event.get(), Event::Closed);

    match run {
      Run::Interrupted => assert!(matches!(result, Err(Cause::Interrupt))),
      Run::FailedReset => assert!(matches!(
        result,
        Err(Cause::Fail(ServiceError::Host(Error::Socket)))
      )),
      Run::Complete => {
        let delivered = result?;
        assert_eq!(delivered, *b"EXAMPLE1");
      }
    }
  }

  Ok(())
}
