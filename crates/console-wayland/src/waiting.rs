//! Wait for Wayland, a caller's file descriptors, or its next deadline.

use console_core_time::Duration;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};

use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};

use crate::Effect;
use crate::client::backend::WaylandError;
use crate::client::{Connection, DispatchError, EventQueue};

#[derive(Debug)]
pub enum WaitError {
  Wayland(DispatchError),
  Poll(io::Error),
  Closed,
}

impl From<WaitError> for io::Error {
  fn from(fault: WaitError) -> Self {
    match fault {
      WaitError::Wayland(DispatchError::Backend(WaylandError::Io(io))) => io,
      WaitError::Wayland(other) => Self::other(other),
      WaitError::Poll(fault_2) => fault_2,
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
    let pending = dispatch.dispatch_and_flush()?;

    match pending {
      Pending::Dispatched => Ok(Activity::General),
      Pending::Poll(flushed) => dispatch.poll(also, until, flushed),
    }
  }
}

enum Pending {
  Dispatched,
  Poll(Flushed),
}

enum DisplayRead {
  Dispatch,
  Retry,
}

impl<State> EventDispatch<'_, State> {
  fn dispatch_and_flush(&mut self) -> Result<Pending, WaitError> {
    let dispatched = self
      .queue
      .dispatch_pending(self.state)
      .map(|count| count.cmp(&0))
      .map_err(WaitError::Wayland)?;
    let flushed = send_pending(self.connection).map_err(WaitError::Wayland)?;

    Ok(match dispatched {
      Ordering::Equal => Pending::Poll(flushed),
      Ordering::Greater | Ordering::Less => Pending::Dispatched,
    })
  }

  fn poll(
    &mut self,
    also: &[BorrowedFd<'_>],
    until: Option<Duration>,
    flushed: Flushed,
  ) -> Result<Activity, WaitError> {
    let read = match self.connection.prepare_read() {
      Some(guard) => guard,
      None => {
        self
          .queue
          .dispatch_pending(self.state)
          .map_err(WaitError::Wayland)?;
        return Ok(Activity::General);
      }
    };
    let Ok(interests) = wait_for_events_interests(flushed);
    let display = WatchSource::from((self.connection.as_fd(), interests));
    let (ready, source) = poll_display(display, also, until.as_ref())?;
    self.finish_wait(read, ready, source)
  }

  fn finish_wait(
    &mut self,
    read: crate::client::backend::ReadEventsGuard,
    ready: Conditions,
    source: Activity,
  ) -> Result<Activity, WaitError> {
    let outcome = read_display(read, ready)?;

    match outcome {
      DisplayRead::Retry => Ok(Activity::General),
      DisplayRead::Dispatch => {
        wait_for_events_dispatch_pending(self.connection, self.queue, self.state, ready, source)
      }
    }
  }
}

fn read_display(
  read: crate::client::backend::ReadEventsGuard,
  ready: Conditions,
) -> Result<DisplayRead, WaitError> {
  match (
    Readiness::from(ready & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID)),
    Readiness::from(ready & Conditions::READABLE),
  ) {
    (Readiness::Ready(_), _) => Err(WaitError::Closed),
    (Readiness::Idle, Readiness::Ready(_)) => read_socket(read),
    (Readiness::Idle, Readiness::Idle) => Ok(DisplayRead::Dispatch),
  }
}

fn read_socket(read: crate::client::backend::ReadEventsGuard) -> Result<DisplayRead, WaitError> {
  match read.read().map_err(SocketFault::from) {
    Ok(_) => Ok(DisplayRead::Dispatch),
    Err(SocketFault::Again) => Ok(DisplayRead::Retry),
    Err(SocketFault::Closed(fault)) => Err(WaitError::Wayland(DispatchError::Backend(fault))),
  }
}

fn wait_for_events_interests(flushed: Flushed) -> core::result::Result<Conditions, Never> {
  Ok(match flushed {
    Flushed::Sent => Conditions::READABLE,
    Flushed::Pending => Conditions::READABLE | Conditions::WRITABLE,
  })
}

fn wait_for_events_dispatch_pending<State>(
  connection: &Connection,
  queue: &mut EventQueue<State>,
  state: &mut State,
  ready: Conditions,
  source: Activity,
) -> Result<Activity, WaitError> {
  match Readiness::from(ready & Conditions::WRITABLE) {
    Readiness::Ready(_) => {
      let _flush = send_pending(connection).map_err(WaitError::Wayland)?;
    }
    Readiness::Idle => {}
  }

  queue.dispatch_pending(state).map_err(WaitError::Wayland)?;
  Ok(source)
}

fn poll_display<'a>(
  display: WatchSource<'a>,
  also: &[BorrowedFd<'a>],
  deadline: Option<&console_core_time::Duration>,
) -> Result<(Conditions, Activity), WaitError> {
  let watch = |fd| WatchSource::from((fd, Conditions::READABLE));

  match also {
    [] => ready(&mut [display], deadline),
    [fd] => ready(&mut [display, watch(*fd)], deadline),
    extra => poll_extra(display, extra, deadline),
  }
}

fn poll_extra<'a>(
  display: WatchSource<'a>,
  extra: &[BorrowedFd<'a>],
  deadline: Option<&Duration>,
) -> Result<(Conditions, Activity), WaitError> {
  let watch = |fd| WatchSource::from((fd, Conditions::READABLE));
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

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  allow(
    explicit057_no_unbounded_wait,
    reason = "an event-driven caller with no deadline sleeps until a descriptor wakes it"
  )
)]
fn ready(
  watched: &mut [WatchSource<'_>],
  deadline: Option<&console_core_time::Duration>,
) -> Result<(Conditions, Activity), WaitError> {
  match classify_io(wait_sources(watched, deadline)) {
    Ok(count) => ready_map_or(watched, count),
    Err((IoCondition::Interrupted, _interrupted)) => Ok((Conditions::EMPTY, Activity::General)),
    Err((_condition, fault)) => Err(WaitError::Poll(fault)),
  }
}

fn ready_map_or(
  watched: &mut [WatchSource<'_>],
  count: u64,
) -> Result<(Conditions, Activity), WaitError> {
  let host = watched
    .first()
    .map_or(Conditions::EMPTY, |source| source.observed);
  let source = match (count, Readiness::from(host)) {
    (1, Readiness::Ready(_)) => Activity::Host,
    (1, Readiness::Idle) => {
      let Ok(sole) = watched
        .iter()
        .skip(1)
        .position(|fd| fd.observed != Conditions::EMPTY)
        .map(fixed_index)
        .transpose();

      sole.map_or(Activity::General, Activity::Descriptor)
    }
    _ => Activity::General,
  };

  Ok((host, source))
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
    let extra = [client.as_fd(), control.as_fd()];
    let idle = observe(&host, &extra)?;
    assert_eq!(idle, (Conditions::EMPTY, Activity::General));
    check_indices(&host, &client, &control, &mut client_sender)?;
    check_overlapping(
      &host,
      &client,
      &control,
      &mut control_sender,
      &mut host_sender,
    )
  }

  fn observe(host: &UnixStream, extra: &[BorrowedFd<'_>]) -> io::Result<(Conditions, Activity)> {
    let display = WatchSource::from((host.as_fd(), Conditions::READABLE));
    poll_display(display, extra, Some(&Duration::ZERO)).map_err(io::Error::from)
  }

  fn check_indices(
    host: &UnixStream,
    client: &UnixStream,
    control: &UnixStream,
    client_sender: &mut UnixStream,
  ) -> io::Result<()> {
    client_sender.write_all(&[1])?;

    for count in [7, 8, 15] {
      let mut additional = vec![control.as_fd(); count.min(15)];
      additional.push(client.as_fd());
      let Ok(last) = fixed_index(count);
      let wake = observe(host, &additional)?;
      assert_eq!(wake, (Conditions::EMPTY, Activity::Descriptor(last)));
    }

    let first = observe(host, &[client.as_fd(), control.as_fd()])?;
    assert_eq!(first, (Conditions::EMPTY, Activity::Descriptor(0)));
    let second = observe(host, &[control.as_fd(), client.as_fd()])?;
    assert_eq!(second, (Conditions::EMPTY, Activity::Descriptor(1)));
    Ok(())
  }

  fn check_overlapping(
    host: &UnixStream,
    client: &UnixStream,
    control: &UnixStream,
    control_sender: &mut UnixStream,
    host_sender: &mut UnixStream,
  ) -> io::Result<()> {
    control_sender.write_all(&[2])?;
    let both = observe(host, &[client.as_fd(), control.as_fd()])?;
    assert_eq!(both, (Conditions::EMPTY, Activity::General));
    host_sender.write_all(&[3])?;
    let host_only = observe(host, &[])?;
    assert_eq!(host_only, (Conditions::READABLE, Activity::Host));
    let mixed = observe(host, &[client.as_fd()])?;
    assert_eq!(mixed, (Conditions::READABLE, Activity::General));

    Ok(())
  }
}
