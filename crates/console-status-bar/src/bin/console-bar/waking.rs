use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::ops::ControlFlow;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use console_bus::connection::{Bus, ConnectionError, Connector, Effect};
use console_bus::messages::{Kind, Message, Truth, Value};
use console_compositor::native::{self, WorkspaceUpdate};
use console_core_effect::{Cause, Clock, Exit, Fiber};
use console_core_never::Never;
use console_core_reconnect::retry_with;
use console_events::again::{self, Worthwhile};
use console_events::subscription::{Delivery, Subscriptions};
use console_operating_system_linux::latch::{self, Ready, Wakeups};
use console_operating_system_linux::resource_usage::{LocalResources, Sample, capture_power};
use console_operating_system_linux::unix_stream::LocalSocket;
use console_program_contract::EventGroup;
use rustix::io::Errno;

use super::{Woke, host::Services};

pub(super) struct Source {
  from: Woke,
  reading: OwnedFd,
  _subscription: Subscription,
}

enum Subscription {
  Desktop { _handle: Subscriptions },
  Logind { _worker: Fiber<File, (), Never> },
  Compositor { _worker: Fiber<File, (), Never> },
}

impl AsFd for Source {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.reading.as_fd()
  }
}

pub(super) fn subscribed(
  from: Woke,
  group: &EventGroup,
  worth: Worthwhile,
  services: &mut impl Services,
) -> io::Result<Source> {
  let pipe = latch::pipe().run(services.wakeups())?;
  let writer = pipe.saying;
  let Ok(subscription) = again::refresh_on(group, worth, move || match pulse(&writer) {
    Ok(()) => Delivery::Sent,
    Err(Errno::PIPE) => Delivery::Closed,
    Err(fault) => {
      console_core_logging::warn!("console-bar: could not signal a changed reading: {fault}");
      Delivery::Closed
    }
  })
  .run(services.events());

  Ok(Source {
    from,
    reading: pipe.waiting,
    _subscription: Subscription::Desktop {
      _handle: subscription,
    },
  })
}

const LOGIN_PATH: &str = "/org/freedesktop/login1";
const LOGIN_MANAGER: &str = "org.freedesktop.login1.Manager";
const PREPARE_FOR_SLEEP: &str = "PrepareForSleep";
const SLEEP_MATCH: &str = concat!(
  "type='signal',sender='org.freedesktop.login1',path='/org/freedesktop/login1',",
  "interface='org.freedesktop.login1.Manager',member='PrepareForSleep'"
);
const POWER_PATH: &str = "/org/freedesktop/UPower";
const POWER_INTERFACE: &str = "org.freedesktop.UPower";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const POWER_MATCH: &str = concat!(
  "type='signal',sender='org.freedesktop.UPower',path='/org/freedesktop/UPower',",
  "interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.freedesktop.UPower'"
);

pub(super) fn resume_source(services: &mut impl Services) -> io::Result<Source> {
  let wake = latch::pipe().run(services.wakeups())?;
  let stop = latch::pipe().run(services.wakeups())?;
  let Ok((connection, signals, clock)) = services.resume_services();
  let worker = Fiber::start(stop.saying, move || {
    let Ok(_finished) = retry_with(
      &mut (stop.waiting, wake.saying, connection, signals),
      |(stopped, waking, bus, _)| match watch_resume(stopped, waking, bus) {
        Ok(()) | Err(ConnectionError::Stopped) => ControlFlow::Break(()),
        Err(fault) => {
          console_core_logging::debug!("console-bar: logind resume subscription: {fault}");
          ControlFlow::Continue(())
        }
      },
      || clock.elapsed(),
      |(stopped, _, _, wakeups), delay| match latch::wait(stopped.as_fd(), None, Some(delay))
        .run(wakeups)
      {
        Ok(Ready::Elapsed | Ready::Readable) => ControlFlow::Continue(()),
        Ok(Ready::Stopped) => ControlFlow::Break(()),
        Err(fault) => {
          console_core_logging::warn!("console-bar: waiting to reconnect to logind: {fault}");
          ControlFlow::Break(())
        }
      },
    );

    Exit::Failure(Cause::Interrupt)
  })
  .run(services.threads())?;

  Ok(Source {
    from: Woke::Resume,
    reading: wake.waiting,
    _subscription: Subscription::Logind { _worker: worker },
  })
}

pub(super) fn native_surfaces(
  control: PathBuf,
  services: &mut impl Services,
) -> io::Result<Source> {
  let wake = latch::pipe().run(services.wakeups())?;
  let stop = latch::pipe().run(services.wakeups())?;
  let Ok((_bus, signals, clock)) = services.resume_services();
  let worker = Fiber::start(stop.saying, move || {
    let Ok(_finished) = retry_with(
      &mut (stop.waiting, wake.saying, LocalSocket, signals),
      |(stopped, waking, sockets, wait)| match watch_compositor(
        &control, stopped, waking, sockets, wait,
      ) {
        Ok(Ready::Stopped) => ControlFlow::Break(()),
        Ok(Ready::Readable | Ready::Elapsed) => ControlFlow::Continue(()),
        Err(fault) => {
          console_core_logging::debug!("console-bar: compositor subscription: {fault}");
          ControlFlow::Continue(())
        }
      },
      || clock.elapsed(),
      |(stopped, _, _, wait), delay| match latch::wait(stopped.as_fd(), None, Some(delay))
        .run(wait)
      {
        Ok(Ready::Elapsed | Ready::Readable) => ControlFlow::Continue(()),
        Ok(Ready::Stopped) => ControlFlow::Break(()),
        Err(fault) => {
          console_core_logging::warn!("console-bar: waiting for compositor: {fault}");
          ControlFlow::Break(())
        }
      },
    );

    Exit::Failure(Cause::Interrupt)
  })
  .run(services.threads())?;

  Ok(Source {
    from: Woke::Surfaces,
    reading: wake.waiting,
    _subscription: Subscription::Compositor { _worker: worker },
  })
}

fn watch_compositor(
  control: &Path,
  stopped: &OwnedFd,
  wake: &File,
  sockets: &mut LocalSocket,
  wait: &mut impl Wakeups,
) -> io::Result<Ready> {
  let stream = console_compositor::native::Effect::run(native::subscribe(control), sockets)?;

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the caller interrupts the blocking latch wait by closing the stop descriptor"
    )
  )]
  loop {
    let ready = latch::wait(stopped.as_fd(), Some(stream.as_fd()), None).run(wait)?;

    match ready {
      Ready::Stopped => return Ok(Ready::Stopped),
      Ready::Elapsed => return Ok(Ready::Elapsed),
      Ready::Readable => {}
    }

    let update = console_compositor::native::run_shared(native::read_update(), &stream)?;

    match update {
      WorkspaceUpdate::Modified => pulse(wake).map_err(io::Error::from)?,
      WorkspaceUpdate::Pending => {}
      WorkspaceUpdate::Disconnected => return Ok(Ready::Readable),
    }
  }
}

#[doc = "Refresh current readings after subscribing in case they changed while the system bus was unavailable."]
fn watch_resume(
  stopped: &OwnedFd,
  wake: &File,
  connection: &mut impl Connector,
) -> Result<(), ConnectionError> {
  let mut bus = Bus::system_until(stopped).run(connection)?;
  Bus::subscribe(SLEEP_MATCH).run(&mut bus)?;
  Bus::subscribe(POWER_MATCH).run(&mut bus)?;
  pulse(wake).map_err(io::Error::from)?;

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the logind socket read wakes when the owner closes the stop descriptor"
    )
  )]
  loop {
    let message = Bus::receive().run(&mut bus)?;
    let Ok(activity) = resumed(&message);

    match activity {
      Resume::Suspending => {
        let Ok(()) = record_power(Sample::BeforeSleep);
      }
      Resume::Woke => {
        pulse(wake).map_err(io::Error::from)?;
        let Ok(()) = record_power(Sample::AfterSleep);
      }
      Resume::Other => {
        let Ok(changed) = power_edge(&message);

        match changed {
          Some(edge) => {
            let Ok(()) = record_power(edge);
          }
          None => {}
        }
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
enum Resume {
  Suspending,
  Woke,
  Other,
}

#[must_use]
fn resumed(message: &Message) -> Result<Resume, Never> {
  Ok(
    match (
      message.kind,
      message.path.as_deref(),
      message.interface.as_deref(),
      message.member.as_deref(),
      message.values.as_slice(),
    ) {
      (
        Kind::Signal,
        Some(LOGIN_PATH),
        Some(LOGIN_MANAGER),
        Some(PREPARE_FOR_SLEEP),
        [Value::Truth(Truth::No)],
      ) => Resume::Woke,
      (
        Kind::Signal,
        Some(LOGIN_PATH),
        Some(LOGIN_MANAGER),
        Some(PREPARE_FOR_SLEEP),
        [Value::Truth(Truth::Yes)],
      ) => Resume::Suspending,
      _ => Resume::Other,
    },
  )
}

fn power_edge(message: &Message) -> Result<Option<Sample>, Never> {
  let (interface, properties) = match (
    message.kind,
    message.path.as_deref(),
    message.interface.as_deref(),
    message.member.as_deref(),
    message.values.as_slice(),
  ) {
    (
      Kind::Signal,
      Some(POWER_PATH),
      Some(PROPERTIES),
      Some("PropertiesChanged"),
      [Value::Word(interface), Value::List(properties), _],
    ) => (interface, properties),
    _ => return Ok(None),
  };

  match interface.as_str().cmp(POWER_INTERFACE) {
    Ordering::Equal => {}
    Ordering::Less | Ordering::Greater => return Ok(None),
  }

  Ok(properties.iter().find_map(|property| {
    let group = match property {
      Value::Group(pair) => pair,
      Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::List(_)
      | Value::Variant { .. } => return None,
    };
    let (name, payload) = match group.as_slice() {
      [Value::Word(name), payload] => (name, payload),
      _ => return None,
    };
    let on_battery = (name == "OnBattery").then_some(payload)?;
    let Ok(truth) = on_battery.truth();

    match truth {
      Some(Truth::Yes) => Some(Sample::Unplugged),
      Some(Truth::No) => Some(Sample::PluggedIn),
      None => None,
    }
  }))
}

fn record_power(sample: Sample) -> Result<(), Never> {
  let refresh = match sample {
    Sample::BeforeSleep | Sample::Periodic => None,
    Sample::AfterSleep | Sample::PluggedIn | Sample::Unplugged => match output_refresh() {
      Ok(refresh) => refresh,
      Err(fault) => {
        console_core_logging::debug!("console-bar: reading output refresh rate: {fault}");

        None
      }
    },
  };

  match LocalResources::run(capture_power(sample, refresh)) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-bar: recording power state: {fault}"),
  }

  Ok(())
}

fn output_refresh() -> Result<Option<u32>, console_compositor::HyprctlError> {
  use console_compositor::setup::{OutputFocus, Outputs};

  let outputs = console_compositor::LocalCompositor::run(console_compositor::ask(Outputs))?;
  let selected = outputs
    .iter()
    .find(|output| output.focused == OutputFocus::Focused)
    .or_else(|| outputs.first());
  let output = match selected {
    Some(output) => output,
    None => return Ok(None),
  };
  let Ok(millihertz) =
    console_core_number_conversion::toward_zero_i32((output.refresh.0 * 1000.0).round());

  Ok(match millihertz {
    1.. => {
      let Ok(refresh) = console_core_number_conversion::fitted::<_, u32>(millihertz);

      Some(refresh)
    }
    ..=0 => None,
  })
}

pub(super) fn pulse(output: &File) -> rustix::io::Result<()> {
  for _ in 0..16 {
    match rustix::io::write(output, &[1]) {
      Ok(1) | Err(Errno::AGAIN) => return Ok(()),
      Ok(_short) => return Err(Errno::IO),
      Err(Errno::INTR) => continue,
      Err(fault) => return Err(fault),
    }
  }

  Err(Errno::INTR)
}

enum Reading {
  Different,
  Idle,
  Ended,
}

fn reading(one: &Source) -> Result<Reading, Never> {
  let mut incoming = [0; 4096];
  let mut pending = Reading::Idle;

  for _ in 0..16 {
    match rustix::io::read(&one.reading, &mut incoming) {
      Ok(0) => match pending {
        Reading::Different => return Ok(Reading::Different),
        Reading::Idle | Reading::Ended => return Ok(Reading::Ended),
      },
      Ok(_bytes) => pending = Reading::Different,
      Err(Errno::AGAIN) => return Ok(pending),
      Err(Errno::INTR) => continue,
      Err(fault) => {
        eprintln!("console-bar: {:?} wake source failed: {fault}", one.from);

        return Ok(Reading::Ended);
      }
    }
  }

  Ok(pending)
}

pub(super) fn take_woken(sources: &mut Vec<Source>) -> Result<BTreeSet<Woke>, Never> {
  let mut seen = BTreeSet::new();

  let mut ended = BTreeSet::new();

  for source in sources.iter() {
    let Ok(observed) = reading(source);

    match observed {
      Reading::Different => {
        seen.insert(source.from);
      }
      Reading::Idle => {}
      Reading::Ended => {
        ended.insert(source.from);
      }
    }
  }

  sources.retain(|source| !ended.contains(&source.from));

  Ok(seen)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus::messages::Signal;
  use console_events::subscription::{LocalSubscriptions, connect_at};
  use std::path::Path;

  fn source(from: Woke, reading: OwnedFd) -> Result<Source, Never> {
    let Ok(subscriber) = LocalSubscriptions::run(connect_at(Path::new("unused"), &[]));
    let Ok((subscription, _events)) = subscriber.split();

    Ok(Source {
      from,
      reading,
      _subscription: Subscription::Desktop {
        _handle: subscription,
      },
    })
  }

  #[test]
  fn a_full_wake_pipe_keeps_the_pending_signal_and_accepts_the_next_one()
  -> Result<(), Box<dyn std::error::Error>> {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let _capacity = rustix::pipe::fcntl_setpipe_size(&pipe.saying, 4096)?;
    let _filled = rustix::io::write(&pipe.saying, &[1; 4096])?;
    let Ok(sound) = source(Woke::Sound, pipe.waiting);
    let mut sources = vec![sound];

    pulse(&pipe.saying)?;
    let Ok(full) = take_woken(&mut sources);
    assert_eq!(full, BTreeSet::from([Woke::Sound]));
    pulse(&pipe.saying)?;
    let Ok(next) = take_woken(&mut sources);
    assert_eq!(next, BTreeSet::from([Woke::Sound]));

    Ok(())
  }

  #[test]
  fn repeated_wakes_coalesce_without_losing_another_source()
  -> Result<(), Box<dyn std::error::Error>> {
    let sound = latch::LocalWakeups::run(latch::pipe())?;
    let network = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(sound_ready) = source(Woke::Sound, sound.waiting);
    let Ok(network_ready) = source(Woke::Network, network.waiting);
    let mut sources = vec![sound_ready, network_ready];
    let _sound = rustix::io::write(&sound.saying, &[1; 64])?;
    let _network = rustix::io::write(&network.saying, &[1])?;

    let Ok(seen) = take_woken(&mut sources);
    assert_eq!(seen, BTreeSet::from([Woke::Sound, Woke::Network]));

    drop(sound.saying);
    let Ok(quiet) = take_woken(&mut sources);
    assert!(quiet.is_empty());
    assert_eq!(sources.len(), 1);
    let _once_more = rustix::io::write(&network.saying, &[1])?;
    let Ok(later) = take_woken(&mut sources);
    assert_eq!(later, BTreeSet::from([Woke::Network]));

    Ok(())
  }

  #[test]
  fn only_the_resume_edge_invalidates_status_readings() {
    let Ok(signal) = Message::signal(&Signal {
      at: LOGIN_PATH,
      on: LOGIN_MANAGER,
      name: PREPARE_FOR_SLEEP,
    });
    let Ok(suspending) = signal.clone().carrying("b", vec![Value::Truth(Truth::Yes)]);
    let Ok(resuming) = signal.carrying("b", vec![Value::Truth(Truth::No)]);

    assert_eq!(resumed(&suspending), Ok(Resume::Suspending));
    assert_eq!(resumed(&resuming), Ok(Resume::Woke));
  }

  #[test]
  fn an_upower_on_battery_change_is_a_power_edge() {
    let Ok(signal) = Message::signal(&Signal {
      at: POWER_PATH,
      on: PROPERTIES,
      name: "PropertiesChanged",
    });
    let property = |name: &str, truth| {
      let Ok(payload) = Value::variant("b", Value::Truth(truth));
      let Ok(message) = signal.clone().carrying(
        "sa{sv}as",
        vec![
          Value::Word(POWER_INTERFACE.to_owned()),
          Value::List(vec![Value::Group(vec![
            Value::Word(name.to_owned()),
            payload,
          ])]),
          Value::List(Vec::new()),
        ],
      );

      message
    };

    assert_eq!(
      power_edge(&property("OnBattery", Truth::Yes)),
      Ok(Some(Sample::Unplugged))
    );
    assert_eq!(
      power_edge(&property("OnBattery", Truth::No)),
      Ok(Some(Sample::PluggedIn))
    );
    assert_eq!(power_edge(&property("LidIsClosed", Truth::Yes)), Ok(None));
  }
}
