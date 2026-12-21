//! The desktop half of the controller: scrolling, and the buttons that ask the
//! compositor for something.  Everything that decides anything is in
//! `console_input_controller`, where it can be asked the same question twice.
//! What is here is a machine's real devices, offered to that as somewhere the
//! devices are plugged in.  It is also where the daemon's own share of a wait
//! is written down. Every other stopwatch on this device starts when a program
//! is exec'd, so the stretch between the pad saying something and this deciding
//! to act on it was the one no one could see -- and it is the stretch that says
//! whether a slow opening is the daemon or the toolkit.  A turn happens when
//! something arrives, and many of them decide nothing, so many of them write
//! nothing. A turn that starts a program always writes, because that is a
//! press someone is waiting on the far end of. A turn that only scrolled or
//! told the home screen something writes only if it took longer than a frame,
//! which is the only version of it worth reading.
//!
//! A question to the compositor that is the same as one still waiting on its
//! answer is not asked again. A shoulder pressed faster than `hyprctl` could
//! answer used to start one process per press, each one the compositor and
//! every listener on its events had to get through before the screen caught
//! up, so a few presses were a second of the desktop chugging behind a thumb
//! that had already stopped. The one in flight answers for the presses behind it.
//!
//! Between turns it waits on the devices themselves, and on the two things
//! that change without a press: a device plugged in or a bindings file
//! written, which inotify says, and a word from the compositor, which the
//! threads listening for it say down a pipe as well as a channel. It used to
//! sleep a fiftieth of a second instead, whatever was happening, which was a
//! machine with its screen dark waking fifty times a second to find nothing.
//! How long it waits is `turning.wake()`'s to say, and the only thing added
//! here is the processors being hurried, which has an end to be looked at.
//! Whether the machine is awake is not waited on: it is asked at the top of
//! every turn, before the press that turn carries is decided, so a turn that
//! comes late to it has lost nothing.

use console_core_computer_concepts::Equality;
use console_core_time::{Duration, monotonic_time};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use rustix::event::{PollFd, PollFlags};

use console_central_processing_unit_boost::{Boost, HighPowerMode};
use console_compositor::{events::CompositorEvent, socket::Connection};
use console_core_atomic_writes::Stored;
use console_core_internal_programs::InternalProgram;
use console_core_internal_programs::LocalInternalPrograms;
use console_core_iteration::Step;
use console_core_never::Never;
use console_events::again::{self, Worth};
use console_events::subscription::{self, Delivery, Received, Subscriptions};
use console_input_bindings::moved::Rebound;
use console_input_controller::actions::{self, Table};
use console_input_controller::binds::{self, KeyBinding};
use console_input_controller::clock;
use console_input_controller::effect::{
  self, CompositorAction, Payload, Reconnected, WorkspaceTarget,
};
use console_input_controller::finding::{DeviceInfo, describe};
use console_input_controller::mode::{Focused, Mode, WakeState};
use console_input_controller::reading::{From, POLL, Ranges, Wake};
use console_input_controller::turning::{Closed, Plugged, READ, Took, Turning};
use console_input_event_devices::{AbsoluteAxisCode, BusType, InputEvent, RelativeAxisCode};
use console_input_gamepad::axis::Range;
use console_operating_system_linux::descriptor_wait;
use console_operating_system_linux::input::{
  self, Device, InputId, Setup, Unmade, VirtualDevice,
};
use console_operating_system_linux::latch::{self, Activity, Latch};
use console_operating_system_linux::{Effect, run_shared};
use console_program_contract::EventGroup;
use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
use console_program_lifetime::{Detached, let_go};
use console_response_times::{LocalTiming, Note, Wait};
use host::{Host, LocalHost, Notifications};

#[path = "desktop/host.rs"]
mod host;

#[derive(Debug)]
enum Unscrolled {
  Read(PathBuf, std::io::Error),
  Parse(PathBuf, String),
  Onscreen(console_onscreen::Error),
  Unbuilt(Unmade),
  Unrung(io::Error),
  WakeCopy(io::Error),
  Unwaited(io::Error),
}

impl std::fmt::Display for Unscrolled {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unscrolled::Read(at, fault) => write!(
        to,
        "{}: asking when it was last written: {fault}",
        at.display()
      ),
      Unscrolled::Parse(at, fault) => {
        write!(to, "{}: reading it: {fault}", at.display())
      }
      Unscrolled::Onscreen(fault) => write!(to, "{fault}"),
      Unscrolled::Unbuilt(fault) => write!(to, "the device would not build: {fault}"),
      Unscrolled::Unrung(fault) => {
        write!(
          to,
          "nothing to hear the compositor on between presses: {fault}"
        )
      }
      Unscrolled::WakeCopy(fault) => write!(to, "duplicating the wake pipe: {fault}"),
      Unscrolled::Unwaited(fault) => write!(to, "waiting for the next press: {fault}"),
    }
  }
}

impl std::error::Error for Unscrolled {}

impl std::convert::From<console_onscreen::Error> for Unscrolled {
  fn from(fault: console_onscreen::Error) -> Self {
    Unscrolled::Onscreen(fault)
  }
}

fn main() -> std::process::ExitCode {
  match serve().run(&mut LocalHost::default()) {
    Ok(code) => code,
    Err(fault) => {
      eprintln!("controller-desktop: {fault}");

      std::process::ExitCode::FAILURE
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn serve<Dependency: Host>() -> impl Effect<std::process::ExitCode, Unscrolled, Dependency> {
  serve_with
}

fn serve_with(host: &mut impl Host) -> Result<std::process::ExitCode, Unscrolled> {
  let out = published(host.input())?;
  let wake = latch::pipe().run(host.wakeups());
  let Latch {
    waiting: rung,
    saying: ringing,
  } = wake.map_err(Unscrolled::Unrung)?;
  let binds_ringing =
    run_shared(latch::duplicate_writer(), &ringing).map_err(Unscrolled::WakeCopy)?;
  let Ok(told) = device_paths(host.places());
  let Ok(mut turning) = Turning::pointed_at(told);

  let Ok(home) = console_core_places::home().run(host.places());
  let Ok(mut bound) = Bound::of(home.as_deref());
  let Ok(saying) = Sender::of(home.as_deref());

  let Ok(was) = match home.as_deref() {
    Some(home_2) => console_input_bindings::active::read(home_2),
    None => Ok(console_input_bindings::active::FIRST),
  };

  let Ok(()) = turning.held.using(was);
  let Ok(()) = saying.using(was);
  let Ok(()) = settle_language();

  match bound.look(&mut turning, host) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok((_watching, changed)) = subscribe(binds_ringing);
  let Ok((_reloading, reloaded)) = reloading(ringing);
  let Ok(_closing) = closing();
  let Ok(binding_path) = bound.watch.path();
  let Ok(plugging) = host.changes(binding_path);
  let listening = Subscription { rung, plugging };

  match look(&mut turning, host) {
    Ok(_) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok(was_awake) = host.awake();
  let Ok(hurrying) =
    HighPowerMode::of(Path::new(console_central_processing_unit_boost::CPUS)).run(host.power());
  let desktop = Desktop {
    out,
    devices: BTreeMap::new(),
    turning,
    bound,
    holding: Vec::new(),
    running: Vec::new(),
    hurrying,
    watcher: Watcher::Subscriber,
    was_awake,
  };
  let heard = Context {
    changed: &changed,
    reloaded: &reloaded,
    saying: &saying,
    listening: &listening,
  };

  let ended = console_core_iteration::iterate((desktop, host), |(state, services)| {
    let Ok(next) = turned(state, &heard, services);

    Ok(match next {
      Step::Again(advanced) => Step::Again((advanced, services)),
      Step::Halt(code) => Step::Halt(code),
    })
  });

  Ok(match ended {
    Ok(code) => code,
    Err(endless) => {
      eprintln!("controller-desktop: {endless}");

      std::process::ExitCode::FAILURE
    }
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Watcher {
  Subscriber,
  Gone,
}

struct Desktop {
  out: VirtualDevice,
  devices: BTreeMap<String, Device>,
  turning: Turning,
  bound: Bound,
  holding: Vec<(From, String)>,
  running: Vec<Detached>,
  hurrying: HighPowerMode,
  watcher: Watcher,
  was_awake: WakeState,
}

struct Context<'a> {
  changed: &'a Receiver<()>,
  reloaded: &'a Receiver<()>,
  saying: &'a Sender,
  listening: &'a Subscription,
}

fn turned(
  mut desktop: Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<Step<Desktop, std::process::ExitCode>, Never> {
  let word = match heard.changed.try_recv() {
    Ok(()) => Event::Came,
    Err(TryRecvError::Empty) => Event::None,
    Err(TryRecvError::Disconnected) => Event::Closed,
  };

  match (word, desktop.watcher) {
    (Event::Closed, Watcher::Subscriber) => {
      eprintln!(
        "controller-desktop: the watcher on the compositor has ended; what is in front of you will not be asked again"
      );
      desktop.watcher = Watcher::Gone;
    }
    (Event::Closed, Watcher::Gone) | (Event::Came | Event::None, _) => {}
  }

  let Ok(awake) = host.awake();

  let wake_changed = Equality::from(awake == desktop.was_awake);
  desktop.was_awake = awake;

  match (word, wake_changed) {
    (Event::Came, _) | (Event::None | Event::Closed, Equality::Unequal) => {
      heard.changed.try_iter().for_each(|()| {});

      match look(&mut desktop.turning, host) {
        Ok(letting_go) => {
          for what in &letting_go {
            let Ok(started) = perform(what, &mut desktop.out, heard.saying, host);

            desktop.running.extend(started);
          }
        }
        Err(fault) => eprintln!("controller-desktop: {fault}"),
      }
    }
    (Event::None | Event::Closed, Equality::Equal) => {}
  }

  match desktop.bound.look(&mut desktop.turning, host) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let read = match heard.reloaded.try_recv() {
    Ok(()) => Event::Came,
    Err(TryRecvError::Empty) => Event::None,
    Err(TryRecvError::Disconnected) => Event::Closed,
  };

  match read {
    Event::Came => {
      heard.reloaded.try_iter().for_each(|()| {});

      let Ok(()) = desktop.bound.again(host.compositor());
    }
    Event::None | Event::Closed => {}
  }

  match &desktop.bound.shortcuts {
    Some(feed) => match console_compositor::native::run_shared(
      console_compositor::native::ShortcutFeed::pressed(),
      feed,
    ) {
      Ok(Some(number)) => {
        let Ok(index) = console_core_number_conversion::index(u64::from(number));

        match desktop.bound.handed.get(index) {
          Some(binding) => {
            let Ok(started) = perform(&binding.pressed, &mut desktop.out, heard.saying, host);
            desktop.running.extend(started);
          }
          None => console_core_logging::warn!("unknown shortcut {number}"),
        }
      }
      Ok(None) => {}
      Err(why) => console_core_logging::warn!("reading keyboard shortcut: {why}"),
    },
    None => {}
  }

  let Ok(()) = handle_turn(
    Turn {
      turning: &mut desktop.turning,
      devices: &mut desktop.devices,
      hurrying: &mut desktop.hurrying,
      out: &mut desktop.out,
      saying: heard.saying,
      running: &mut desktop.running,
    },
    host,
  );

  let Ok(at) = run_shared(monotonic_time(), host.monotonic());
  let Ok(()) = desktop.hurrying.settle(at).run(host.power());
  let Ok(still) = console_program_lifetime::LocalChildren::run(console_program_lifetime::reap(
    std::mem::take(&mut desktop.running),
  ));

  desktop.running = still;
  let Ok(()) = say_what_changed(&mut desktop.holding, &desktop.turning);
  let Ok(wake) = desktop.turning.wake();
  let Ok(hurried) = desktop.hurrying.on();

  let Ok(wake_2) = match hurried {
    Boost::On => wake.sooner(Wake::Within(POLL)),
    Boost::Off => Ok(wake),
  };

  Ok(
    match wait(
      wake_2,
      &desktop.devices,
      heard.listening,
      desktop.bound.shortcuts.as_ref(),
    )
    .run(host)
    {
      Ok(Activity::Signaled) => {
        let Ok(()) = desktop.turning.hunt_now();

        Step::Again(desktop)
      }
      Ok(Activity::Idle) => Step::Again(desktop),
      Err(fault) => {
        eprintln!("controller-desktop: {fault}");

        Step::Halt(std::process::ExitCode::FAILURE)
      }
    },
  )
}

struct Subscription {
  rung: OwnedFd,
  plugging: Option<OwnedFd>,
}

#[must_use = "this effect does nothing until it is run"]
fn wait<'turn, Dependency: Notifications>(
  wake: Wake,
  devices: &'turn BTreeMap<String, Device>,
  listening: &'turn Subscription,
  shortcuts: Option<&'turn console_compositor::native::ShortcutFeed>,
) -> impl Effect<Activity, Unscrolled, Dependency> {
  move |host: &mut Dependency| wait_with(wake, devices, listening, shortcuts, host)
}

fn wait_with(
  wake: Wake,
  devices: &BTreeMap<String, Device>,
  listening: &Subscription,
  shortcuts: Option<&console_compositor::native::ShortcutFeed>,
  host: &mut impl Notifications,
) -> Result<Activity, Unscrolled> {
  let patience = match wake {
    Wake::OnInput => None,
    Wake::Within(seconds) => {
      let long = match Duration::try_from_secs_f64(seconds) {
        Ok(long) => long,
        Err(_not_a_length) => Duration::ZERO,
      };
      let Ok(max_seconds) = console_core_number_conversion::fitted(rustix::event::Secs::MAX);

      Some(Duration::new(
        long.as_secs().min(max_seconds),
        long.subsec_nanos(),
      ))
    }
  };

  let mut watch = vec![PollFd::new(&listening.rung, PollFlags::IN)];
  watch.extend(shortcuts.map(|feed| PollFd::new(feed, PollFlags::IN)));

  watch.extend(
    listening
      .plugging
      .iter()
      .map(|plugging| PollFd::new(plugging, PollFlags::IN)),
  );
  watch.extend(
    devices
      .values()
      .map(|device| PollFd::new(device, PollFlags::IN)),
  );

  match descriptor_wait::wait(&mut watch, patience).run(host) {
    Ok(descriptor_wait::Wake::Ready | descriptor_wait::Wake::TimedOut) => {}
    Ok(descriptor_wait::Wake::Interrupted) => return Ok(Activity::Idle),
    Err(fault) => return Err(Unscrolled::Unwaited(fault)),
  }

  let Ok(_rung) = host.drain(&listening.rung);

  Ok(match &listening.plugging {
    Some(plugging) => {
      let Ok(activity) = host.drain(plugging);

      activity
    }
    None => Activity::Idle,
  })
}

#[cfg(test)]
mod wait_tests {
  use super::*;
  use console_operating_system_linux::descriptor_wait::Polling;
  use console_operating_system_linux::latch::LocalWakeups;

  #[derive(Debug, PartialEq, Eq)]
  enum Drained {
    Compositor,
    Changes,
  }

  struct PollFixture<'listening> {
    listening: &'listening Subscription,
    wake: descriptor_wait::Wake,
    timeout: Option<Duration>,
    drained: Vec<Drained>,
  }

  impl Polling for PollFixture<'_> {
    fn wait(
      &mut self,
      _descriptors: &mut [PollFd<'_>],
      timeout: Option<Duration>,
    ) -> io::Result<descriptor_wait::Wake> {
      self.timeout = timeout;

      Ok(self.wake)
    }
  }

  impl Notifications for PollFixture<'_> {
    fn drain(&mut self, from: &OwnedFd) -> Result<Activity, Never> {
      let which = match Equality::from(std::ptr::eq(from, &self.listening.rung)) {
        Equality::Equal => Drained::Compositor,
        Equality::Unequal => {
          assert!(
            self
              .listening
              .plugging
              .as_ref()
              .is_some_and(|watch| std::ptr::eq(from, watch))
          );

          Drained::Changes
        }
      };
      self.drained.push(which);

      Ok(Activity::Signaled)
    }
  }

  #[test]
  fn an_interrupted_wait_leaves_notifications_for_the_next_turn() -> Result<(), Unscrolled> {
    let signals = LocalWakeups::run(latch::pipe()).map_err(Unscrolled::Unrung)?;
    let changes = LocalWakeups::run(latch::pipe()).map_err(Unscrolled::Unrung)?;
    let listening = Subscription {
      rung: signals.waiting,
      plugging: Some(changes.waiting),
    };
    let devices = BTreeMap::new();
    let mut poll = PollFixture {
      listening: &listening,
      wake: descriptor_wait::Wake::Interrupted,
      timeout: None,
      drained: Vec::new(),
    };

    let interrupted = wait(Wake::OnInput, &devices, &listening, None).run(&mut poll)?;
    assert_eq!(interrupted, Activity::Idle);
    assert_eq!(poll.timeout, None);
    assert!(poll.drained.is_empty());

    poll.wake = descriptor_wait::Wake::Ready;
    let ready = wait(Wake::Within(POLL), &devices, &listening, None).run(&mut poll)?;
    assert_eq!(ready, Activity::Signaled);
    assert_eq!(poll.timeout, Some(Duration::from_millis(20)));
    assert_eq!(poll.drained, [Drained::Compositor, Drained::Changes]);

    Ok(())
  }
}

#[must_use]
fn ring(say: &SyncSender<()>, ringing: &File) -> Result<Delivery, Never> {
  Ok(match say.try_send(()) {
    Ok(()) => {
      let _already_ringing = run_shared(latch::signal(), ringing);
      Delivery::Sent
    }
    Err(TrySendError::Full(())) => Delivery::Sent,
    Err(TrySendError::Disconnected(())) => Delivery::Closed,
  })
}

struct Turn<'a> {
  turning: &'a mut Turning,
  devices: &'a mut BTreeMap<String, Device>,
  hurrying: &'a mut HighPowerMode,
  out: &'a mut VirtualDevice,
  saying: &'a Sender,
  running: &'a mut Vec<Detached>,
}

fn handle_turn(turn: Turn<'_>, host: &mut impl Host) -> Result<(), Never> {
  let Ok(mut waiting) = LocalTiming::run(console_response_times::Waiting::here(Wait {
    who: "controller",
    what: "press",
  }));

  let Ok(now) = run_shared(clock::now(), host.controller_time());
  let mut machine = Machine {
    open: turn.devices,
    input: host.input(),
  };
  let Ok(decided) = turn.turning.turn(&mut machine, now);
  let mut what_for = Decided::None;

  let Ok(()) = LocalTiming::run(waiting.mark("deciding"));

  for what in decided {
    match &what {
      effect::Effect::Run(arguments) => {
        let Ok(at) = run_shared(monotonic_time(), host.monotonic());
        let Ok(()) = turn.hurrying.boost(at).run(host.power());

        match (what_for, arguments.split_first()) {
          (Decided::None | Decided::Some, Some((program, _))) => {
            let Ok(()) = waiting.add_note(Note {
              name: "starting",
              said: program,
            });
          }
          (Decided::ToStart, _) | (_, None) => {}
        }

        what_for = Decided::ToStart;
      }
      effect::Effect::Dispatch(_) => {
        let Ok(at) = run_shared(monotonic_time(), host.monotonic());
        let Ok(()) = turn.hurrying.boost(at).run(host.power());

        what_for = Decided::ToStart;
      }
      effect::Effect::Reconnected(_) => {}
      effect::Effect::Frame(_) | effect::Effect::Tell(_) | effect::Effect::Using(_) => {
        what_for = match what_for {
          Decided::None => Decided::Some,
          Decided::Some | Decided::ToStart => what_for,
        }
      }
    }

    let Ok(started) = perform(&what, turn.out, turn.saying, host);

    turn.running.extend(started);
  }

  let Ok(()) = LocalTiming::run(waiting.mark("doing"));

  match what_for {
    Decided::ToStart => {
      let Ok(()) = LocalTiming::run(waiting.finish());
    }
    Decided::Some => {
      let Ok(()) = LocalTiming::run(waiting.done_if_felt());
    }
    Decided::None => {}
  }

  Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Decided {
  None,
  Some,
  ToStart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
  Came,
  None,
  Closed,
}

struct Bound {
  shortcuts: Option<console_compositor::native::ShortcutFeed>,
  watch: BindingWatch,
  handed: Vec<KeyBinding>,
}

enum BindingWatch {
  DefaultsPending,
  DefaultsApplied,
  File {
    at: PathBuf,
    observed: BindingVersion,
  },
}

#[derive(PartialEq, Eq)]
enum BindingVersion {
  Unseen,
  Absent,
  Modified(std::time::SystemTime),
}

enum BindingRefresh {
  Unchanged,
  Read,
  Failed(std::io::Error),
}

impl BindingVersion {
  fn observe(
    &mut self,
    metadata: std::io::Result<std::time::SystemTime>,
  ) -> Result<BindingRefresh, Never> {
    let version = match metadata {
      Ok(when) => Self::Modified(when),
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => Self::Absent,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          *self = Self::Absent;
          return Ok(BindingRefresh::Failed(fault));
        }
      },
    };

    Ok(match Equality::from(*self == version) {
      Equality::Equal => BindingRefresh::Unchanged,
      Equality::Unequal => {
        *self = version;
        BindingRefresh::Read
      }
    })
  }
}

#[cfg(test)]
mod binding_version_tests {
  use super::*;

  #[test]
  fn replacement_reloads_after_a_missing_or_unreadable_file() -> std::io::Result<()> {
    let updated = std::time::UNIX_EPOCH
      .checked_add(Duration::from_secs(3))
      .ok_or_else(|| std::io::Error::other("test timestamp is out of range"))?;
    let mut version = BindingVersion::Unseen;

    assert!(matches!(
      version.observe(Ok(updated)),
      Ok(BindingRefresh::Read)
    ));
    assert!(matches!(
      version.observe(Ok(updated)),
      Ok(BindingRefresh::Unchanged)
    ));
    assert!(matches!(
      version.observe(Err(std::io::Error::from(std::io::ErrorKind::NotFound))),
      Ok(BindingRefresh::Read)
    ));
    assert!(matches!(
      version.observe(Ok(updated)),
      Ok(BindingRefresh::Read)
    ));
    assert!(matches!(
      version.observe(Err(std::io::Error::from(
        std::io::ErrorKind::PermissionDenied
      ))),
      Ok(BindingRefresh::Failed(_))
    ));
    assert!(matches!(
      version.observe(Ok(updated)),
      Ok(BindingRefresh::Read)
    ));

    Ok(())
  }
}

impl BindingWatch {
  fn path(&self) -> Result<Option<&Path>, Never> {
    Ok(match self {
      Self::DefaultsPending | Self::DefaultsApplied => None,
      Self::File { at, .. } => Some(at),
    })
  }
}

impl Bound {
  fn of(home: Option<&Path>) -> Result<Self, Never> {
    let watch = match home {
      Some(directory) => {
        let Ok(at) = console_input_bindings::moved::path_in(directory);
        BindingWatch::File {
          at,
          observed: BindingVersion::Unseen,
        }
      }
      None => BindingWatch::DefaultsPending,
    };
    Ok(Self {
      watch,
      handed: Vec::new(),
      shortcuts: None,
    })
  }

  fn hand_over(&mut self, table: &Table, compositor: &mut impl Connection) -> Result<(), Never> {
    let Ok(wanted) = binds::desired_binds(table);

    self.give(wanted, compositor)
  }

  fn again(&mut self, compositor: &mut impl Connection) -> Result<(), Never> {
    let wanted = self.handed.clone();

    self.give(wanted, compositor)
  }

  fn give(
    &mut self,
    wanted: Vec<KeyBinding>,
    compositor: &mut impl Connection,
  ) -> Result<(), Never> {
    let Ok(native) = compositor.native_control();

    match native {
      Some(at) => {
        let shortcuts = wanted.iter().map(|one| one.shortcut.clone()).collect();

        match console_compositor::native::LocalDatagrams::run(
          console_compositor::native::ShortcutFeed::register(&at, shortcuts),
        ) {
          Ok(feed) => {
            self.shortcuts = Some(feed);
            self.handed = wanted;
          }
          Err(why) => console_core_logging::warn!("registering keyboard shortcuts: {why}"),
        }

        return Ok(());
      }
      None => {}
    }

    let Ok(holding) = binds::current_binds_with().run(compositor);

    match &holding {
      binds::Holding::These(_) => {}
      binds::Holding::HyprctlError(fault) => {
        eprintln!("controller-desktop: what keys it is holding: {fault}");
      }
    }

    let Ok(standing) = binds::compare(&wanted, &holding);

    match standing.missing {
      0 => {}
      many => eprintln!(
        "controller-desktop: handing over {many} of {} keys the compositor is not holding",
        wanted.len()
      ),
    }

    match standing.over {
      0 => {}
      many => eprintln!(
        "controller-desktop: the compositor was holding {many} of these keys more than once, so \
                 one press was running the job that many times; they are back to one each"
      ),
    }

    let Ok(sent) = binds::commands_to_send(&wanted, &self.handed, &holding);
    let Ok(went) = binds::send(&sent).run(compositor);

    match went {
      binds::Went::Through => {}
      binds::Went::Nowhere => {
        eprintln!("controller-desktop: some of the keys were refused, and those do nothing");
      }
    }

    self.handed = wanted;

    Ok(())
  }

  fn look(&mut self, turning: &mut Turning, host: &mut impl Host) -> Result<(), Unscrolled> {
    let at = match &mut self.watch {
      BindingWatch::DefaultsApplied => return Ok(()),
      BindingWatch::DefaultsPending => {
        self.watch = BindingWatch::DefaultsApplied;
        let Ok(ours) = Table::ours();
        let Ok(()) = self.hand_over(&ours, host.compositor());
        return Ok(());
      }
      BindingWatch::File { at, observed } => {
        let metadata = console_core_atomic_writes::filesystem::metadata(at.as_path())
          .run(host.files())
          .and_then(|held| held.modified());

        let Ok(refresh) = observed.observe(metadata);

        match refresh {
          BindingRefresh::Unchanged => return Ok(()),
          BindingRefresh::Read => at.clone(),
          BindingRefresh::Failed(fault) => return Err(Unscrolled::Read(at.clone(), fault)),
        }
      }
    };

    let Ok(held) = console_core_atomic_writes::read(&at).run(host.files());

    let said = match held {
      Stored::Text(said) => said,
      Stored::Absent => String::new(),
      Stored::Failed(fault) => return Err(Unscrolled::Parse(at, fault)),
    };

    match console_input_bindings::moved::Tasks::read(&said) {
      Ok(jobs) => {
        let Ok(moved) = jobs.rebound();

        match moved {
          Rebound::Some => {
            eprintln!(
              "controller-desktop: {} moves {} of them",
              at.display(),
              jobs.moved.len()
            );
          }
          Rebound::None => {}
        }

        let Ok(table) = Table::of(&jobs);
        let Ok(()) = self.hand_over(&table, host.compositor());
        let Ok(()) = turning.bound_by(table);
      }
      Err(fault) => eprintln!("controller-desktop: {}: {fault}", at.display()),
    }

    Ok(())
  }
}

fn subscribe(ringing: File) -> Result<(Subscriptions, Receiver<()>), Never> {
  let (say, heard) = sync_channel(1);
  let Ok(subscription) = subscription::LocalSubscriptions::run(again::layers_with(move || {
    let Ok(delivery) = ring(&say, &ringing);

    delivery
  }));

  Ok((subscription, heard))
}

fn reloading(ringing: File) -> Result<(Subscriptions, Receiver<()>), Never> {
  let (say, heard) = sync_channel(1);
  let Ok(subscription) = subscription::LocalSubscriptions::run(again::about_with(
    &EventGroup::Compositor,
    |line| {
      let Ok(worth) = binds::worth_asking_after(line);
      Ok(match worth {
        binds::Worth::Querying => Worth::Querying,
        binds::Worth::Ignoring => Worth::Ignoring,
      })
    },
    move || {
      let Ok(delivery) = ring(&say, &ringing);

      delivery
    },
  ));

  Ok((subscription, heard))
}

fn closing() -> Result<Option<Fiber<Subscriptions, (), Never>>, Never> {
  let Ok(subscriber) =
    subscription::LocalSubscriptions::run(subscription::connect(&[EventGroup::Compositor]));
  let Ok((stop, received)) = subscriber.split();
  let started = LocalThreads::run(Fiber::start(stop, move || {
    let mut compositor = console_compositor::LocalCompositor::default();
    let Ok(open) = open_now(&mut compositor);
    let Ok(mut placed) = console_input_controller::closing::workspaces_by_window(&open);

    #[cfg_attr(
      dylint_lib = "explicit055_no_unbounded_loop",
      expect(
        explicit055_no_unbounded_loop,
        reason = "this worker listens until its compositor subscription closes"
      )
    )]
    for event in received.iter() {
      let stirred = match &event {
        Received::Connected => CompositorEvent::WindowMoved,
        Received::Event(change) => {
          let Ok(stirred) = console_compositor::events::read(&change.text);

          stirred
        }
      };

      match stirred {
        CompositorEvent::WindowClosed(address) => {
          let Ok(open_2) = open_now(&mut compositor);
          let Ok(front) = front_now(&mut compositor);
          let Ok(to) = console_input_controller::closing::goes_to(
            placed.get(&address).copied(),
            front,
            &open_2,
            &address,
          );

          match to {
            Some(id) => {
              let Ok(()) = dispatch(
                CompositorAction::MoveWorkspace {
                  target: WorkspaceTarget::Number(id),
                  carrying: Payload::None,
                },
                &mut compositor,
              );
            }
            None => {}
          }

          let Ok(now) = console_input_controller::closing::workspaces_by_window(&open_2);

          placed = now;
        }
        CompositorEvent::WindowOpened(_) | CompositorEvent::WindowMoved => {
          let Ok(open_3) = open_now(&mut compositor);
          let Ok(now) = console_input_controller::closing::workspaces_by_window(&open_3);

          placed = now;
        }
        CompositorEvent::WindowRenamed(_)
        | CompositorEvent::WindowFloated
        | CompositorEvent::WindowPinned
        | CompositorEvent::WindowFilled
        | CompositorEvent::LayerOpened
        | CompositorEvent::LayerClosed
        | CompositorEvent::WorkspaceChanged
        | CompositorEvent::ScreenFocused
        | CompositorEvent::WindowFocused
        | CompositorEvent::ConfigurationReloaded
        | CompositorEvent::Ignored => {}
      }
    }

    Exit::Success(())
  }));

  Ok(match started {
    Ok(worker) => Some(worker),
    Err(fault) => {
      console_core_logging::warn!("controller-desktop: could not watch closing windows: {fault}");
      None
    }
  })
}

fn open_now(compositor: &mut impl Connection) -> Result<Vec<console_compositor::Window>, Never> {
  Ok(
    match console_compositor::ask(console_compositor::Clients).run(compositor) {
      Ok(open) => open,
      Err(fault) => {
        eprintln!("controller-desktop: {fault}");

        Vec::new()
      }
    },
  )
}

fn front_now(compositor: &mut impl Connection) -> Result<Option<i64>, Never> {
  Ok(
    match console_compositor::ask(console_compositor::ActiveWorkspace).run(compositor) {
      Ok(front) => front.map(|workspace| workspace.id),
      Err(_the_compositor_would_not_say_which_one_is_in_front) => None,
    },
  )
}

fn focused_now(compositor: &mut impl Connection) -> Result<Focused, Never> {
  Ok(match console_onscreen::in_front().run(compositor) {
    Ok(focused) => focused,
    Err(_the_compositor_would_not_say_which_window_is_in_front) => Focused::SomethingElse,
  })
}

fn look(turning: &mut Turning, host: &mut impl Host) -> Result<Vec<effect::Effect>, Unscrolled> {
  let screens = console_onscreen::screens().run(host.compositor())?;
  let Ok(awake) = host.awake();

  let Ok(focused) = focused_now(host.compositor());
  let Ok(mode) = Mode::detect(&screens, awake, focused);
  let was = turning.held.mode;

  match Equality::from(was == mode) {
    Equality::Equal => {}
    Equality::Unequal => {
      let up: Vec<&str> = screens
        .iter()
        .map(|layer| layer.namespace.as_str())
        .collect();

      eprintln!(
        "controller-desktop: the buttons are for {mode:?} now, not {was:?}, with the home \
                 screen awake {awake:?}, {focused:?} in front and {up:?} up"
      );
    }
  }

  let Ok(now_in) = turning.held.now_in(mode);

  Ok(now_in)
}

struct Machine<'input, Input> {
  open: &'input mut BTreeMap<String, Device>,
  input: &'input mut Input,
}

impl<Input: input::Service> Plugged for Machine<'_, Input> {
  fn every(&mut self) -> Vec<DeviceInfo> {
    let Ok(every) = Device::every().run(self.input);

    every
      .iter()
      .map(|device| {
        let Ok(information) = describe(&device.path.display().to_string(), device);

        information
      })
      .collect()
  }

  fn open(&mut self, path: &str) -> Took {
    match Membership::from(self.open.contains_key(path)) {
      Membership::Included => return Took::Acquired,
      Membership::Excluded => {}
    }

    let opened = Device::open(Path::new(path))
      .run(self.input)
      .and_then(|device| {
        run_shared(Device::nonblocking(), &device)?;
        Ok(device)
      });

    match opened {
      Ok(device) => {
        self.open.insert(path.to_string(), device);
        Took::Acquired
      }
      Err(fault) => {
        eprintln!("controller-desktop: {path}: {fault}");
        Took::Denied
      }
    }
  }

  fn ranges(&self, path: &str) -> Ranges {
    let device = match self.open.get(path) {
      Some(device) => device,
      None => return Ranges::default(),
    };

    let mut told: BTreeMap<u16, (i32, i32)> = BTreeMap::new();

    match run_shared(Device::absolute(), device) {
      Ok(states) => {
        for (axis, information) in states {
          told.insert(axis.0, (information.minimum, information.maximum));
        }
      }
      Err(_the_device_went_away) => return Ranges::default(),
    }

    let reported = [AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY]
      .iter()
      .filter_map(|axis| told.get(&axis.0))
      .find(|(low, high)| high > low);

    let stick = match reported {
      Some((low, high)) => Range {
        low: *low,
        high: *high,
      },
      None => Ranges::default().thumbstick,
    };

    let trigger = match told.get(&AbsoluteAxisCode::ABS_Z.0).copied() {
      Some(trigger) => trigger,
      None => Ranges::default().trigger,
    };

    Ranges {
      thumbstick: stick,
      trigger,
    }
  }

  fn drain(&mut self, path: &str) -> Result<Vec<InputEvent>, Closed> {
    let device = match self.open.get_mut(path) {
      Some(device) => device,
      None => return Err(Closed),
    };

    let arrived = match Device::read_events().run(device) {
      Ok(arrived) => Ok(arrived),
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
        ::core::cmp::Ordering::Equal => Ok(Vec::new()),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Closed),
      },
    };

    match &arrived {
      Err(Closed) => {
        self.open.remove(path);
      }
      Ok(_still_reading) => {}
    }

    arrived
  }
}

fn device_paths(
  places: &mut impl console_core_places::Locations,
) -> Result<BTreeMap<From, String>, Never> {
  let mut out = BTreeMap::new();

  for which in READ {
    let Ok(told) = which.path_from_environment().run(places);

    match told {
      Some(path) => {
        out.insert(which, path);
      }
      None => {}
    }
  }

  Ok(out)
}

fn say_what_changed(holding: &mut Vec<(From, String)>, turning: &Turning) -> Result<(), Never> {
  let Ok(now) = turning.open_devices();

  let was: BTreeSet<&str> = holding.iter().map(|(_, at)| at.as_str()).collect();
  let is: BTreeSet<&str> = now.iter().map(|(_, at)| at.as_str()).collect();

  for (which, path) in &now {
    match Membership::from(was.contains(path.as_str())) {
      Membership::Included => {}
      Membership::Excluded => {
        let Ok(name) = which.said();

        eprintln!("controller-desktop: reading the {name} at {path}");
      }
    }
  }

  for (which, path) in holding.iter() {
    match Membership::from(is.contains(path.as_str())) {
      Membership::Included => {}
      Membership::Excluded => {
        let Ok(name) = which.said();

        eprintln!("controller-desktop: the {name} at {path} has gone");
      }
    }
  }

  *holding = now;

  Ok(())
}

fn published(input: &mut impl input::Service) -> Result<VirtualDevice, Unscrolled> {
  let Ok(sends) = actions::sends();
  let setup = Setup {
    name: "controller-desktop".to_string(),
    id: InputId {
      bus: BusType::BUS_USB,
      vendor: 0x1234,
      product: 0x5678,
      version: 0x111,
    },
    keys: sends.into_iter().collect(),
    relative_axes: vec![
      RelativeAxisCode::REL_HWHEEL,
      RelativeAxisCode::REL_WHEEL,
      RelativeAxisCode::REL_X,
      RelativeAxisCode::REL_Y,
    ],
    ..Setup::default()
  };

  VirtualDevice::create(&setup)
    .run(input)
    .map_err(Unscrolled::Unbuilt)
}

fn perform(
  what: &effect::Effect,
  out: &mut VirtualDevice,
  saying: &Sender,
  host: &mut impl Host,
) -> Result<Option<Detached>, Never> {
  match what {
    effect::Effect::Frame(frame) => {
      let events: Vec<InputEvent> = frame
        .iter()
        .map(|written| InputEvent {
          kind: written.kind,
          code: written.code,
          value: written.value,
        })
        .collect();

      match VirtualDevice::emit(&events).run(out) {
        Ok(()) => {}
        Err(fault) => eprintln!("controller-desktop: nothing came out: {fault}"),
      }

      Ok(None)
    }
    effect::Effect::Run(arguments) => run(arguments),
    effect::Effect::Dispatch(action) => {
      let Ok(()) = dispatch(*action, host.compositor());

      Ok(None)
    }
    effect::Effect::Tell(said) => {
      match console_onscreen::send_to_home(*said) {
        Ok(()) => {}
        Err(fault) => eprintln!("controller-desktop: the home screen was not told: {fault}"),
      }

      Ok(None)
    }
    effect::Effect::Using(on) => {
      let Ok(()) = saying.using(*on);

      Ok(None)
    }
    effect::Effect::Reconnected(back) => {
      let Ok(()) = reconnected(*back);

      Ok(None)
    }
  }
}

fn dispatch(action: CompositorAction, compositor: &mut impl Connection) -> Result<(), Never> {
  let Ok(taken) = action.dispatch().run(compositor);

  match taken {
    console_compositor::DispatchResult::Success => {}
    console_compositor::DispatchResult::Failure(why) => {
      eprintln!("controller-desktop: compositor dispatch {action:?} failed: {why}");
    }
  }

  Ok(())
}

fn reconnected(back: Reconnected) -> Result<(), Never> {
  let Ok(device) = back.device.said();

  eprintln!(
    "controller-desktop: the {device} came back after {:.1?}",
    back.gone
  );

  let Ok(mut waiting) = LocalTiming::run(console_response_times::Waiting::here(Wait {
    who: "controller",
    what: "reconnected",
  }));
  let Ok(()) = waiting.taking("gone", back.gone);
  let Ok(()) = waiting.add_note(Note {
    name: "device",
    said: device,
  });

  LocalTiming::run(waiting.finish())
}

struct Sender {
  home: Option<PathBuf>,
}

impl Sender {
  fn of(home: Option<&Path>) -> Result<Self, Never> {
    Ok(Sender {
      home: home.map(Path::to_path_buf),
    })
  }

  fn using(&self, on: console_input_bindings::bound::Input) -> Result<(), Never> {
    let home = match &self.home {
      Some(home) => home,
      None => return Ok(()),
    };

    match console_input_bindings::active::remember(home, on) {
      Ok(()) => {}
      Err(fault) => eprintln!("controller-desktop: {fault}"),
    }

    Ok(())
  }
}

fn settle_language() -> Result<(), Never> {
  let Ok(mut starting) = LocalInternalPrograms::run(InternalProgram::LanguageSwitch.command());

  starting
    .arg(console_input_language::SETTLE.spelling)
    .stdout(Stdio::null())
    .stderr(Stdio::inherit());

  match console_program_lifetime::Effect::run(let_go(), &mut starting) {
    Ok(_child) => {}
    Err(fault) => eprintln!("controller-desktop: cannot restore keyboard layouts: {fault}"),
  }

  Ok(())
}

fn run(arguments: &[String]) -> Result<Option<Detached>, Never> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Ok(None),
  };

  let Ok(keyboard) = InternalProgram::KeyboardToggle.name();
  let Ok(keyboard_path) = InternalProgram::KeyboardToggle.path();

  match (
    Equality::from(program == keyboard || program == keyboard_path),
    rest,
  ) {
    (Equality::Equal, []) => {
      match console_input_alphabets::keyboard_socket::LocalKeyboardSocket::run(
        console_input_alphabets::keyboard_socket::toggle(),
      ) {
        Ok(()) => return Ok(None),
        Err(fault) => {
          console_core_logging::debug!("toggling the keyboard through its launcher: {fault}");
        }
      }
    }
    (Equality::Equal, [_, ..]) | (Equality::Unequal, _) => {}
  }

  let Ok(panel) = console_panel_user_interface::handoff::resident_panel(program, rest);

  match panel {
    Some(who) => match console_panel_user_interface::handoff::LocalHandoff::run(
      console_panel_user_interface::handoff::open_resident((who, "pad"), rest),
    ) {
      Ok(()) => return Ok(None),
      Err(fault) => {
        console_core_logging::debug!("opening {who} through its launcher: {fault}");
      }
    },
    None => {}
  }

  let Ok(focused) = console_panel_user_interface::running::focus_open_application(program, rest);

  match focused {
    console_panel_user_interface::running::ApplicationFocus::Focused => return Ok(None),
    console_panel_user_interface::running::ApplicationFocus::LaunchNeeded => {}
  }

  eprintln!("controller-desktop: {}", arguments.join(" "));
  let Ok(mut starting) = console_core_external_programs::command_for(program);
  starting
    .args(rest)
    .stdout(Stdio::null())
    .stderr(Stdio::inherit());
  let Ok(()) = LocalTiming::run(console_response_times::pressed(&mut starting, "pad"));

  Ok(
    match console_program_lifetime::Effect::run(let_go(), &mut starting) {
      Ok(child) => Some(child),
      Err(fault) => {
        eprintln!("controller-desktop: cannot run {program}: {fault}");
        None
      }
    },
  )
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
