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

use console_core_places::LocalPlaces;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::time::Duration;

use rustix::event::{Nsecs, PollFd, PollFlags, Secs, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::pipe::{PipeFlags, pipe_with};

use console_central_processing_unit_boost::{Boost, HighPowerMode, LocalBoost};
use console_compositor::events::CompositorEvent;
use console_core_atomic_writes::LocalFiles;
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
  CompositorAction, Effect, Payload, Reconnected, WorkspaceTarget,
};
use console_input_controller::finding::{DeviceInfo, describe};
use console_input_controller::mode::{Focused, Mode, WakeState};
use console_input_controller::reading::{From, POLL, Ranges, Wake};
use console_input_controller::turning::{Closed, Plugged, READ, Took, Turning};
use console_input_event_devices::{AbsoluteAxisCode, BusType, InputEvent, RelativeAxisCode};
use console_input_gamepad::axis::Range;
use console_operating_system_linux::input::{Device, InputId, Setup, Unmade, VirtualDevice};
use console_operating_system_linux::input::{LocalInput, run_shared};
use console_operating_system_linux::program_lifetime::SystemMonotonicClock;
use console_program_contract::EventGroup;
use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
use console_program_lifetime::{Detached, let_go};
use console_response_times::{LocalTiming, Note, Wait};

#[derive(Debug)]
enum Unscrolled {
  Read(PathBuf, std::io::Error),
  Parse(PathBuf, String),
  Onscreen(console_onscreen::Error),
  Unbuilt(Unmade),
  Unrung(rustix::io::Errno),
  Unwaited(rustix::io::Errno),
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
  let out = match published() {
    Ok(out) => out,
    Err(fault) => {
      eprintln!("controller-desktop: {fault}");
      return std::process::ExitCode::FAILURE;
    }
  };

  let (rung, ringing) = match pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK) {
    Ok(ends) => ends,
    Err(fault) => {
      eprintln!("controller-desktop: {}", Unscrolled::Unrung(fault));
      return std::process::ExitCode::FAILURE;
    }
  };

  let binds_ringing = match ringing.try_clone() {
    Ok(copy) => copy,
    Err(fault) => {
      eprintln!("controller-desktop: duplicating the wake pipe: {fault}");

      return std::process::ExitCode::FAILURE;
    }
  };

  let machine = Machine::default();
  let Ok(told) = device_paths();
  let Ok(mut turning) = Turning::pointed_at(told);

  let Ok(home) = LocalPlaces::run(console_core_places::home());
  let Ok(mut bound) = Bound::of(home.as_deref());
  let Ok(saying) = Sender::of(home.as_deref());

  let Ok(was) = match home.as_deref() {
    Some(home_2) => console_input_bindings::active::read(home_2),
    None => Ok(console_input_bindings::active::FIRST),
  };

  let Ok(()) = turning.held.using(was);
  let Ok(()) = saying.using(was);
  let Ok(()) = settle_language();

  match bound.look(&mut turning) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok((_watching, changed)) = subscribe(binds_ringing);
  let Ok((_reloading, reloaded)) = reloading(ringing);
  let Ok(_closing) = closing();
  let Ok(plugging) = plugging(bound.at.as_deref());
  let listening = Subscription { rung, plugging };

  match look(&mut turning) {
    Ok(_) => {}
    Err(fault) => eprintln!("controller-desktop: {fault}"),
  }

  let Ok(was_awake) = WakeState::detect();
  let Ok(hurrying) = LocalBoost::run(HighPowerMode::of(Path::new(
    console_central_processing_unit_boost::CPUS,
  )));
  let desktop = Desktop {
    out,
    machine,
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

  match console_core_iteration::iterate(desktop, |desktop_2| turned(desktop_2, &heard)) {
    Ok(ended) => ended,
    Err(endless) => {
      eprintln!("controller-desktop: {endless}");

      std::process::ExitCode::FAILURE
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Watcher {
  Subscriber,
  Gone,
}

struct Desktop {
  out: VirtualDevice,
  machine: Machine,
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

  let Ok(awake) = WakeState::detect();

  let woke = awake != desktop.was_awake;
  desktop.was_awake = awake;

  match ::core::primitive::bool::then_some(word == Event::Came || woke, ()) {
    ::core::option::Option::Some(()) => {
      heard.changed.try_iter().for_each(|()| {});

      match look(&mut desktop.turning) {
        Ok(letting_go) => {
          for what in &letting_go {
            let Ok(started) = perform(what, &mut desktop.out, heard.saying);

            desktop.running.extend(started);
          }
        }
        Err(fault) => eprintln!("controller-desktop: {fault}"),
      }
    }
    ::core::option::Option::None => {}
  }

  match desktop.bound.look(&mut desktop.turning) {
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

      let Ok(()) = desktop.bound.again();
    }
    Event::None | Event::Closed => {}
  }

  let Ok(()) = handle_turn(Turn {
    turning: &mut desktop.turning,
    machine: &mut desktop.machine,
    hurrying: &mut desktop.hurrying,
    out: &mut desktop.out,
    saying: heard.saying,
    running: &mut desktop.running,
  });

  let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
  let Ok(()) = LocalBoost::run(desktop.hurrying.settle(at));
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

  Ok(match wait(wake_2, &desktop.machine, heard.listening) {
    Ok(Plugging::Some) => {
      let Ok(()) = desktop.turning.hunt_now();

      Step::Again(desktop)
    }
    Ok(Plugging::None) => Step::Again(desktop),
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Plugging {
  Some,
  None,
}

fn wait(wake: Wake, machine: &Machine, listening: &Subscription) -> Result<Plugging, Unscrolled> {
  let patience = match wake {
    Wake::OnInput => None,
    Wake::Within(seconds) => {
      let long = match Duration::try_from_secs_f64(seconds) {
        Ok(long) => long,
        Err(_not_a_length) => Duration::ZERO,
      };
      let Ok(tv_sec) = console_core_number_conversion::fitted::<u64, Secs>(long.as_secs());
      let Ok(tv_nsec) = console_core_number_conversion::fitted::<u32, Nsecs>(long.subsec_nanos());

      Some(Timespec { tv_sec, tv_nsec })
    }
  };

  let mut watch = vec![PollFd::new(&listening.rung, PollFlags::IN)];

  watch.extend(
    listening
      .plugging
      .iter()
      .map(|plugging| PollFd::new(plugging, PollFlags::IN)),
  );
  watch.extend(
    machine
      .open
      .values()
      .map(|device| PollFd::new(device, PollFlags::IN)),
  );

  match poll(&mut watch, patience.as_ref()) {
    Ok(_ready) => {}
    Err(rustix::io::Errno::INTR) => return Ok(Plugging::None),
    Err(fault) => return Err(Unscrolled::Unwaited(fault)),
  }

  let Ok(_rung) = emptied(&listening.rung);

  Ok(match &listening.plugging {
    Some(plugging) => {
      let Ok(heard) = emptied(plugging);

      heard
    }
    None => Plugging::None,
  })
}

fn emptied(from: &OwnedFd) -> Result<Plugging, Never> {
  let ended =
    console_core_iteration::iterate(([0_u8; 4096], Plugging::None), |(mut room, heard)| {
      Ok(match rustix::io::read(from, &mut room) {
        Ok(0) => Step::Halt(heard),
        Err(_the_read_failed) => Step::Halt(heard),
        Ok(_) => Step::Again((room, Plugging::Some)),
      })
    });

  Ok(match ended {
    Ok(heard) => heard,
    Err(_endless) => Plugging::None,
  })
}

fn plugging(bindings: Option<&Path>) -> Result<Option<OwnedFd>, Never> {
  let listening = match inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK) {
    Ok(listening) => listening,
    Err(fault) => {
      eprintln!(
        "controller-desktop: nothing plugged in will be looked for until something is pressed: {fault}"
      );

      return Ok(None);
    }
  };

  let input = console_operating_system_linux::input::device::INPUT;

  match inotify::add_watch(&listening, input, WatchFlags::CREATE | WatchFlags::ATTRIB) {
    Ok(_) => {}
    Err(fault) => eprintln!("controller-desktop: {input}: {fault}"),
  }

  let folder = bindings.and_then(Path::parent);
  let written =
    WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE | WatchFlags::DELETE;

  match folder.map(|folder_2| (folder_2, inotify::add_watch(&listening, folder_2, written))) {
    Some((_, Ok(_))) | None => {}
    Some((folder_3, Err(fault))) => eprintln!(
      "controller-desktop: {}: {fault}; the bindings are read again at the next press",
      folder_3.display()
    ),
  }

  Ok(Some(listening))
}

#[must_use]
fn ring(say: &SyncSender<()>, ringing: &OwnedFd) -> Result<Delivery, Never> {
  Ok(match say.try_send(()) {
    Ok(()) => {
      let _already_ringing = rustix::io::write(ringing, &[1]);
      Delivery::Sent
    }
    Err(TrySendError::Full(())) => Delivery::Sent,
    Err(TrySendError::Disconnected(())) => Delivery::Closed,
  })
}

struct Turn<'a> {
  turning: &'a mut Turning,
  machine: &'a mut Machine,
  hurrying: &'a mut HighPowerMode,
  out: &'a mut VirtualDevice,
  saying: &'a Sender,
  running: &'a mut Vec<Detached>,
}

fn handle_turn(turn: Turn<'_>) -> Result<(), Never> {
  let Ok(mut waiting) = LocalTiming::run(console_response_times::Waiting::here(Wait {
    who: "controller",
    what: "press",
  }));

  let Ok(now) = clock::now();
  let Ok(decided) = turn.turning.turn(turn.machine, now);
  let mut what_for = Decided::None;

  let Ok(()) = LocalTiming::run(waiting.mark("deciding"));

  for what in decided {
    match &what {
      Effect::Run(arguments) => {
        let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
        let Ok(()) = LocalBoost::run(turn.hurrying.boost(at));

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
      Effect::Dispatch(_) => {
        let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
        let Ok(()) = LocalBoost::run(turn.hurrying.boost(at));

        what_for = Decided::ToStart;
      }
      Effect::Reconnected(_) => {}
      Effect::Frame(_) | Effect::Tell(_) | Effect::Using(_) => {
        what_for = match what_for {
          Decided::None => Decided::Some,
          Decided::Some | Decided::ToStart => what_for,
        }
      }
    }

    let Ok(started) = perform(&what, turn.out, turn.saying);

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

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "`read` is whether the bindings have ever been looked for and `written` is when the file last changed; a home with no bindings file is read and has no time, which is the pair saying two different things rather than one twice"
  )
)]
struct Bound {
  at: Option<PathBuf>,
  written: Option<std::time::SystemTime>,
  read: bool,
  handed: Vec<KeyBinding>,
}

impl Bound {
  fn of(home: Option<&Path>) -> Result<Self, Never> {
    let at = match home {
      Some(home_2) => {
        let Ok(at) = console_input_bindings::moved::path_in(home_2);

        Some(at)
      }
      None => None,
    };

    Ok(Self {
      at,
      written: None,
      read: false,
      handed: Vec::new(),
    })
  }

  fn hand_over(&mut self, table: &Table) -> Result<(), Never> {
    let Ok(wanted) = binds::desired_binds(table);

    self.give(wanted)
  }

  fn again(&mut self) -> Result<(), Never> {
    let wanted = self.handed.clone();

    self.give(wanted)
  }

  fn give(&mut self, wanted: Vec<KeyBinding>) -> Result<(), Never> {
    let Ok(holding) = binds::current_binds();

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
    let Ok(went) = binds::send(&sent);

    match went {
      binds::Went::Through => {}
      binds::Went::Nowhere => {
        eprintln!("controller-desktop: some of the keys were refused, and those do nothing");
      }
    }

    self.handed = wanted;

    Ok(())
  }

  fn look(&mut self, turning: &mut Turning) -> Result<(), Unscrolled> {
    let at = match &self.at {
      Some(at) => at.clone(),
      None => {
        match ::core::primitive::bool::then_some(self.read, ()) {
          ::core::option::Option::Some(()) => return Ok(()),
          ::core::option::Option::None => {}
        }

        self.read = true;

        let Ok(ours) = Table::ours();
        let Ok(()) = self.hand_over(&ours);

        return Ok(());
      }
    };

    let written = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(&at),
    )
    .and_then(|held| held.modified())
    {
      Ok(when) => Some(when),
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => None,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          self.written = None;
          self.read = true;

          return Err(Unscrolled::Read(at, fault));
        }
      },
    };

    match ::core::primitive::bool::then_some(self.read && written == self.written, ()) {
      ::core::option::Option::Some(()) => return Ok(()),
      ::core::option::Option::None => {}
    }

    self.written = written;
    self.read = true;

    let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(&at));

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
        let Ok(()) = self.hand_over(&table);
        let Ok(()) = turning.bound_by(table);
      }
      Err(fault) => eprintln!("controller-desktop: {}: {fault}", at.display()),
    }

    Ok(())
  }
}

fn subscribe(ringing: OwnedFd) -> Result<(Subscriptions, Receiver<()>), Never> {
  let (say, heard) = sync_channel(1);
  let Ok(subscription) = again::layers_with(move || {
    let Ok(delivery) = ring(&say, &ringing);

    delivery
  });

  Ok((subscription, heard))
}

fn reloading(ringing: OwnedFd) -> Result<(Subscriptions, Receiver<()>), Never> {
  let (say, heard) = sync_channel(1);
  let Ok(subscription) = again::about_with(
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
  );

  Ok((subscription, heard))
}

fn closing() -> Result<Option<Fiber<Subscriptions, (), Never>>, Never> {
  let Ok(subscriber) =
    subscription::LocalSubscriptions::run(subscription::connect(&[EventGroup::Compositor]));
  let Ok((stop, received)) = subscriber.split();
  let started = LocalThreads::run(Fiber::start(stop, move || {
    let Ok(open) = open_now();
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
          let Ok(open_2) = open_now();
          let Ok(front) = front_now();
          let Ok(to) = console_input_controller::closing::goes_to(
            placed.get(&address).copied(),
            front,
            &open_2,
            &address,
          );

          match to {
            Some(id) => {
              let Ok(()) = dispatch(CompositorAction::MoveWorkspace {
                target: WorkspaceTarget::Number(id),
                carrying: Payload::None,
              });
            }
            None => {}
          }

          let Ok(now) = console_input_controller::closing::workspaces_by_window(&open_2);

          placed = now;
        }
        CompositorEvent::WindowOpened(_) | CompositorEvent::WindowMoved => {
          let Ok(open_3) = open_now();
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

fn open_now() -> Result<Vec<console_compositor::Window>, Never> {
  Ok(
    match console_compositor::LocalCompositor::run(console_compositor::ask(
      console_compositor::Clients,
    )) {
      Ok(open) => open,
      Err(fault) => {
        eprintln!("controller-desktop: {fault}");

        Vec::new()
      }
    },
  )
}

fn front_now() -> Result<Option<i64>, Never> {
  Ok(
    match console_compositor::LocalCompositor::run(console_compositor::ask(
      console_compositor::ActiveWorkspace,
    )) {
      Ok(front) => front.map(|workspace| workspace.id),
      Err(_the_compositor_would_not_say_which_one_is_in_front) => None,
    },
  )
}

fn focused_now() -> Result<Focused, Never> {
  Ok(
    match console_compositor::LocalCompositor::run(console_onscreen::in_front()) {
      Ok(focused) => focused,
      Err(_the_compositor_would_not_say_which_window_is_in_front) => Focused::SomethingElse,
    },
  )
}

fn look(turning: &mut Turning) -> Result<Vec<Effect>, Unscrolled> {
  let screens = console_compositor::LocalCompositor::run(console_onscreen::screens())?;
  let Ok(awake) = WakeState::detect();

  let Ok(focused) = focused_now();
  let Ok(mode) = Mode::detect(&screens, awake, focused);
  let was = turning.held.mode;

  match ::core::primitive::bool::then_some(was == mode, ()) {
    ::core::option::Option::Some(()) => {}
    ::core::option::Option::None => {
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

#[derive(Default)]
struct Machine {
  open: BTreeMap<String, Device>,
}

impl Plugged for Machine {
  fn every(&self) -> Vec<DeviceInfo> {
    let Ok(every) = LocalInput::run(Device::every());

    every
      .iter()
      .map(|device| {
        let Ok(information) = describe(&device.path.display().to_string(), device);

        information
      })
      .collect()
  }

  fn open(&mut self, path: &str) -> Took {
    match ::core::primitive::bool::then_some(self.open.contains_key(path), ()) {
      ::core::option::Option::Some(()) => return Took::Acquired,
      ::core::option::Option::None => {}
    }

    let opened = LocalInput::run(Device::open(Path::new(path))).and_then(|device| {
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

    let arrived = match console_operating_system_linux::Effect::run(Device::read_events(), device)
    {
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

fn device_paths() -> Result<BTreeMap<From, String>, Never> {
  let mut out = BTreeMap::new();

  for which in READ {
    let Ok(told) = console_core_places::LocalPlaces::run(which.path_from_environment());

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
    match ::core::primitive::bool::then_some(was.contains(path.as_str()), ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => {
        let Ok(name) = which.said();

        eprintln!("controller-desktop: reading the {name} at {path}");
      }
    }
  }

  for (which, path) in holding.iter() {
    match ::core::primitive::bool::then_some(is.contains(path.as_str()), ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => {
        let Ok(name) = which.said();

        eprintln!("controller-desktop: the {name} at {path} has gone");
      }
    }
  }

  *holding = now;

  Ok(())
}

fn published() -> Result<VirtualDevice, Unscrolled> {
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

  LocalInput::run(VirtualDevice::create(&setup)).map_err(Unscrolled::Unbuilt)
}

fn perform(
  what: &Effect,
  out: &mut VirtualDevice,
  saying: &Sender,
) -> Result<Option<Detached>, Never> {
  match what {
    Effect::Frame(frame) => {
      let events: Vec<InputEvent> = frame
        .iter()
        .map(|written| InputEvent {
          kind: written.kind,
          code: written.code,
          value: written.value,
        })
        .collect();

      match console_operating_system_linux::Effect::run(VirtualDevice::emit(&events), out) {
        Ok(()) => {}
        Err(fault) => eprintln!("controller-desktop: nothing came out: {fault}"),
      }

      Ok(None)
    }
    Effect::Run(arguments) => run(arguments),
    Effect::Dispatch(action) => {
      let Ok(()) = dispatch(*action);

      Ok(None)
    }
    Effect::Tell(said) => {
      match console_onscreen::send_to_home(*said) {
        Ok(()) => {}
        Err(fault) => eprintln!("controller-desktop: the home screen was not told: {fault}"),
      }

      Ok(None)
    }
    Effect::Using(on) => {
      let Ok(()) = saying.using(*on);

      Ok(None)
    }
    Effect::Reconnected(back) => {
      let Ok(()) = reconnected(*back);

      Ok(None)
    }
  }
}

fn dispatch(action: CompositorAction) -> Result<(), Never> {
  let Ok(taken) = console_compositor::LocalCompositor::run(action.dispatch());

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

  match ((program == keyboard || program == keyboard_path) && rest.is_empty()).then_some(()) {
    Some(()) => match console_input_alphabets::keyboard_socket::LocalKeyboardSocket::run(
      console_input_alphabets::keyboard_socket::toggle(),
    ) {
      Ok(()) => return Ok(None),
      Err(fault) => {
        console_core_logging::debug!("toggling the keyboard through its launcher: {fault}");
      }
    },
    None => {}
  }

  let Ok(panel) = resident_panel(program);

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

  eprintln!("controller-desktop: {}", arguments.join(" "));
  let mut starting = Command::new(program);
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

fn resident_panel(program: &str) -> Result<Option<&'static str>, Never> {
  let routes = [
    (InternalProgram::Launcher, "launcher"),
    (InternalProgram::SettingsPanel, "settings-panel"),
    (InternalProgram::MappingPanel, "mapping-panel"),
    (InternalProgram::NotificationsPanel, "notifications-panel"),
    (InternalProgram::Clipboard, "console-clipboard"),
    (InternalProgram::TaskManager, "console-task-manager"),
  ];

  Ok(routes.into_iter().find_map(|(internal, panel)| {
    let Ok(name) = internal.name();
    let Ok(path) = internal.path();

    (program == name || program == path).then_some(panel)
  }))
}
