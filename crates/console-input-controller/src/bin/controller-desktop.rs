//! Native keyboard shortcuts and gamepad presses both launch applications
//! in independent scopes. Detaching alone leaves windows in the controller's
//! cgroup where restarting the service during an update closes them.
//! Repeating hardware keys can run directly without waiting on systemd.
//!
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

use console_operating_system_descriptors::{Conditions, WatchSource};

use console_operating_system::processor_boost::{Boost, HighPowerMode};
use console_compositor::{events::CompositorEvent, socket::Connection};
use console_operating_system_atomic_writes::{LocalFiles, Reader, Stored};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;
use console_core_iteration::Step;
use console_core_never::Never;
use console_device_events_client::again::{self, Worth};
use console_device_events_client::subscription::{self, Delivery, Received, Subscriptions};
use console_input_bindings::moved::Rebound;
use console_input_controller::actions::{self, Table};
use console_input_controller::binds::{self, KeyBinding};
use console_input_controller::clock;
use console_input_controller::effect::{
  self, CompositorAction, Payload, Reconnected, WorkspaceTarget,
};
use console_input_controller::finding::{DeviceInfo, describe};
use console_input_controller::mode::{Focused, Mode, WakeState};
use console_input_controller::reading::{From, POLL, Ranges, Wake, path_from_environment};
use console_input_controller::turning::{Closed, Plugged, READ, Took, Turning};
use console_input_event_devices::{AbsoluteAxisCode, BusType, InputEvent, RelativeAxisCode};
use console_input_gamepad::axis::Range;
use console_operating_system::descriptor_wait;
use console_operating_system::systemd;
use console_operating_system::input::{self, Device, InputId, Setup, Unmade, VirtualDevice};
use console_operating_system::latch::{self, Activity, Latch};
use console_operating_system::{Effect, run_shared};
use console_panel_user_interface::running::ApplicationFocus;
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
use console_program_lifetime::{Detached, let_go};
use console_program_response_times::{LocalTiming, Note, Wait};
use host::{Host, LocalHost, Notifications};

#[path = "desktop/host.rs"]
mod host;
#[path = "desktop/preferences.rs"]
mod preferences;

console_core_failures::failure! {
  #[derive(Debug)]
  enum Unscrolled {
    Read(at: PathBuf, fault: std::io::Error) =>
      ("{}: asking when it was last written: {fault}", at.display()),
    Parse(at: PathBuf, fault: String) => ("{}: reading it: {fault}", at.display()),
    Onscreen(fault: console_device_visibility::Error) => "{fault}",
    Unbuilt(fault: Unmade) => "the device would not build: {fault}",
    Unrung(fault: io::Error) => "nothing to hear the compositor on between presses: {fault}",
    WakeCopy(fault: io::Error) => "duplicating the wake pipe: {fault}",
    Unwaited(fault: io::Error) => "waiting for the next press: {fault}",
  }
}

impl Unscrolled {}

impl std::error::Error for Unscrolled {}

impl std::convert::From<console_device_visibility::Error> for Unscrolled {
  fn from(fault: console_device_visibility::Error) -> Self {
    Unscrolled::Onscreen(fault)
  }
}

fn main() -> std::process::ExitCode {
  match serve::<LocalHost>().provide_default().run(&mut ()) {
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
  let ready = opened(host)?;

  kept_going(ready, host)
}

struct Ready {
  desktop: Desktop,
  _watching: Subscriptions,
  _reloading: Subscriptions,
  _session: Option<Fiber<Subscriptions, (), Never>>,
  changed: Receiver<()>,
  reloaded: Receiver<()>,
  saying: Sender,
  listening: Subscription,
}

fn opened(host: &mut impl Host) -> Result<Ready, Unscrolled> {
  let out = published(host.input())?;
  let waking = opened_wake(host)?;

  opened_rest(host, out, waking)
}

struct Waking {
  rung: OwnedFd,
  ringing: File,
  binds_ringing: File,
}

fn opened_wake(host: &mut impl Host) -> Result<Waking, Unscrolled> {
  let wake = latch::pipe().run(host.wakeups());
  let Latch {
    waiting: rung,
    saying: ringing,
  } = wake.map_err(Unscrolled::Unrung)?;
  let binds_ringing =
    run_shared(latch::duplicate_writer(), &ringing).map_err(Unscrolled::WakeCopy)?;

  Ok(Waking {
    rung,
    ringing,
    binds_ringing,
  })
}

fn opened_rest(
  host: &mut impl Host,
  out: VirtualDevice,
  waking: Waking,
) -> Result<Ready, Unscrolled> {
  let Ok(told) = device_paths(host.places());
  let Ok(mut turning) = Turning::pointed_at(told);
  let Ok(home) = console_device_locations::home().run(host.places());
  let Ok(mut bound) = Bound::of(home.as_deref());
  let Ok(saying) = Sender::of(home.as_deref());
  let Ok(()) = started_using(&mut turning, &saying, home.as_deref(), host.files());

  match bound.look(&mut turning, host) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok((watching, changed)) = subscribe(waking.binds_ringing);
  let Ok((reloading_2, reloaded)) = reloading(waking.ringing);
  let Ok(session) = session_events();
  let Ok(binding_path) = bound.watch.path();
  let Ok(plugging) = host.changes(binding_path);
  let listening = Subscription {
    rung: waking.rung,
    plugging,
  };

  match look(&mut turning, host) {
    Ok(_) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok(desktop) = desktop_of(out, turning, bound, host);

  Ok(Ready {
    desktop,
    _watching: watching,
    _reloading: reloading_2,
    _session: session,
    changed,
    reloaded,
    saying,
    listening,
  })
}

fn started_using(
  turning: &mut Turning,
  saying: &Sender,
  home: Option<&Path>,
  files: &mut impl Reader,
) -> Result<(), Never> {
  let Ok(was) = match home {
    Some(home_2) => console_input_bindings::active::read(home_2).run(files),
    None => Ok(console_input_bindings::active::FIRST),
  };
  let Ok(()) = turning.held.using(was);
  let Ok(()) = saying.using(was);

  settle_language()
}

fn desktop_of(
  out: VirtualDevice,
  turning: Turning,
  bound: Bound,
  host: &mut impl Host,
) -> Result<Desktop, Never> {
  let Ok(was_awake) = host.awake();
  let Ok(hurrying) =
    HighPowerMode::acquire().run(host.power());

  Ok(Desktop {
    out,
    devices: BTreeMap::new(),
    turning,
    bound,
    holding: Vec::new(),
    running: Vec::new(),
    hurrying,
    watcher: Watcher::Subscriber,
    was_awake,
  })
}

fn kept_going(ready: Ready, host: &mut impl Host) -> Result<std::process::ExitCode, Unscrolled> {
  let heard = Context {
    changed: &ready.changed,
    reloaded: &ready.reloaded,
    saying: &ready.saying,
    listening: &ready.listening,
  };
  let ended = console_core_iteration::iterate((ready.desktop, host), |(state, services)| {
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
  let Ok(word) = heard_word(heard.changed);
  let Ok(()) = noted_watcher(&mut desktop, word);
  let Ok(awake) = host.awake();
  let wake_changed = Equality::from(awake == desktop.was_awake);
  desktop.was_awake = awake;
  let Ok(()) = looked_when_needed(&mut desktop, heard, host, word, wake_changed);

  match desktop.bound.look(&mut desktop.turning, host) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok(()) = reloaded_binds(&mut desktop, heard, host);
  let Ok(()) = pressed_shortcut(&mut desktop, heard, host);
  let Ok(received) = LocalTiming::run(console_program_response_times::monotonic_now());
  let Ok(()) = handle_turn(
    Turn {
      received,
      turning: &mut desktop.turning,
      devices: &mut desktop.devices,
      hurrying: &mut desktop.hurrying,
      out: &mut desktop.out,
      saying: heard.saying,
      running: &mut desktop.running,
    },
    host,
  );

  after_turn(desktop, heard, host)
}

fn heard_word(heard: &Receiver<()>) -> Result<Event, Never> {
  Ok(match heard.try_recv() {
    Ok(()) => Event::Came,
    Err(TryRecvError::Empty) => Event::None,
    Err(TryRecvError::Disconnected) => Event::Closed,
  })
}

fn noted_watcher(desktop: &mut Desktop, word: Event) -> Result<(), Never> {
  match (word, desktop.watcher) {
    (Event::Closed, Watcher::Subscriber) => {
      eprintln!(
        "controller-desktop: the watcher on the compositor has ended; what is in front of you will not be asked again"
      );
      desktop.watcher = Watcher::Gone;
    }
    (Event::Closed, Watcher::Gone) | (Event::Came | Event::None, _) => {}
  }

  Ok(())
}

fn looked_when_needed(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
  word: Event,
  wake_changed: Equality,
) -> Result<(), Never> {
  match (word, wake_changed) {
    (Event::Came, _) | (Event::None | Event::Closed, Equality::Unequal) => {
      heard.changed.try_iter().for_each(|()| {});
      looked_front(desktop, heard, host)
    }
    (Event::None | Event::Closed, Equality::Equal) => Ok(()),
  }
}

fn looked_front(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<(), Never> {
  match look(&mut desktop.turning, host) {
    Ok(letting_go) => {
      let Ok(()) = performed_all(&letting_go, desktop, heard, host);
    }
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  Ok(())
}

fn performed_all(
  letting_go: &[effect::Effect],
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<(), Never> {
  for what in letting_go {
    let Ok(started) = perform(what, &mut desktop.out, heard.saying, host, None);

    desktop.running.extend(started);
  }

  Ok(())
}

fn reloaded_binds(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<(), Never> {
  let Ok(read) = heard_word(heard.reloaded);

  match read {
    Event::Came => {
      heard.reloaded.try_iter().for_each(|()| {});

      desktop.bound.again(host.compositor())
    }
    Event::None | Event::Closed => Ok(()),
  }
}

fn pressed_shortcut(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<(), Never> {
  let pressed = match &desktop.bound.shortcuts {
    Some(feed) => Some(console_compositor::native::run_shared(
      console_compositor::native::ShortcutFeed::pressed(),
      feed,
    )),
    None => None,
  };

  match pressed {
    Some(pressed_2) => took_shortcut(desktop, heard, host, pressed_2),
    None => Ok(()),
  }
}

fn took_shortcut(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
  pressed: Result<Option<u32>, console_compositor::native::Error>,
) -> Result<(), Never> {
  match pressed {
    Ok(Some(number)) => named_shortcut(desktop, heard, host, number),
    Ok(None) => Ok(()),
    Err(why) => {
      console_core_logging::warn!("reading keyboard shortcut: {why}");

      Ok(())
    }
  }
}

fn named_shortcut(
  desktop: &mut Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
  number: u32,
) -> Result<(), Never> {
  let Ok(index) = console_core_number_conversion::index(u64::from(number));

  match desktop.bound.handed.get(index) {
    Some(binding) => {
      let Ok(started) = perform(&binding.pressed, &mut desktop.out, heard.saying, host, None);

      desktop.running.extend(started);
    }
    None => console_core_logging::warn!("unknown shortcut {number}"),
  }

  Ok(())
}

fn after_turn(
  mut desktop: Desktop,
  heard: &Context<'_>,
  host: &mut impl Host,
) -> Result<Step<Desktop, std::process::ExitCode>, Never> {
  let Ok(at) = run_shared(monotonic_time(), host.monotonic());
  let Ok(()) = desktop.hurrying.settle(at).run(host.power());
  let Ok(still) = console_program_lifetime::LocalChildren::run(console_program_lifetime::reap(
    std::mem::take(&mut desktop.running),
  ));

  desktop.running = still;
  let Ok(()) = say_what_changed(&mut desktop.holding, &desktop.turning);
  let Ok(wake) = desktop.turning.wake();
  let Ok(hurried) = desktop.hurrying.on();
  let Ok(wake_2) = hurried_wake(wake, hurried);
  let waited = wait(
    wake_2,
    &desktop.devices,
    heard.listening,
    desktop.bound.shortcuts.as_ref(),
  )
  .run(host);

  waited_step(desktop, waited)
}

fn hurried_wake(wake: Wake, hurried: Boost) -> Result<Wake, Never> {
  match hurried {
    Boost::On => wake.sooner(Wake::Within(POLL)),
    Boost::Off => Ok(wake),
  }
}

fn waited_step(
  mut desktop: Desktop,
  waited: Result<Activity, Unscrolled>,
) -> Result<Step<Desktop, std::process::ExitCode>, Never> {
  Ok(match waited {
    Ok(Activity::Signaled) => {
      let Ok(()) = desktop.turning.hunt_now();

      Step::Again(desktop)
    }
    Ok(Activity::Idle) => Step::Again(desktop),
    Err(fault) => {
      eprintln!("controller-desktop: {fault}");

      Step::Halt(std::process::ExitCode::FAILURE)
    }
  })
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
  let Ok(patience) = patience_of(wake);
  let Ok(mut watch) = watched(listening, shortcuts, devices);
  let keep = waited_on(&mut watch, patience, host)?;

  match keep {
    KeepWaiting::Idle => Ok(Activity::Idle),
    KeepWaiting::Drain => drained_listening(listening, host),
  }
}

fn patience_of(wake: Wake) -> Result<Option<Duration>, Never> {
  Ok(match wake {
    Wake::OnInput => None,
    Wake::Within(seconds) => {
      let Ok(patience) = within(clock::Seconds(seconds));

      Some(patience)
    }
  })
}

fn within(seconds: clock::Seconds) -> Result<Duration, Never> {
  let long = match Duration::try_from_secs_f64(seconds.0) {
    Ok(long) => long,
    Err(_not_a_length) => Duration::ZERO,
  };
  let Ok(max_seconds) = console_core_number_conversion::fitted(i64::MAX);

  Ok(Duration::new(
    long.as_secs().min(max_seconds),
    long.subsec_nanos(),
  ))
}

fn watched<'turn>(
  listening: &'turn Subscription,
  shortcuts: Option<&'turn console_compositor::native::ShortcutFeed>,
  devices: &'turn BTreeMap<String, Device>,
) -> Result<Vec<WatchSource<'turn>>, Never> {
  let mut watch = vec![WatchSource::from((&listening.rung, Conditions::READABLE))];
  watch.extend(shortcuts.map(|feed| WatchSource::from((feed, Conditions::READABLE))));
  watch.extend(
    listening
      .plugging
      .iter()
      .map(|plugging| WatchSource::from((plugging, Conditions::READABLE))),
  );
  watch.extend(
    devices
      .values()
      .map(|device| WatchSource::from((device, Conditions::READABLE))),
  );

  Ok(watch)
}

enum KeepWaiting {
  Idle,
  Drain,
}

fn waited_on(
  watch: &mut [WatchSource<'_>],
  patience: Option<Duration>,
  host: &mut impl Notifications,
) -> Result<KeepWaiting, Unscrolled> {
  match descriptor_wait::wait(watch, patience).run(host) {
    Ok(descriptor_wait::Wake::Ready | descriptor_wait::Wake::TimedOut) => Ok(KeepWaiting::Drain),
    Ok(descriptor_wait::Wake::Interrupted) => Ok(KeepWaiting::Idle),
    Err(fault) => Err(Unscrolled::Unwaited(fault)),
  }
}

fn drained_listening(
  listening: &Subscription,
  host: &mut impl Notifications,
) -> Result<Activity, Unscrolled> {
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
  use console_operating_system::descriptor_wait::Polling;
  use console_operating_system::latch::LocalWakeups;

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
      _descriptors: &mut [WatchSource<'_>],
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
          assert_eq!(
            self.listening.plugging.as_ref().map(std::ptr::from_ref),
            Some(std::ptr::from_ref(from))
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
  received: Option<Duration>,
  turning: &'a mut Turning,
  devices: &'a mut BTreeMap<String, Device>,
  hurrying: &'a mut HighPowerMode,
  out: &'a mut VirtualDevice,
  saying: &'a Sender,
  running: &'a mut Vec<Detached>,
}

fn handle_turn(turn: Turn<'_>, host: &mut impl Host) -> Result<(), Never> {
  let Ok(mut waiting) = LocalTiming::run(console_program_response_times::Waiting::here(Wait {
    who: "controller",
    what: "press",
  }));
  let Ok(now) = run_shared(clock::now(), host.controller_time());
  let mut machine = Machine {
    open: turn.devices,
    input: host.input(),
  };
  let Ok(decided) = turn.turning.turn(&mut machine, now);
  let Ok(()) = LocalTiming::run(waiting.mark("deciding"));
  let Ok(what_for) = carried_out(decided, turn, host, &mut waiting);
  let Ok(()) = LocalTiming::run(waiting.mark("doing"));

  timed_out(what_for, waiting)
}

fn carried_out(
  decided: Vec<effect::Effect>,
  mut turn: Turn<'_>,
  host: &mut impl Host,
  waiting: &mut console_program_response_times::Waiting,
) -> Result<Decided, Never> {
  let mut what_for = Decided::None;

  for what in decided {
    let Ok(next) = one_effect(&what, what_for, &mut turn, host, waiting);

    what_for = next;
  }

  Ok(what_for)
}

fn one_effect(
  what: &effect::Effect,
  what_for: Decided,
  turn: &mut Turn<'_>,
  host: &mut impl Host,
  waiting: &mut console_program_response_times::Waiting,
) -> Result<Decided, Never> {
  let Ok(next) = noted_effect(what, what_for, turn, host, waiting);
  let Ok(started) = perform(what, turn.out, turn.saying, host, turn.received);

  turn.running.extend(started);

  Ok(next)
}

fn noted_effect(
  what: &effect::Effect,
  what_for: Decided,
  turn: &mut Turn<'_>,
  host: &mut impl Host,
  waiting: &mut console_program_response_times::Waiting,
) -> Result<Decided, Never> {
  match what {
    effect::Effect::Run(arguments) => noted_run(arguments, what_for, turn, host, waiting),
    effect::Effect::Dispatch(_) => {
      let Ok(()) = hurried(turn, host);

      Ok(Decided::ToStart)
    }
    effect::Effect::Input(effect::InputNotice::Reconnected(_)) => Ok(what_for),
    effect::Effect::Frame(_)
    | effect::Effect::Tell(_)
    | effect::Effect::Input(effect::InputNotice::Using(_)) => felt(what_for),
  }
}

fn noted_run(
  arguments: &[String],
  what_for: Decided,
  turn: &mut Turn<'_>,
  host: &mut impl Host,
  waiting: &mut console_program_response_times::Waiting,
) -> Result<Decided, Never> {
  let Ok(()) = hurried(turn, host);

  match (what_for, arguments.split_first()) {
    (Decided::None | Decided::Some, Some((program, _))) => {
      let Ok(()) = waiting.add_note(Note {
        name: "starting",
        said: program,
      });
    }
    (Decided::ToStart, _) | (_, None) => {}
  }

  Ok(Decided::ToStart)
}

fn hurried(turn: &mut Turn<'_>, host: &mut impl Host) -> Result<(), Never> {
  let Ok(at) = run_shared(monotonic_time(), host.monotonic());

  turn.hurrying.boost(at).run(host.power())
}

fn felt(what_for: Decided) -> Result<Decided, Never> {
  Ok(match what_for {
    Decided::None => Decided::Some,
    Decided::Some | Decided::ToStart => what_for,
  })
}

fn timed_out(what_for: Decided, waiting: console_program_response_times::Waiting) -> Result<(), Never> {
  match what_for {
    Decided::ToStart => LocalTiming::run(waiting.finish()),
    Decided::Some => LocalTiming::run(waiting.done_if_felt()),
    Decided::None => Ok(()),
  }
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
    let version = match version_from(self, metadata) {
      Ok(version) => version,
      Err(refresh) => return Ok(refresh),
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

fn version_from(
  version: &mut BindingVersion,
  metadata: std::io::Result<std::time::SystemTime>,
) -> Result<BindingVersion, BindingRefresh> {
  match metadata {
    Ok(when) => Ok(BindingVersion::Modified(when)),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(BindingVersion::Absent),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        *version = BindingVersion::Absent;

        Err(BindingRefresh::Failed(fault))
      }
    },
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
      Some(at) => self.give_native(wanted, at),
      None => self.give_hyprctl(wanted, compositor),
    }
  }

  fn give_native(&mut self, wanted: Vec<KeyBinding>, at: PathBuf) -> Result<(), Never> {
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

    Ok(())
  }

  fn give_hyprctl(
    &mut self,
    wanted: Vec<KeyBinding>,
    compositor: &mut impl Connection,
  ) -> Result<(), Never> {
    let Ok(holding) = binds::current_binds_with().run(compositor);
    let Ok(()) = said_holding(&holding);
    let Ok(standing) = binds::compare(&wanted, &holding);
    let Ok(()) = said_standing(standing, &wanted);
    let Ok(sent) = binds::commands_to_send(&wanted, &self.handed, &holding);
    let Ok(went) = binds::send(&sent).run(compositor);
    let Ok(()) = said_went(went);

    self.handed = wanted;

    Ok(())
  }

  fn look(&mut self, turning: &mut Turning, host: &mut impl Host) -> Result<(), Unscrolled> {
    match &mut self.watch {
      BindingWatch::DefaultsApplied => Ok(()),
      BindingWatch::DefaultsPending => self.look_defaults(host),
      BindingWatch::File { .. } => self.look_file(turning, host),
    }
  }

  fn look_defaults(&mut self, host: &mut impl Host) -> Result<(), Unscrolled> {
    self.watch = BindingWatch::DefaultsApplied;
    let Ok(ours) = Table::ours();
    let Ok(()) = self.hand_over(&ours, host.compositor());

    Ok(())
  }

  fn look_file(&mut self, turning: &mut Turning, host: &mut impl Host) -> Result<(), Unscrolled> {
    let refreshed = file_refresh(&mut self.watch, host)?;
    let at = match refreshed {
      FileLook::Unchanged => return Ok(()),
      FileLook::Read(at) => at,
    };
    self.read_jobs(turning, host, &at)
  }

  fn read_jobs(
    &mut self,
    turning: &mut Turning,
    host: &mut impl Host,
    at: &Path,
  ) -> Result<(), Unscrolled> {
    let said = said_file(at, host)?;

    match console_input_bindings::moved::Tasks::read(&said) {
      Ok(jobs) => self.took_jobs(turning, host, at, jobs),
      Err(fault) => {
        eprintln!("controller-desktop: {}: {fault}", at.display());

        Ok(())
      }
    }
  }

  fn took_jobs(
    &mut self,
    turning: &mut Turning,
    host: &mut impl Host,
    at: &Path,
    jobs: console_input_bindings::moved::Tasks,
  ) -> Result<(), Unscrolled> {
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

    Ok(())
  }
}

enum FileLook {
  Unchanged,
  Read(PathBuf),
}

fn file_refresh(watch: &mut BindingWatch, host: &mut impl Host) -> Result<FileLook, Unscrolled> {
  match watch {
    BindingWatch::File { at, observed } => {
      let metadata = console_operating_system_atomic_writes::filesystem::metadata(at.as_path())
        .run(host.files())
        .and_then(|held| held.modified());
      let Ok(refresh) = observed.observe(metadata);

      match refresh {
        BindingRefresh::Unchanged => Ok(FileLook::Unchanged),
        BindingRefresh::Read => Ok(FileLook::Read(at.clone())),
        BindingRefresh::Failed(fault) => Err(Unscrolled::Read(at.clone(), fault)),
      }
    }
    BindingWatch::DefaultsPending | BindingWatch::DefaultsApplied => Ok(FileLook::Unchanged),
  }
}

fn said_file(at: &Path, host: &mut impl Host) -> Result<String, Unscrolled> {
  let Ok(held) = console_operating_system_atomic_writes::read(at).run(host.files());

  match held {
    Stored::Text(said) => Ok(said),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(fault) => Err(Unscrolled::Parse(at.to_path_buf(), fault)),
  }
}

fn said_holding(holding: &binds::Holding) -> Result<(), Never> {
  match holding {
    binds::Holding::These(_) => {}
    binds::Holding::HyprctlError(fault) => {
      eprintln!("controller-desktop: what keys it is holding: {fault}");
    }
  }

  Ok(())
}

fn said_standing(standing: binds::Standing, bindings: &[KeyBinding]) -> Result<(), Never> {
  match standing.missing {
    0 => {}
    many => eprintln!(
      "controller-desktop: handing over {many} of {} keys the compositor is not holding",
      bindings.len()
    ),
  }

  match standing.over {
    0 => {}
    many => eprintln!(
      "controller-desktop: the compositor was holding {many} of these keys more than once, so \
               one press was running the job that many times; they are back to one each"
    ),
  }

  Ok(())
}

fn said_went(went: binds::Went) -> Result<(), Never> {
  match went {
    binds::Went::Through => {}
    binds::Went::Nowhere => {
      eprintln!("controller-desktop: some of the keys were refused, and those do nothing");
    }
  }

  Ok(())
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

fn session_events() -> Result<Option<Fiber<Subscriptions, (), Never>>, Never> {
  let Ok(mut settings) = preferences::Session::read();
  let Ok(mut groups) = preferences::groups();
  groups.push(EventGroup::Compositor);
  let Ok(subscriber) = subscription::LocalSubscriptions::run(subscription::connect(&groups));
  let Ok((stop, received)) = subscriber.split();
  let started = LocalThreads::run(Fiber::start(stop, move || {
    let mut compositor = console_compositor::LocalCompositor::default();
    let Ok(open) = open_now(&mut compositor);
    let Ok(mut placed) = console_input_controller::closing::workspaces_by_window(&open);

    for event in received.iter() {
      let Ok(()) = session_change(&event, &mut settings, &mut compositor, &mut placed);
    }

    Exit::Success(())
  }));

  Ok(match started {
    Ok(worker) => Some(worker),
    Err(fault) => {
      console_core_logging::warn!("controller-desktop: could not watch session changes: {fault}");
      None
    }
  })
}

fn session_change(
  event: &Received,
  settings: &mut preferences::Session,
  compositor: &mut impl Connection,
  placed: &mut BTreeMap<String, i64>,
) -> Result<(), Never> {
  match event {
    Received::Event(Change {
      event_group: EventGroup::Default(key),
      ..
    }) => settings.changed(key, compositor),
    Received::Connected => {
      let Ok(()) = settings.reconnected(compositor);
      followed(event, compositor, placed)
    }
    Received::Event(_) => followed(event, compositor, placed),
  }
}

fn followed(
  event: &Received,
  compositor: &mut impl Connection,
  placed: &mut BTreeMap<String, i64>,
) -> Result<(), Never> {
  let Ok(stirred) = stirred_of(event);

  match stirred {
    CompositorEvent::WindowClosed(address) => closed_window(compositor, placed, address),
    CompositorEvent::WindowOpened(_) | CompositorEvent::WindowMoved => {
      restirred(compositor, placed)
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
    | CompositorEvent::Ignored => Ok(()),
  }
}

fn stirred_of(event: &Received) -> Result<CompositorEvent, Never> {
  Ok(match event {
    Received::Connected => CompositorEvent::WindowMoved,
    Received::Event(change) => {
      let Ok(stirred) = console_compositor::events::read(&change.text);

      stirred
    }
  })
}

fn closed_window(
  compositor: &mut impl Connection,
  placed: &mut BTreeMap<String, i64>,
  address: String,
) -> Result<(), Never> {
  let Ok(open) = open_now(compositor);
  let Ok(front) = front_now(compositor);
  let Ok(to) = console_input_controller::closing::goes_to(
    placed.get(&address).copied(),
    front,
    &open,
    &address,
  );
  let Ok(()) = moved_front(compositor, to);
  let Ok(now) = console_input_controller::closing::workspaces_by_window(&open);

  *placed = now;

  Ok(())
}

fn moved_front(compositor: &mut impl Connection, to: Option<i64>) -> Result<(), Never> {
  match to {
    Some(id) => dispatch(
      CompositorAction::MoveWorkspace {
        target: WorkspaceTarget::Number(id),
        carrying: Payload::None,
      },
      compositor,
    ),
    None => Ok(()),
  }
}

fn restirred(
  compositor: &mut impl Connection,
  placed: &mut BTreeMap<String, i64>,
) -> Result<(), Never> {
  let Ok(open) = open_now(compositor);
  let Ok(now) = console_input_controller::closing::workspaces_by_window(&open);

  *placed = now;

  Ok(())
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
  Ok(match console_device_visibility::in_front().run(compositor) {
    Ok(focused) => focused,
    Err(_the_compositor_would_not_say_which_window_is_in_front) => Focused::SomethingElse,
  })
}

fn look(turning: &mut Turning, host: &mut impl Host) -> Result<Vec<effect::Effect>, Unscrolled> {
  let screens = console_device_visibility::screens().run(host.compositor())?;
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
    let slot = match self.open.entry(path.to_owned()) {
      std::collections::btree_map::Entry::Occupied(_) => return Took::Acquired,
      std::collections::btree_map::Entry::Vacant(slot) => slot,
    };

    let opened = Device::open(Path::new(path))
      .run(self.input)
      .and_then(|device| {
        run_shared(Device::nonblocking(), &device)?;
        Ok(device)
      });

    match opened {
      Ok(device) => {
        slot.insert(device);
        Took::Acquired
      }
      Err(fault) => {
        eprintln!("controller-desktop: {path}: {fault}");
        Took::Denied
      }
    }
  }

  fn ranges(&self, path: &str) -> Ranges {
    match self.open.get(path) {
      Some(device) => {
        let Ok(ranges) = ranges_of(device);

        ranges
      }
      None => Ranges::default(),
    }
  }

  fn drain(&mut self, path: &str) -> Result<Vec<InputEvent>, Closed> {
    let arrived = match self.open.get_mut(path) {
      Some(device) => read_of(device),
      None => Err(Closed),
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

fn ranges_of(device: &Device) -> Result<Ranges, Never> {
  let Ok(told) = told_of(device);

  match told {
    Some(told_2) => {
      let Ok(ranges) = ranged(&told_2);

      Ok(ranges)
    }
    None => Ok(Ranges::default()),
  }
}

fn ranged(told: &BTreeMap<u16, (i32, i32)>) -> Result<Ranges, Never> {
  let Ok(thumbstick) = stick_of(told);
  let Ok(trigger) = trigger_of(told);

  Ok(Ranges {
    thumbstick,
    trigger,
  })
}

fn told_of(device: &Device) -> Result<Option<BTreeMap<u16, (i32, i32)>>, Never> {
  match run_shared(Device::absolute(), device) {
    Ok(states) => {
      let Ok(told) = filled(states);

      Ok(Some(told))
    }
    Err(_the_device_went_away) => Ok(None),
  }
}

fn filled(
  states: Vec<(AbsoluteAxisCode, console_operating_system::input::AbsInfo)>,
) -> Result<BTreeMap<u16, (i32, i32)>, Never> {
  let mut told: BTreeMap<u16, (i32, i32)> = BTreeMap::new();

  for (axis, information) in states {
    told.insert(axis.0, (information.minimum, information.maximum));
  }

  Ok(told)
}

fn stick_of(told: &BTreeMap<u16, (i32, i32)>) -> Result<Range, Never> {
  for axis in [AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY] {
    let (low, high) = match told.get(&axis.0).copied() {
      Some(limits) => limits,
      None => continue,
    };

    match high.cmp(&low) {
      std::cmp::Ordering::Greater => return Ok(Range { low, high }),
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    }
  }

  Ok(Ranges::default().thumbstick)
}

fn trigger_of(told: &BTreeMap<u16, (i32, i32)>) -> Result<(i32, i32), Never> {
  Ok(match told.get(&AbsoluteAxisCode::ABS_Z.0).copied() {
    Some(trigger) => trigger,
    None => Ranges::default().trigger,
  })
}

fn read_of(device: &mut Device) -> Result<Vec<InputEvent>, Closed> {
  match Device::read_events().run(device) {
    Ok(arrived) => Ok(arrived),
    Err(fault) => blocked_or_closed(fault),
  }
}

fn blocked_or_closed(fault: std::io::Error) -> Result<Vec<InputEvent>, Closed> {
  match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
    ::core::cmp::Ordering::Equal => Ok(Vec::new()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Closed),
  }
}

fn device_paths(
  places: &mut impl console_device_locations::Locations,
) -> Result<BTreeMap<From, String>, Never> {
  let mut out = BTreeMap::new();

  for which in READ {
    let Ok(told) = path_from_environment(which).run(places);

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
    match was.get(path.as_str()) {
      Some(_) => continue,
      None => {
        let Ok(name) = which.said();
        eprintln!("controller-desktop: reading the {name} at {path}");
      }
    }
  }

  for (which, path) in holding.iter() {
    match is.get(path.as_str()) {
      Some(_) => continue,
      None => {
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
  received: Option<Duration>,
) -> Result<Option<Detached>, Never> {
  match what {
    effect::Effect::Frame(frame) => performed_frame(frame, out),
    effect::Effect::Run(arguments) => {
      let Ok(stamp) = match received {
        Some(_) => Ok(received),
        None => LocalTiming::run(console_program_response_times::monotonic_now()),
      };
      run(arguments, stamp, host.systemd())
    }
    effect::Effect::Dispatch(action) => {
      let Ok(()) = dispatch(*action, host.compositor());

      Ok(None)
    }
    effect::Effect::Tell(said) => performed_tell(*said),
    effect::Effect::Input(notice) => {
      let Ok(()) = input_notice(notice, saying);
      Ok(None)
    }
  }
}

fn input_notice(notice: &effect::InputNotice, saying: &Sender) -> Result<(), Never> {
  match notice {
    effect::InputNotice::Using(on) => saying.using(*on),
    effect::InputNotice::Reconnected(back) => reconnected(*back),
  }
}

fn performed_frame(
  frame: &[effect::Output],
  out: &mut VirtualDevice,
) -> Result<Option<Detached>, Never> {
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

fn performed_tell(said: console_input_home_screen::PadInput) -> Result<Option<Detached>, Never> {
  match console_input_home_screen::send_to_home(said) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: the home screen was not told: {fault}"),
  }

  Ok(None)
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

  let Ok(mut waiting) = LocalTiming::run(console_program_response_times::Waiting::here(Wait {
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

    match LocalFiles::run(console_input_bindings::active::remember(home, on)) {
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

fn run(
  arguments: &[String],
  received: Option<Duration>,
  manager: &mut impl systemd::Service,
) -> Result<Option<Detached>, Never> {
  let (program, rest) = match arguments.split_first() {
    Some(words) => words,
    None => return Ok(None),
  };
  let Ok(toggled) = toggled_keyboard(program, rest);

  match toggled {
    KeyboardToggle::Done => return Ok(None),
    KeyboardToggle::Launch => {}
  }

  let Ok(focused) = opened_or_focused(program, rest, received);

  match focused {
    ApplicationFocus::Focused => Ok(None),
    ApplicationFocus::LaunchNeeded => {
      eprintln!("controller-desktop: {}", arguments.join(" "));
      launched(program, rest, received, manager)
    }
  }
}

enum KeyboardToggle {
  Done,
  Launch,
}

fn toggled_keyboard(program: &str, rest: &[String]) -> Result<KeyboardToggle, Never> {
  let Ok(keyboard) = InternalProgram::KeyboardToggle.name();
  let Ok(keyboard_path) = InternalProgram::KeyboardToggle.path();

  match (
    Equality::from([&keyboard, &keyboard_path].contains(&&program)),
    rest,
  ) {
    (Equality::Equal, []) => toggled_now(),
    (Equality::Equal, [_, ..]) | (Equality::Unequal, _) => Ok(KeyboardToggle::Launch),
  }
}

fn toggled_now() -> Result<KeyboardToggle, Never> {
  Ok(
    match console_input_alphabets::keyboard_socket::LocalKeyboardSocket::run(
      console_input_alphabets::keyboard_socket::toggle(),
    ) {
      Ok(()) => KeyboardToggle::Done,
      Err(fault) => {
        console_core_logging::debug!("toggling the keyboard through its launcher: {fault}");

        KeyboardToggle::Launch
      }
    },
  )
}

fn opened_or_focused(
  program: &str,
  rest: &[String],
  received: Option<Duration>,
) -> Result<ApplicationFocus, Never> {
  let Ok(panel) = console_panel_user_interface::handoff::resident_panel(program, rest);

  match panel {
    None => {}
    Some(who) => match console_panel_user_interface::handoff::LocalHandoff::run(
      console_panel_user_interface::handoff::request_resident_at((who, "pad"), rest, received),
    ) {
      Ok(_request) => return Ok(ApplicationFocus::Focused),
      Err(fault) => console_core_logging::debug!("opening {who} through its launcher: {fault}"),
    },
  }

  console_panel_user_interface::running::focus_open_application(program, rest)
}

fn shortcut_command(
  program: &str,
  rest: &[String],
  manager: &mut impl systemd::Service,
) -> Result<std::process::Command, Never> {
  const VOLUME: &str = {
    let Ok(path) = InternalProgram::Volume.path();
    path
  };
  const BRIGHTNESS: &str = {
    let Ok(path) = InternalProgram::Brightness.path();
    path
  };
  const HOTKEY: &str = {
    let Ok(path) = InternalProgram::Hotkey.path();
    path
  };

  match program {
    VOLUME | BRIGHTNESS | HOTKEY => {
      let Ok(mut command) = console_device_external_programs::command_for(program);
      command.args(rest);

      return Ok(command);
    }
    _application => {}
  }

  let Ok((_wrapped, command)) =
    systemd::command_in_a_scope_of_its_own(None, program.as_ref(), rest).run(manager);

  Ok(command)
}

fn launched(
  program: &str,
  rest: &[String],
  received: Option<Duration>,
  manager: &mut impl systemd::Service,
) -> Result<Option<Detached>, Never> {
  let Ok(mut starting) = shortcut_command(program, rest, manager);
  starting.stdout(Stdio::null()).stderr(Stdio::inherit());
  let Ok(()) = console_program_response_times::pressed_at(&mut starting, "pad", received);

  let started = console_program_lifetime::Effect::run(let_go(), &mut starting);

  Ok(match started {
    Ok(child) => Some(child),
    Err(fault) => {
      eprintln!("controller-desktop: cannot run {program}: {fault}");
      None
    }
  })
}

#[cfg(test)]
mod shortcut_tests {
  use super::*;
  use actions::{Action, ButtonPress};
  use console_device_external_programs::{Installed, Program};
  use std::process::{Command, ExitStatus};

  struct Manager(systemd::Scopes);

  impl systemd::Service for Manager {
    fn application_scopes(&mut self) -> Result<systemd::Scopes, Never> {
      Ok(self.0)
    }

    fn runtime(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(None)
    }

    fn invocation(&mut self) -> io::Result<String> {
      Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    fn installed(&mut self, _: Program) -> Result<Installed, Never> {
      Ok(Installed::No)
    }

    fn status(&mut self, _: &mut Command) -> io::Result<ExitStatus> {
      Err(io::Error::from(io::ErrorKind::Unsupported))
    }
  }

  #[derive(Debug)]
  enum Missing {
    Launch,
    Program,
  }

  fn command(action: Action, scopes: systemd::Scopes) -> Result<Command, Missing> {
    let Ok(pressed) = action.does(ButtonPress::Down);
    let words = match pressed {
      Some(effect::Effect::Run(words)) => words,
      Some(
        effect::Effect::Dispatch(_)
        | effect::Effect::Frame(_)
        | effect::Effect::Tell(_)
        | effect::Effect::Input(_),
      )
      | None => return Err(Missing::Launch),
    };
    let (program, rest) = words.split_first().ok_or(Missing::Program)?;
    let Ok(command) = shortcut_command(program, rest, &mut Manager(scopes));

    Ok(command)
  }

  #[test]
  fn shortcut_windows_outlive_a_controller_restart() -> Result<(), Missing> {
    for action in [
      Action::Terminal,
      Action::Browser,
      Action::Files,
      Action::Music,
    ] {
      let scoped = command(action, systemd::Scopes::Available)?;
      let direct = command(action, systemd::Scopes::Unavailable)?;
      assert_eq!(scoped.get_program(), "systemd-run");
      let words: Vec<_> = scoped.get_args().collect();
      let expected: Vec<_> = ["--user", "--scope", "--quiet", "--"]
        .map(std::ffi::OsStr::new)
        .into_iter()
        .chain(std::iter::once(direct.get_program()))
        .chain(direct.get_args())
        .collect();
      assert_eq!(words, expected);
    }

    let terminal = command(Action::Terminal, systemd::Scopes::Unavailable)?;
    let Ok(resume) = InternalProgram::Resume.path();
    assert_eq!(terminal.get_program(), resume);
    assert_eq!(terminal.get_args().collect::<Vec<_>>(), ["open-terminal"]);

    Ok(())
  }

  #[test]
  fn held_volume_and_brightness_keys_still_run_directly() -> Result<(), Missing> {
    for action in [Action::Louder, Action::Dimmer] {
      let direct = command(action, systemd::Scopes::Available)?;
      assert_ne!(direct.get_program(), "systemd-run");
    }

    Ok(())
  }
}
