//! Bounded messages with a pollable wakeup in each direction. The compositor
//! never waits for a property reply from an X client holding a server grab.

use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

pub(super) struct Channel<Out, In> {
  pub wake: UnixStream,
  send: SyncSender<Out>,
  receive: Receiver<In>,
}

pub(super) fn pair<A, B>() -> io::Result<(Channel<A, B>, Channel<B, A>)> {
  let (left, right) = UnixStream::pair()?;
  left.set_nonblocking(true)?;
  right.set_nonblocking(true)?;
  let (to_left, from_right) = mpsc::sync_channel(1024);
  let (to_right, from_left) = mpsc::sync_channel(1024);
  Ok((
    Channel {
      wake: left,
      send: to_right,
      receive: from_right,
    },
    Channel {
      wake: right,
      send: to_left,
      receive: from_left,
    },
  ))
}

impl<Out, In> Channel<Out, In> {
  pub fn post(&self, message: Out) -> io::Result<()> {
    self
      .send
      .try_send(message)
      .map_err(|_| io::Error::other("X11 bridge unavailable or overloaded"))?;

    match classify_io(console_operating_system_descriptors::write_available(
      &self.wake,
      &[1],
    )) {
      Ok(_) => Ok(()),
      Err((IoCondition::WouldBlock, _wouldblock)) => Ok(()),
      Err((_condition, fault)) => Err(io::Error::from(fault)),
    }
  }

  pub fn drain(&self) -> io::Result<Vec<In>> {
    match classify_io(console_operating_system_descriptors::read_available(
      &self.wake,
      &mut [0; 1024],
    )) {
      Ok(0) => return Err(io::Error::from(io::ErrorKind::BrokenPipe)),
      Ok(_) => {}
      Err((IoCondition::WouldBlock, _wouldblock)) => return Ok(Vec::new()),
      Err((_condition, fault)) => return Err(io::Error::from(fault)),
    }

    let messages = self.drain_messages()?;

    Ok(messages)
  }

  fn drain_messages(&self) -> io::Result<Vec<In>> {
    let mut messages = Vec::new();

    for _ in 0..1024 {
      match self.receive.try_recv() {
        Ok(message) => messages.push(message),
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => {
          return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
      }
    }

    Ok(messages)
  }
}
