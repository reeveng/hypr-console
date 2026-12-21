//! Wait for Wayland, a caller's file descriptors, or its next deadline.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};

use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index};
use rustix::event::{Nsecs, PollFd, PollFlags, Secs, Timespec, poll};

use crate::Effect;
use crate::client::backend::WaylandError;
use crate::client::{Connection, DispatchError, EventQueue};

#[derive(Debug)]
pub enum WaitError {
  Wayland(DispatchError),
  Poll(rustix::io::Errno),
  Closed,
}

impl From<WaitError> for io::Error {
  fn from(fault: WaitError) -> Self {
    match fault {
      WaitError::Wayland(DispatchError::Backend(WaylandError::Io(io))) => io,
      WaitError::Wayland(other) => Self::other(other),
      WaitError::Poll(errno) => Self::from(errno),
      WaitError::Closed => Self::new(
        io::ErrorKind::BrokenPipe,
        "the compositor closed the connection",
      ),
    }
  }
}

#[derive(Clone, Copy)]
pub enum Flushed {
  Sent,
  Pending,
}

enum SocketFault {
  Again,
  Closed(WaylandError),
}

impl From<WaylandError> for SocketFault {
  fn from(fault: WaylandError) -> Self {
    let nonblocking =
      matches!(&fault, WaylandError::Io(io) if io.kind() == io::ErrorKind::WouldBlock);

    match Equality::from(nonblocking) {
      Equality::Equal => Self::Again,
      Equality::Unequal => Self::Closed(fault),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn flush<'connection>() -> impl Effect<Flushed, DispatchError, &'connection Connection> {
  |connection: &mut &'connection Connection| send_pending(connection)
}

fn send_pending(connection: &Connection) -> Result<Flushed, DispatchError> {
  match connection.flush().map_err(SocketFault::from) {
    Ok(()) => Ok(Flushed::Sent),
    Err(SocketFault::Again) => Ok(Flushed::Pending),
    Err(SocketFault::Closed(fault)) => Err(DispatchError::Backend(fault)),
  }
}

pub struct EventDispatch<'session, State> {
  pub connection: &'session Connection,
  pub queue: &'session mut EventQueue<State>,
  pub state: &'session mut State,
}

#[must_use = "this effect does nothing until it is run"]
pub fn wait<'session, State>(
  also: &[BorrowedFd<'_>],
  until: Option<Duration>,
) -> impl Effect<(), WaitError, EventDispatch<'session, State>> {
  move |dispatch: &mut EventDispatch<'session, State>| {
    let _source = wait_with_source(also, until).run(dispatch)?;

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
#[doc = "Report the zero-based index in `also` if exactly one extra descriptor woke the poll alone. None also covers timeouts and dispatch without polling."]
pub fn wait_with_source<'session, State>(
  also: &[BorrowedFd<'_>],
  until: Option<Duration>,
) -> impl Effect<Option<u64>, WaitError, EventDispatch<'session, State>> {
  move |dispatch: &mut EventDispatch<'session, State>| {
    let activity = wait_with_activity(also, until).run(dispatch)?;
    let Ok(source) = activity.descriptor();
    Ok(source)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
  Host,
  Descriptor(u64),
  General,
}

impl Activity {
  pub(crate) const fn descriptor(self) -> Result<Option<u64>, Never> {
    Ok(match self {
      Self::Descriptor(index) => Some(index),
      Self::Host | Self::General => None,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn wait_with_activity<'session, State>(
  also: &[BorrowedFd<'_>],
  until: Option<Duration>,
) -> impl Effect<Activity, WaitError, EventDispatch<'session, State>> {
  move |dispatch: &mut EventDispatch<'session, State>| {
    wait_for_events(
      dispatch.connection,
      dispatch.queue,
      dispatch.state,
      also,
      until,
    )
  }
}

fn wait_for_events<State>(
  connection: &Connection,
  queue: &mut EventQueue<State>,
  state: &mut State,
  also: &[BorrowedFd<'_>],
  until: Option<Duration>,
) -> Result<Activity, WaitError> {
  let dispatched = queue
    .dispatch_pending(state)
    .map(|count| count.cmp(&0))
    .map_err(WaitError::Wayland)?;
  let flushed = send_pending(connection).map_err(WaitError::Wayland)?;

  match dispatched {
    Ordering::Equal => {}
    Ordering::Greater | Ordering::Less => return Ok(Activity::General),
  }

  let read = match connection.prepare_read() {
    Some(guard) => guard,
    None => {
      queue.dispatch_pending(state).map_err(WaitError::Wayland)?;
      return Ok(Activity::General);
    }
  };
  let interests = match flushed {
    Flushed::Sent => PollFlags::IN,
    Flushed::Pending => PollFlags::IN | PollFlags::OUT,
  };
  let display = PollFd::from_borrowed_fd(connection.as_fd(), interests);
  let deadline = until.map(|duration| {
    let Ok(timeout) = timeout(duration);
    timeout
  });
  let (ready, source) = poll_display(display, also, deadline.as_ref())?;

  match (
    bool::then_some(
      ready.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL),
      (),
    ),
    bool::then_some(ready.contains(PollFlags::IN), ()),
  ) {
    (Some(()), _) => return Err(WaitError::Closed),
    (None, Some(())) => match read.read().map_err(SocketFault::from) {
      Ok(_) => {}
      Err(SocketFault::Again) => return Ok(Activity::General),
      Err(SocketFault::Closed(fault)) => {
        return Err(WaitError::Wayland(DispatchError::Backend(fault)));
      }
    },
    (None, None) => drop(read),
  }

  match Membership::from(ready.contains(PollFlags::OUT)) {
    Membership::Included => {
      let _flush = send_pending(connection).map_err(WaitError::Wayland)?;
    }
    Membership::Excluded => {}
  }

  queue.dispatch_pending(state).map_err(WaitError::Wayland)?;
  Ok(source)
}

fn timeout(long: Duration) -> Result<Timespec, Never> {
  let Ok(seconds) = fitted::<u64, Secs>(long.as_secs());
  let Ok(nanoseconds) = fitted::<u32, Nsecs>(long.subsec_nanos());
  Ok(Timespec {
    tv_sec: seconds,
    tv_nsec: nanoseconds,
  })
}

fn poll_display<'a>(
  display: PollFd<'a>,
  also: &[BorrowedFd<'a>],
  deadline: Option<&Timespec>,
) -> Result<(PollFlags, Activity), WaitError> {
  let watch = |fd| PollFd::from_borrowed_fd(fd, PollFlags::IN);

  match also {
    [] => ready(&mut [display], deadline),
    [fd] => ready(&mut [display, watch(*fd)], deadline),
    extra => {
      let mut local: [_; 9] = core::array::from_fn(|_| display.clone());

      match local.get_mut(..=extra.len()) {
        Some(watched) => {
          for (slot, &fd) in watched.iter_mut().skip(1).zip(extra) {
            *slot = watch(fd);
          }

          ready(watched, deadline)
        }
        None => {
          let mut watched: Vec<_> = core::iter::once(display)
            .chain(extra.iter().copied().map(watch))
            .collect();

          ready(&mut watched, deadline)
        }
      }
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  allow(
    explicit057_no_unbounded_wait,
    reason = "an event-driven caller with no deadline sleeps until a descriptor wakes it"
  )
)]
fn ready(
  watched: &mut [PollFd<'_>],
  deadline: Option<&Timespec>,
) -> Result<(PollFlags, Activity), WaitError> {
  match poll(watched, deadline) {
    Ok(count) => {
      let host = watched
        .first()
        .map_or_else(PollFlags::empty, PollFd::revents);
      let source = match (count, Membership::from(host.is_empty())) {
        (1, Membership::Excluded) => Activity::Host,
        (1, Membership::Included) => {
          let Ok(sole) = watched
            .iter()
            .skip(1)
            .position(|fd| !fd.revents().is_empty())
            .map(fixed_index)
            .transpose();

          sole.map_or(Activity::General, Activity::Descriptor)
        }
        _ => Activity::General,
      };

      Ok((host, source))
    }
    Err(rustix::io::Errno::INTR) => Ok((PollFlags::empty(), Activity::General)),
    Err(fault) => Err(WaitError::Poll(fault)),
  }
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;
  use std::os::unix::net::UnixStream;

  #[test]
  fn a_single_wakeup_is_relative_to_the_extra_descriptors() -> io::Result<()> {
    let (host, mut host_sender) = UnixStream::pair()?;
    let (client, mut client_sender) = UnixStream::pair()?;
    let (control, mut control_sender) = UnixStream::pair()?;
    let observe = |extra: &[BorrowedFd<'_>]| -> io::Result<(PollFlags, Activity)> {
      let display = PollFd::from_borrowed_fd(host.as_fd(), PollFlags::IN);
      let result = poll_display(display, extra, Some(&Timespec::default()))?;
      Ok(result)
    };

    let extra = [client.as_fd(), control.as_fd()];
    let idle = observe(&extra)?;
    assert_eq!(idle, (PollFlags::empty(), Activity::General));
    client_sender.write_all(&[1])?;

    for count in [7, 8, 15] {
      let mut additional = vec![control.as_fd(); count.min(15)];
      additional.push(client.as_fd());
      let Ok(last) = fixed_index(count);
      let wake = observe(&additional)?;
      assert_eq!(wake, (PollFlags::empty(), Activity::Descriptor(last)));
    }

    let first = observe(&extra)?;
    assert_eq!(first, (PollFlags::empty(), Activity::Descriptor(0)));
    let second = observe(&[control.as_fd(), client.as_fd()])?;
    assert_eq!(second, (PollFlags::empty(), Activity::Descriptor(1)));
    control_sender.write_all(&[2])?;
    let both = observe(&extra)?;
    assert_eq!(both, (PollFlags::empty(), Activity::General));
    host_sender.write_all(&[3])?;
    let host_only = observe(&[])?;
    assert_eq!(host_only, (PollFlags::IN, Activity::Host));
    let mixed = observe(&[client.as_fd()])?;
    assert_eq!(mixed, (PollFlags::IN, Activity::General));

    Ok(())
  }
}
