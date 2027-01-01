use console_operating_system_descriptors::{IoCondition, classify_io};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::ops::ControlFlow;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_bus_freedesktop::connection::{
  Bus, ConnectionError, Connector, Effect, SubscriptionFailure,
};
use console_bus_freedesktop::messages::{Kind, Message, Truth, Value};
use console_core_effect_hosted::reconnect::reconnect;
use console_core_effect_hosted::{Cause, Clock, Defect, Exit, Fiber, Step, iterate_effect_with};
use console_core_never::Never;
use console_device_events_client::again::{self, Worthwhile};
use console_device_events_client::subscription::{Delivery, Subscriptions};
use console_operating_system_linux_logind_client::{SleepSignal, sleep_match, sleep_signal};
use console_operating_system::latch::{self, Ready};
use console_operating_system::resource_usage::{LocalResources, Sample, capture_power};
use console_program_contract::EventGroup;

use super::{Woke, host::Services};

pub(super) struct Source {
  from: Woke,
  reading: OwnedFd,
  _subscription: Subscription,
}

enum Subscription {
  Desktop {
    _handle: Subscriptions,
  },
  Watching {
    _worker: Fiber<File, (), ConnectionError>,
  },
}

impl AsFd for Source {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.reading.as_fd()
  }
}

#[must_use = "run the effect to subscribe and acquire its wake pipe"]
pub(super) fn subscribed<Host: Services>(
  from: Woke,
  group: &EventGroup,
  worth: Worthwhile,
) -> impl Effect<Source, io::Error, Host> {
  move |services: &mut Host| {
    let pipe = latch::pipe().run(services.wakeups())?;
    let writer = pipe.saying;
    let Ok(subscription) = again::refresh_on(group, worth, move || match pulse(&writer) {
      Ok(()) => Delivery::Sent,
      Err(fault) => match console_core_computer_concepts::Equality::from(
        fault.kind() == io::ErrorKind::BrokenPipe,
      ) {
        console_core_computer_concepts::Equality::Equal => Delivery::Closed,
        console_core_computer_concepts::Equality::Unequal => {
          console_core_logging::warn!("console-bar: could not signal a changed reading: {fault}");
          Delivery::Closed
        }
      },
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
}

/// Keep one pending observation per subscriber. The pipe only carries
/// readiness, so a full pipe still delivers the most recent value.
pub(super) fn observing<T: Send + 'static>(
  from: Woke,
  group: EventGroup,
  decode: impl Fn(console_device_events_client::subscription::Received) -> Result<Option<T>, Never>
  + Send
  + Sync
  + 'static,
  services: &mut impl Services,
) -> io::Result<(Source, console_operating_system_workers::LatestReceiver<T>)> {
  use console_device_events_client::subscription::{Endpoint, connect_with};
  let pipe = latch::pipe().run(services.wakeups())?;
  let Ok((send, receive)) = console_operating_system_workers::LatestSender::pair();
  let Ok(subscription) = connect_with(Endpoint::Default, &[group], move |event| {
    let Ok(Some(value)) = decode(event) else {
      return Delivery::Sent;
    };
    let Ok(()) = send.replace(value);
    match pulse(&pipe.saying) {
      Ok(()) => Delivery::Sent,
      Err(_) => Delivery::Closed,
    }
  })
  .run(services.events());
  Ok((
    Source {
      from,
      reading: pipe.waiting,
      _subscription: Subscription::Desktop {
        _handle: subscription,
      },
    },
    receive,
  ))
}

const POWER_PATH: &str = "/org/freedesktop/UPower";
const POWER_INTERFACE: &str = "org.freedesktop.UPower";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const POWER_MATCH: &str = concat!(
  "type='signal',sender='org.freedesktop.UPower',path='/org/freedesktop/UPower',",
  "interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.freedesktop.UPower'"
);

#[must_use = "run the effect to acquire the resume watch and its stop handle"]
pub(super) fn resume<Host: Services>() -> impl Effect<Source, io::Error, Host> {
  move |services: &mut Host| {
    let wake = latch::pipe().run(services.wakeups())?;
    let stop = latch::pipe().run(services.wakeups())?;
    let Ok((connection, signals, clock)) = services.resume_services();
    let from = Woke::Resume;
    let worker = Fiber::start(stop.saying, move || {
      let watch = reconnect(
        |(stopped, waking, bus, _): &mut (OwnedFd, File, _, _)| {
          let Ok(next) = after_resume(watch_resume(stopped, waking, bus));
          next
        },
        || clock.elapsed(),
        |(stopped, _, _, wait), delay| {
          let result = latch::wait(stopped.as_fd(), None, Some(delay)).run(wait);
          let Ok(next) = after_wait(result);
          next
        },
      );

      match watch.run(&mut (stop.waiting, wake.saying, connection, signals)) {
        Ok(exit) => exit,
        Err(error) => Exit::Failure(Cause::Die(Defect::Iteration(error))),
      }
    })
    .run(services.threads())?;
    Ok(Source {
      from,
      reading: wake.waiting,
      _subscription: Subscription::Watching { _worker: worker },
    })
  }
}

type ResumeStep = ControlFlow<Exit<(), ConnectionError>>;

fn after_resume(result: Result<(), ConnectionError>) -> Result<ResumeStep, Never> {
  let Ok(failure) = match result {
    Ok(()) => return Ok(ControlFlow::Break(Exit::Success(()))),
    Err(fault) => fault.subscription_failure(),
  };

  Ok(match failure {
    SubscriptionFailure::Interrupted => ControlFlow::Break(Exit::Failure(Cause::Interrupt)),
    SubscriptionFailure::Fatal(fault) => ControlFlow::Break(Exit::Failure(Cause::Fail(fault))),
    SubscriptionFailure::Retryable(fault) => {
      console_core_logging::debug!("console-bar: logind resume subscription: {fault}");
      ControlFlow::Continue(())
    }
  })
}

fn after_wait(result: io::Result<Ready>) -> Result<ResumeStep, Never> {
  Ok(match result {
    Ok(Ready::Elapsed | Ready::Readable) => ControlFlow::Continue(()),
    Ok(Ready::Stopped) => ControlFlow::Break(Exit::Failure(Cause::Interrupt)),
    Err(fault) => ControlFlow::Break(Exit::Failure(Cause::Fail(ConnectionError::from(fault)))),
  })
}

#[doc = "Refresh current readings after subscribing in case they changed while the system bus was unavailable."]
fn watch_resume(
  stopped: &OwnedFd,
  wake: &File,
  connection: &mut impl Connector,
) -> Result<(), ConnectionError> {
  let mut bus = Bus::system_until(stopped).run(connection)?;
  let Ok(rule) = sleep_match();
  watch_resume_subscribe(wake, &mut bus, &rule)?;
  power_events(&mut bus, wake)
}

fn power_events(bus: &mut Bus, wake: &File) -> Result<(), ConnectionError> {
  iterate_effect_with(
    (),
    |()| {
      move |connection: &mut Bus| {
        let message = Bus::receive().run(connection)?;
        let sample = power_sample(&message, wake)?;

        match sample {
          Some(edge) => {
            let Ok(()) = record_power(edge);
          }
          None => {}
        }

        Ok(Step::Again(()))
      }
    },
    |_| ConnectionError::Ended,
  )
  .run(bus)
}

fn power_sample(message: &Message, wake: &File) -> io::Result<Option<Sample>> {
  let Ok(sleep) = sleep_signal(message);

  match sleep {
    Some(signal) => sleep_sample(signal, wake).map(Some),
    None => {
      let Ok(edge) = power_edge(message);
      Ok(edge)
    }
  }
}

fn watch_resume_subscribe(wake: &File, bus: &mut Bus, rule: &str) -> Result<(), ConnectionError> {
  Bus::subscribe(rule).run(bus)?;
  Bus::subscribe(POWER_MATCH).run(bus)?;
  pulse(wake).map_err(io::Error::from)?;
  Ok(())
}

fn sleep_sample(signal: SleepSignal, wake: &File) -> io::Result<Sample> {
  match signal {
    SleepSignal::Preparing => Ok(Sample::BeforeSleep),
    SleepSignal::Resumed => {
      pulse(wake)?;

      Ok(Sample::AfterSleep)
    }
  }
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
    let Ok(sample) = battery_sample(property);
    sample
  }))
}

fn battery_sample(property: &Value) -> Result<Option<Sample>, Never> {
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
    | Value::Variant { .. } => return Ok(None),
  };
  let (name, payload) = match group.as_slice() {
    [Value::Word(name), payload] => (name, payload),
    _ => return Ok(None),
  };
  battery_state(name, payload)
}

fn battery_state(name: &str, payload: &Value) -> Result<Option<Sample>, Never> {
  match name {
    "OnBattery" => {}
    _ => return Ok(None),
  }

  let Ok(truth) = payload.truth();

  Ok(match truth {
    Some(Truth::Yes) => Some(Sample::Unplugged),
    Some(Truth::No) => Some(Sample::PluggedIn),
    None => None,
  })
}

fn record_power(sample: Sample) -> Result<(), Never> {
  let Ok(refresh) = record_refresh(sample);

  match LocalResources::run(capture_power(sample, refresh)) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-bar: recording power state: {fault}"),
  }

  Ok(())
}

fn record_refresh(sample: Sample) -> Result<Option<u32>, Never> {
  Ok(match sample {
    Sample::BeforeSleep | Sample::Periodic => None,
    Sample::AfterSleep | Sample::PluggedIn | Sample::Unplugged => match output_refresh() {
      Ok(refresh) => refresh,
      Err(fault) => {
        console_core_logging::debug!("console-bar: reading output refresh rate: {fault}");

        None
      }
    },
  })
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

pub(super) fn pulse(output: &File) -> std::io::Result<()> {
  for _ in 0..16 {
    match classify_io(console_operating_system_descriptors::write_available(
      output,
      &[1],
    )) {
      Ok(1) | Err((IoCondition::WouldBlock, _)) => return Ok(()),
      Ok(_short) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err((IoCondition::Interrupted, _interrupted)) => continue,
      Err((_condition, fault)) => return Err(fault),
    }
  }

  Err(io::Error::from(io::ErrorKind::Interrupted))
}

enum Reading {
  Different,
  Idle,
  Ended,
}

impl Reading {
  fn ended(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Different => Self::Different,
      Self::Idle | Self::Ended => Self::Ended,
    })
  }
}

fn reading(one: &Source) -> Result<Reading, Never> {
  let mut incoming = [0; 4096];
  let mut pending = Reading::Idle;

  for _ in 0..16 {
    let Ok(next) = pending.read(one, &mut incoming);

    match next {
      ControlFlow::Break(done) => return Ok(done),
      ControlFlow::Continue(after) => pending = after,
    }
  }

  Ok(pending)
}

impl Reading {
  fn read(self, source: &Source, incoming: &mut [u8]) -> Result<ControlFlow<Self, Self>, Never> {
    Ok(
      match classify_io(console_operating_system_descriptors::read_available(
        &source.reading,
        incoming,
      )) {
        Ok(0) => {
          let Ok(done) = self.ended();
          ControlFlow::Break(done)
        }
        Ok(_bytes) => ControlFlow::Continue(Self::Different),
        Err((IoCondition::WouldBlock, _wouldblock)) => ControlFlow::Break(self),
        Err((IoCondition::Interrupted, _interrupted)) => ControlFlow::Continue(self),
        Err((_condition, fault)) => {
          console_core_logging::warn!(
            "console-bar: {:?} wake source failed: {fault}",
            source.from
          );
          ControlFlow::Break(Self::Ended)
        }
      },
    )
  }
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
  use console_bus_freedesktop::messages::Signal;
  use console_device_events_client::subscription::{LocalSubscriptions, connect_at};
  use std::path::Path;

  #[test]
  fn resume_retries_only_recoverable_bus_failures() {
    assert!(matches!(
      after_resume(Err(ConnectionError::Nowhere)),
      Ok(ControlFlow::Break(Exit::Failure(Cause::Fail(
        ConnectionError::Nowhere
      ))))
    ));
    assert!(matches!(
      after_resume(Err(ConnectionError::Stopped)),
      Ok(ControlFlow::Break(Exit::Failure(Cause::Interrupt)))
    ));
    assert!(matches!(
      after_resume(Err(ConnectionError::Ended)),
      Ok(ControlFlow::Continue(()))
    ));
    assert!(matches!(
      after_wait(Err(io::Error::other("broken latch"))),
      Ok(ControlFlow::Break(Exit::Failure(Cause::Fail(_))))
    ));
  }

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
    let full =
      (0..4096).find_map(|_| {
        match console_operating_system_descriptors::write_available(&pipe.saying, &[1; 4096]) {
          Ok(_written) => None,
          Err(fault) => Some(fault),
        }
      });
    assert_eq!(
      full.map(|fault| fault.kind()),
      Some(io::ErrorKind::WouldBlock)
    );
    let Ok(sound) = source(Woke::Sound, pipe.waiting);
    let mut sources = vec![sound];

    pulse(&pipe.saying)?;
    let Ok(first_wake) = take_woken(&mut sources);
    assert_eq!(first_wake, BTreeSet::from([Woke::Sound]));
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
    let _sound = console_operating_system_descriptors::write_available(&sound.saying, &[1; 64])?;
    let _network = console_operating_system_descriptors::write_available(&network.saying, &[1])?;

    let Ok(seen) = take_woken(&mut sources);
    assert_eq!(seen, BTreeSet::from([Woke::Sound, Woke::Network]));

    drop(sound.saying);
    let Ok(quiet) = take_woken(&mut sources);
    assert!(quiet.is_empty());
    assert_eq!(sources.len(), 1);
    let _once_more =
      console_operating_system_descriptors::write_available(&network.saying, &[1])?;
    let Ok(later) = take_woken(&mut sources);
    assert_eq!(later, BTreeSet::from([Woke::Network]));

    Ok(())
  }

  #[test]
  fn only_the_resume_edge_invalidates_status_readings() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(resume) = source(Woke::Resume, wake.waiting);
    let mut sources = vec![resume];

    let before = sleep_sample(SleepSignal::Preparing, &wake.saying)?;
    assert_eq!(before, Sample::BeforeSleep);
    let Ok(quiet) = take_woken(&mut sources);
    assert!(quiet.is_empty());

    let after = sleep_sample(SleepSignal::Resumed, &wake.saying)?;
    assert_eq!(after, Sample::AfterSleep);
    let Ok(seen) = take_woken(&mut sources);
    assert_eq!(seen, BTreeSet::from([Woke::Resume]));

    Ok(())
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
