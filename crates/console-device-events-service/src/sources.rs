//! Where the words come from, one subscription each.
//!
//! The one that is left out is left out for a reason rather than for want of an
//! afternoon. A source is held on the first `listen` for its event group and
//! never before, so an event group no one is listening to costs nothing at all:
//! what decides whether one belongs here is whether the thing that says a
//! change has happened already exists as a program, not whether anyone is
//! asking yet. What an event group with no source does is say so on the journal
//! and hand out nothing, which is an event group that is quiet rather than a
//! pool that is broken.
//!
//! **`Units` has no source because nothing on this machine emits one.** systemd
//! sends `UnitNew`, `JobRemoved` and the rest only while some connection is
//! holding a `Subscribe` open, and a monitor sees what is sent rather than
//! asking for it -- so a `busctl monitor` here would sit watching a bus that
//! stays silent and report a machine where no unit ever changes, which is worse
//! than an event group that says it is quiet. What it wants is a connection
//! that subscribes and stays, and that is a program rather than a line in this
//! file.
//!
//! **`Path` is a folder, and the kernel is its source.** Every other event
//! group here is one watcher for the whole machine; a path is a watcher per
//! path, and that fits the same shape because an `EventGroup::Path` names its
//! folder: two folders are two event groups, held once each like any other.
//! The `path_changes` module relays changes from each watched folder.
//! Subscriptions require an absolute path.
//!
//! Nothing a program says is passed on. There was one event group a program
//! could publish on, a download finishing, and it was a program speaking for
//! the machine about one kind of change; the folder the download landed in says
//! the same thing now, for every kind of change and every program, and a pool
//! that took words from programs was a pool that had to decide which of them to
//! believe.
//!
//! Playback and inbox subscriptions receive service broadcasts on dedicated
//! session connections. Only the player observation or the filtered bell
//! summary crosses the relay. The same worker reconnects after bus loss.
//!
//! **Bluetooth is a connection of the pool's own, like the compositor.** It
//! was `gdbus monitor --dest org.bluez`, because `busctl --system monitor`
//! asks the bus to make it a monitor and the system bus answers that for root
//! alone, and gdbus asked for nothing so large: an ordinary match for the
//! signals one name sends, which any connection may add. That is still what
//! is asked -- `console-bus-freedesktop` adds the same match itself now -- and `bluetooth`
//! reads each signal as the message it is rather than as gdbus's printing of
//! it, which is also where the last of the narrowing happens: a match rule
//! cannot say which keys a changed dictionary holds.
//!
//! **The Wi-Fi is NetworkManager's scan signals on the system bus.**
//! `nmcli monitor` is `Network`, and it says a device connected and never how
//! strong anything is. What the bus says that it does not is every access
//! point's strength and the moment a scan finished, which is when a list of
//! what is in range is new. The Wi-Fi group sends a scan completion separately
//! so the bar's `Network` subscription can keep updating connection state.
//!
//! **The battery is the kernel's `power_supply` uevents, which is a netlink
//! socket.** `udevadm monitor` on the subsystem rather than on a name, because
//! what changes when this device is plugged in is a USB-C supply one day and
//! the adapter another. It is the one source here that is not a socket in the
//! runtime directory or a bus, and so the one that asked the unit for
//! `AF_NETLINK`, which is a socket to the kernel and still no way off this
//! machine. UPower would have said the same thing on the bus, and it is not in
//! `[packages]`: a daemon installed so that one line could be read from it is a
//! daemon polling the battery so that nothing here has to, which is what the
//! bar's tick already is.
//!
//! **A source that is someone else's program is started `alongside`.** The
//! pool is the only thing holding it, so it dies when the pool does -- by a
//! death signal and by a drop, because a pool that was killed outright must not
//! leave a `pactl subscribe` behind it. Leaving one behind is the exact fault
//! this crate exists to end, and it would be a poor joke to commit it here.
//!
//! A pool connection can outlive its hardware monitor. Invalidate the reading
//! at each edge of a gap. Subscribers might reject the first real event,
//! and a silent monitor might never send one. On retry, allow a short time
//! for immediate EOF before asking for a snapshot of a quiet source.
//!
//! **What a source says is not read.** `pactl subscribe` writes a line per
//! event and the line is passed on whole; whoever asked for `Sound` is the one
//! that knows a sink from a source, and the pool that decided would be
//! deciding for every listener at once.
//!
//! What the sound was watched doing, under the unit's own confinement rather
//! than in a shell. `PrivateDevices=yes` and `RestrictAddressFamilies=AF_UNIX`
//! do not stop it: `pactl` reaches the server over a socket in the runtime
//! directory and never opens `/dev/snd`, so the sandbox the pool already had
//! is the sandbox this runs in. Killed outright it is started again and
//! whoever was listening goes on hearing without reconnecting, because the
//! reaching-again is on this side of the pool rather than the far side. And a
//! pool killed with `-9` leaves nothing behind, which was the thing to check
//! rather than assume.

use console_core_effect_hosted::rate_limiter::SlidingWindow;
#[doc = "Uses no services."]
mod monitor;
pub(crate) mod resume;

use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use monitor::{Monitor, Observation, Work};
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader};
use std::ops::ControlFlow;
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Command, Stdio};
use std::sync::mpsc::SyncSender;

use console_compositor::LocalCompositor;
use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_effect_hosted::reconnect::{Round, reconnect};
use console_core_effect_hosted::{
  Cause, Clock, Defect, Exit, LiveClock, Recovery, Scope, Step, acquire_release,
  iterate_effect_with,
};
use console_core_never::Never;
use console_core_text_encodings::decode;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_bus_freedesktop::connection::Effect;
use console_bus_freedesktop::connection::{Bus, ConnectionError, SubscriptionFailure};
use console_bus_freedesktop::messages::Message;
use console_operating_system::latch::{self, Ready, Wakeups};
use console_operating_system::program_lifetime::{BoundToParent, alongside, read_line_until};
use console_operating_system::unix_stream::Transfer;
use console_program_contract::{Change, EventGroup};

use crate::serving::Publisher;

type Run = Box<dyn FnOnce() -> Exit<(), io::Error> + Send>;

pub struct Worker {
  stop: File,
  run: Run,
}

pub(crate) type Workers = Scope<File, (), io::Error, Origin>;

impl Worker {
  pub(crate) fn new(
    stop: File,
    run: impl FnOnce() -> Exit<(), io::Error> + Send + 'static,
  ) -> Result<Self, Never> {
    Ok(Self {
      stop,
      run: Box::new(run),
    })
  }

  pub(crate) fn fork_in(self, scope: &mut Workers, name: Origin) -> io::Result<()> {
    console_program_lifetime::threads::LocalThreads::run(
      scope.fork_scoped(name, self.stop, self.run),
    )
  }
}

pub(crate) type Attempt = Result<Round, Cause<io::Error>>;

#[derive(Debug)]
pub enum Origin {
  Group(EventGroup),
  Workspace,
  Resume,
}

impl fmt::Display for Origin {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Group(group) => write!(to, "{group:?}"),
      Self::Resume => to.write_str("resume"),
      Self::Workspace => to.write_str("workspace"),
    }
  }
}

pub enum Subscribed {
  Desktop,
  Yes,
  No,
  Worker(Worker),
  Hardware(Worker, LiveClock),
}

pub use console_device_events_client::bus::OBJECT as PLAYERS;

pub(crate) const SOURCE_FRAME_BYTES: u32 = 1 << 20;
const CHILD_CLEANUP_TIME: Duration = Duration::from_secs(1);

pub fn handed_to(
  waiting: Option<&SyncSender<Publisher>>,
  wanted: &EventGroup,
  event_group: &EventGroup,
  say: Publisher,
) -> io::Result<Subscribed> {
  Ok(match (event_group == wanted, waiting) {
    (true, Some(waiting_2)) => match waiting_2.send(say) {
      Ok(()) => Subscribed::Yes,
      Err(_nobody_waiting_any_more) => Subscribed::No,
    },
    (true, None) | (false, _) => Subscribed::No,
  })
}

pub trait SourceStarter {
  fn clock(&mut self) -> Result<LiveClock, Never>;

  fn subscribe(
    &mut self,
    clock: LiveClock,
    event_group: &EventGroup,
    say: Publisher,
  ) -> io::Result<Subscribed>;
}

pub struct LocalSources;

impl LocalSources {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl SourceStarter for LocalSources {
  fn clock(&mut self) -> Result<LiveClock, Never> {
    LiveClock::started()
  }

  fn subscribe(
    &mut self,
    clock: LiveClock,
    event_group: &EventGroup,
    say: Publisher,
  ) -> io::Result<Subscribed> {
    hold_with(clock, event_group, say)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn hold<Dependency: SourceStarter>(
  event_group: &EventGroup,
  say: Publisher,
) -> impl Effect<Subscribed, io::Error, Dependency> {
  move |sources: &mut Dependency| {
    let Ok(clock) = sources.clock();
    sources.subscribe(clock, event_group, say)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn hold_at<Dependency: SourceStarter>(
  clock: LiveClock,
  event_group: &EventGroup,
  say: Publisher,
) -> impl Effect<Subscribed, io::Error, Dependency> {
  move |sources: &mut Dependency| sources.subscribe(clock, event_group, say)
}

pub(crate) fn hold_with(
  clock: LiveClock,
  event_group: &EventGroup,
  say: Publisher,
) -> io::Result<Subscribed> {
  match event_group {
    EventGroup::Compositor => {
      use console_compositor::socket::Connection;
      match LocalCompositor::default().native_control() {
        Ok(Some(_)) => Ok(Subscribed::Desktop),
        Ok(None) => crate::compositor::start(
          clock,
          || LocalCompositor::run(console_device_visibility::events()),
          say,
        )
        .map(Subscribed::Worker),
      }
    }
    EventGroup::Default(_) => crate::defaults::preferences(clock, say),
    EventGroup::KeyboardShortcuts => crate::defaults::shortcuts(clock, say),
    EventGroup::Path(folder) => {
      let Ok(path) = console_operating_system::files::file_paths::decode(folder);
      watch_path(clock, path, say)
    }
    EventGroup::Sound
    | EventGroup::Network
    | EventGroup::Battery
    | EventGroup::Wifi
    | EventGroup::Bluetooth
    | EventGroup::Notifications
    | EventGroup::Player
    | EventGroup::Units => hold_monitor(clock, event_group, say),
  }
}

fn watch_path(
  clock: LiveClock,
  folder: &std::path::Path,
  say: Publisher,
) -> io::Result<Subscribed> {
  match folder.is_absolute().then_some(folder) {
    Some(absolute) => latch::LocalWakeups::run(crate::path_changes::watch(
      clock,
      absolute.to_path_buf(),
      say,
    ))
    .map(Subscribed::Worker),
    None => Ok(Subscribed::No),
  }
}

fn hold_monitor(clock: LiveClock, group: &EventGroup, say: Publisher) -> io::Result<Subscribed> {
  match group {
    EventGroup::Sound => command(
      clock,
      EventGroup::Sound,
      || event_command(Program::Pactl, &["subscribe"]),
      say,
    )
    .map(|worker| Subscribed::Hardware(worker, clock)),
    EventGroup::Network => command(
      clock,
      EventGroup::Network,
      || event_command(Program::Nmcli, &["monitor"]),
      say,
    )
    .map(|worker| Subscribed::Hardware(worker, clock)),
    EventGroup::Battery => command(
      clock,
      EventGroup::Battery,
      || {
        event_command(
          Program::Udevadm,
          &["monitor", "--udev", "--subsystem-match=power_supply"],
        )
      },
      say,
    )
    .map(|worker| Subscribed::Hardware(worker, clock)),
    EventGroup::Wifi
    | EventGroup::Bluetooth
    | EventGroup::Units
    | EventGroup::Notifications
    | EventGroup::Default(_)
    | EventGroup::KeyboardShortcuts
    | EventGroup::Player
    | EventGroup::Compositor
    | EventGroup::Path(_) => hold_bus(clock, group, say),
  }
}

fn hold_bus(clock: LiveClock, group: &EventGroup, say: Publisher) -> io::Result<Subscribed> {
  use crate::observations::Feed;
  let worker = match group {
    EventGroup::Notifications => latch::LocalWakeups::run(Feed::Inbox.hold(clock, say)),
    EventGroup::Player => latch::LocalWakeups::run(Feed::Player.hold(clock, say)),
    EventGroup::Wifi => latch::LocalWakeups::run(crate::wifi::hold(clock, say)),
    EventGroup::Bluetooth => latch::LocalWakeups::run(crate::bluetooth::hold(clock, say)),
    EventGroup::Units
    | EventGroup::Default(_)
    | EventGroup::KeyboardShortcuts
    | EventGroup::Compositor
    | EventGroup::Path(_)
    | EventGroup::Sound
    | EventGroup::Battery
    | EventGroup::Network => return Ok(Subscribed::No),
  }?;
  Ok(Subscribed::Hardware(worker, clock))
}

fn event_command(program: Program, arguments: &[&str]) -> Result<Command, Never> {
  let Ok(mut command) = program.command();
  command.args(arguments);

  Ok(command)
}

pub(crate) use console_device_events_client::bus::REFRESH;
const QUIET_RESTART: Duration = Duration::from_millis(250);

fn refresh(
  source: &EventGroup,
  say: &Publisher,
) -> Result<(), std::sync::mpsc::SendError<Change>> {
  match source {
    EventGroup::Sound
    | EventGroup::Network
    | EventGroup::Battery
    | EventGroup::Wifi
    | EventGroup::Notifications
    | EventGroup::Player
    | EventGroup::Bluetooth => say.send(Change {
      event_group: source.clone(),
      text: REFRESH.to_owned(),
    }),
    EventGroup::Compositor
    | EventGroup::Default(_)
    | EventGroup::KeyboardShortcuts
    | EventGroup::Units
    | EventGroup::Path(_) => Ok(()),
  }
}

impl Monitor {
  fn retry(
    &mut self,
    source: &EventGroup,
    say: &Publisher,
    cause: fmt::Arguments<'_>,
  ) -> Result<Round, Never> {
    let Ok(work) = self.observe(Observation::Lost);

    match work {
      Some(Work::Refresh) => {
        console_core_logging::warn!("{source:?} subscription interrupted: {cause}; retrying");

        match refresh(source, say) {
          Ok(()) => {}
          Err(_closed) => return Ok(Round::Finished),
        }
      }
      None => {}
    }

    Ok(Round::Another)
  }

  fn update(
    &mut self,
    observation: Observation,
    source: &EventGroup,
    say: &Publisher,
  ) -> Result<(), std::sync::mpsc::SendError<Change>> {
    let Ok(work) = self.observe(observation);

    match work {
      Some(Work::Refresh) => refresh(source, say),
      None => Ok(()),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn start<Dependency: Wakeups>(
  clock: LiveClock,
  once: impl FnMut(&OwnedFd) -> Attempt + Send + 'static,
) -> impl Effect<Worker, io::Error, Dependency> {
  move |wakeups: &mut Dependency| prepare_worker(clock, once, wakeups)
}

#[doc = "Each worker owns at most five restart reservations per minute, even when backoff resets."]
type Restarts = SlidingWindow<5>;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

fn prepare_worker(
  clock: LiveClock,
  once: impl FnMut(&OwnedFd) -> Attempt + Send + 'static,
  wakeups: &mut impl Wakeups,
) -> io::Result<Worker> {
  let restarts = Restarts::new(RESTART_WINDOW).map_err(io::Error::other)?;
  let stop = latch::pipe().run(wakeups)?;

  let Ok(worker) = Worker::new(stop.saying, move || {
    let mut round = (once, restarts);
    let subscription = reconnect(
      |(attempt, _): &mut (_, Restarts)| {
        let Ok(next) = worker_attempt(attempt, &stop.waiting);
        next
      },
      || clock.elapsed(),
      |(_, reservations), gap| {
        let Ok(next) = restart_after(reservations, &clock, gap, &stop.waiting);
        next
      },
    );

    match subscription.run(&mut round) {
      Ok(exit) => exit,
      Err(error) => Exit::Failure(Cause::Die(Defect::Iteration(error))),
    }
  });

  Ok(worker)
}

fn worker_attempt(
  attempt: &mut impl FnMut(&OwnedFd) -> Attempt,
  stopped: &OwnedFd,
) -> Result<ControlFlow<Exit<(), io::Error>>, Never> {
  let tried = match check_stop(stopped) {
    Ok(()) => attempt(stopped),
    Err(cause) => Err(cause),
  };

  Ok(match tried {
    Ok(Round::Another) => ControlFlow::Continue(()),
    Ok(Round::Finished) => ControlFlow::Break(Exit::Success(())),
    Err(cause) => ControlFlow::Break(Exit::Failure(cause)),
  })
}

fn restart_after(
  restarts: &mut Restarts,
  clock: &impl Clock,
  gap: Duration,
  stopped: &OwnedFd,
) -> Result<ControlFlow<Exit<(), io::Error>>, Never> {
  let Ok(now) = clock.elapsed();

  match Restarts::reserve(now, gap).run(restarts) {
    Ok(delay) => retry_after(stopped, delay),
    Err(fault) => Ok(ControlFlow::Break(Exit::Failure(Cause::Fail(
      io::Error::other(fault),
    )))),
  }
}

fn retry_after(
  stopped: &OwnedFd,
  delay: Duration,
) -> Result<ControlFlow<Exit<(), io::Error>>, Never> {
  Ok(match wait_for_retry(stopped, delay) {
    Ok(Ready::Elapsed | Ready::Readable) => ControlFlow::Continue(()),
    Ok(Ready::Stopped) => ControlFlow::Break(Exit::Failure(Cause::Interrupt)),
    Err(fault) => ControlFlow::Break(Exit::Failure(Cause::Fail(fault))),
  })
}

pub(crate) fn wait_for_retry(stopped: &OwnedFd, gap: Duration) -> io::Result<Ready> {
  latch::LocalWakeups::run(latch::wait(stopped.as_fd(), None, Some(gap)))
}

pub(crate) use console_device_events_transport::check_stop;

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn bus<Dependency: Wakeups>(
  clock: LiveClock,
  group: EventGroup,
  say: Publisher,
  listen: impl Fn(&OwnedFd) -> Result<Bus, ConnectionError> + Send + 'static,
  event: impl Fn(&Message) -> Result<Option<String>, Never> + Send + 'static,
) -> impl Effect<Worker, io::Error, Dependency> {
  // The first refresh must follow AddMatch. A change between opening the
  // relay socket and installing the bus rules would otherwise be lost.
  let mut outage = match group {
    EventGroup::Notifications | EventGroup::Player => Monitor::Interrupted,
    _ => Monitor::Waiting,
  };

  start(clock, move |stopped| {
    let Ok(connection) = acquire_release(
      |_: &mut Monitor| listen(stopped),
      |bus: Bus, _: &Exit<Attempt, ConnectionError>| {
        drop(bus);

        Ok(())
      },
    );
    let ended = connection.scoped(&mut outage, |reporting, bus| {
      let output = Output {
        group: &group,
        say: &say,
        outage: reporting,
      };

      match bus_events(output, &event, bus, stopped) {
        Ok(round) => Exit::Success(round),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    });

    bus_result(
      ended,
      Output {
        group: &group,
        say: &say,
        outage: &mut outage,
      },
    )
  })
}

struct Output<'a> {
  group: &'a EventGroup,
  say: &'a Publisher,
  outage: &'a mut Monitor,
}

fn bus_result(ended: Exit<Attempt, ConnectionError>, output: Output<'_>) -> Attempt {
  match ended {
    Exit::Success(round) => round,
    Exit::Failure(Cause::Interrupt) => Err(Cause::Interrupt),
    Exit::Failure(Cause::Fail(fault)) => match retry_bus(fault) {
      Ok(error) => output.retry(format_args!("{error}")),
      Err(Cause::Fail(error)) => output.stop(error),
      Err(cause) => Err(cause),
    },
    Exit::Failure(cause @ (Cause::Die(_) | Cause::Sequential(..))) => {
      let Ok(failure) = cause.map_error(io::Error::other);
      Err(failure)
    }
  }
}

fn retry_bus(fault: ConnectionError) -> Result<ConnectionError, Cause<io::Error>> {
  let Ok(failure) = fault.subscription_failure();
  match failure {
    SubscriptionFailure::Interrupted => Err(Cause::Interrupt),
    SubscriptionFailure::Fatal(error) => {
      console_core_logging::error!("bus subscription stopped: {error}");
      Err(Cause::Fail(io::Error::new(
        io::ErrorKind::InvalidInput,
        error,
      )))
    }
    SubscriptionFailure::Retryable(error) => Ok(error),
  }
}

fn bus_events(
  output: Output<'_>,
  event: &impl Fn(&Message) -> Result<Option<String>, Never>,
  bus: &mut Bus,
  stopped: &OwnedFd,
) -> Result<Attempt, ConnectionError> {
  iterate_effect_with(
    output,
    |mut destination| {
      move |connection: &mut Bus| {
        let Ok(next) = destination.before_receive(stopped);

        match next {
          ControlFlow::Break(round) => return Ok(Step::Halt(round)),
          ControlFlow::Continue(()) => {}
        }

        let message = Bus::receive().run(connection)?;
        let Ok(rendered) = event(&message);

        Ok(match destination.publish(rendered) {
          Ok(()) => Step::Again(destination),
          Err(_closed) => Step::Halt(Ok(Round::Finished)),
        })
      }
    },
    |_| ConnectionError::Ended,
  )
  .run(bus)
}

impl Output<'_> {
  fn retry(self, cause: fmt::Arguments<'_>) -> Attempt {
    let Ok(round) = self.outage.retry(self.group, self.say, cause);
    Ok(round)
  }

  #[doc = "Invalidate a previously live reading once, even when no retry follows."]
  fn stop(self, fault: io::Error) -> Attempt {
    let _refresh = self.outage.update(Observation::Lost, self.group, self.say);
    Err(Cause::Fail(fault))
  }

  fn failed(
    self,
    fault: io::Error,
    operation: fmt::Arguments<'_>,
    recovery: Recovery,
  ) -> Attempt {
    match recovery {
      Recovery::Retryable => self.retry(format_args!("{operation}: {fault}")),
      Recovery::Fatal => {
        console_core_logging::error!(
          "{:?} subscription stopped {operation}: {fault}",
          self.group
        );
        self.stop(fault)
      }
    }
  }

  #[doc = "A missing executable is a deployment error. A missing socket elsewhere"]
  #[doc = "in the relay can simply mean its service has not started yet."]
  fn launch_failed(self, name: &str, fault: io::Error) -> Attempt {
    let Ok(recovery) = match fault.kind() {
      io::ErrorKind::NotFound => Ok(Recovery::Fatal),
      _ => crate::io_recovery(&fault),
    };
    self.failed(fault, format_args!("starting {name}"), recovery)
  }

  fn before_receive(&mut self, stopped: &OwnedFd) -> Result<ControlFlow<Attempt>, Never> {
    match check_stop(stopped) {
      Ok(()) => {}
      Err(cause) => return Ok(ControlFlow::Break(Err(cause))),
    }

    Ok(
      match self
        .outage
        .update(Observation::Connected, self.group, self.say)
      {
        Ok(()) => ControlFlow::Continue(()),
        Err(_closed) => ControlFlow::Break(Ok(Round::Finished)),
      },
    )
  }

  fn publish(&self, rendered: Option<String>) -> Result<(), std::sync::mpsc::SendError<Change>> {
    match rendered {
      Some(text) => self.say.send(Change {
        event_group: self.group.clone(),
        text,
      }),
      None => Ok(()),
    }
  }
}

fn command(
  clock: LiveClock,
  about: EventGroup,
  command: impl Fn() -> Result<Command, Never> + Send + 'static,
  say: Publisher,
) -> io::Result<Worker> {
  let mut outage = Monitor::Waiting;

  latch::LocalWakeups::run(start(clock, move |stopped| {
    let Ok(mut asking) = command();
    asking.stdout(Stdio::piped()).stderr(Stdio::null());
    let program = asking.get_program();
    let name = match program.to_str() {
      Some(text) => text.to_owned(),
      None => format!("{program:?}"),
    };

    let output = Output {
      group: &about,
      say: &say,
      outage: &mut outage,
    };
    let running = match console_operating_system::Effect::run(alongside(), &mut asking) {
      Ok(running) => running,
      Err(fault) => return output.launch_failed(&name, fault),
    };
    collect_command(running, &name, stopped, output)
  }))
}

fn collect_command(
  running: BoundToParent,
  name: &str,
  stopped: &OwnedFd,
  output: Output<'_>,
) -> Attempt {
  let Ok(resource) = acquire_release(
    |_: &mut Monitor| Ok(running),
    |mut child: BoundToParent, _exit: &Exit<Round, io::Error>| {
      let _status = console_operating_system_waiting::clock::LiveClock::run(
        child.kill_and_wait(CHILD_CLEANUP_TIME),
      )?;

      Ok(())
    },
  );
  let ended = resource.scoped(output.outage, |reporting, child| {
    let destination = Output {
      group: output.group,
      say: output.say,
      outage: reporting,
    };

    match read_command(child, name, stopped, destination) {
      Ok(round) => Exit::Success(round),
      Err(cause) => Exit::Failure(cause),
    }
  });

  match ended {
    Exit::Success(round) => Ok(round),
    Exit::Failure(cause) => Err(cause),
  }
}

fn read_command(
  child: &mut BoundToParent,
  name: &str,
  stopped: &OwnedFd,
  mut output: Output<'_>,
) -> Attempt {
  let Ok(stdout) = child.take_stdout();
  let stream = match stdout {
    Some(stream) => stream,
    None => {
      return output.stop(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{name} has no event stream"),
      ));
    }
  };

  match output.restarting(stopped, &stream) {
    Ok(Round::Another) => {}
    Ok(Round::Finished) => return Ok(Round::Finished),
    Err(cause) => return Err(cause),
  }

  relay(BufReader::new(stream), output, |reading, frame| {
    latch::LocalWakeups::run(read_line_until(reading, frame, stopped.as_fd()))
  })
}

impl Output<'_> {
  fn restarting(&mut self, stopped: &OwnedFd, stream: &impl AsFd) -> Attempt {
    match (&*self.outage, self.group) {
      (Monitor::Interrupted, EventGroup::Sound | EventGroup::Network | EventGroup::Battery) => {}
      (Monitor::Waiting | Monitor::Unconfirmed | Monitor::Interrupted, _) => {
        return Ok(Round::Another);
      }
    }

    let ready = latch::LocalWakeups::run(latch::wait(
      stopped.as_fd(),
      Some(stream.as_fd()),
      Some(QUIET_RESTART),
    ))
    .map_err(Cause::Fail)?;

    self.after_restart(ready)
  }

  fn after_restart(&mut self, ready: Ready) -> Attempt {
    match ready {
      Ready::Stopped => Err(Cause::Interrupt),
      Ready::Readable => Ok(Round::Another),
      Ready::Elapsed => match self.outage.update(Observation::Idle, self.group, self.say) {
        Ok(()) => Ok(Round::Another),
        Err(_closed) => Ok(Round::Finished),
      },
    }
  }
}

fn relay<Reader>(
  mut reading: Reader,
  mut output: Output<'_>,
  read: impl FnMut(&mut Reader, &mut Line) -> Result<Transfer<LinePart>, ReadError>,
) -> Attempt {
  match forward(&mut reading, &mut output, read) {
    Ok(Forwarded::Closed) => output.retry(format_args!("the event stream closed")),
    Ok(Forwarded::Stopped) => Err(Cause::Interrupt),
    Ok(Forwarded::OutputClosed) => Ok(Round::Finished),
    Err(ReadError::Io(fault)) => {
      let Ok(recovery) = crate::io_recovery(&fault);
      output.failed(fault, format_args!("reading events"), recovery)
    }
    Err(fault @ (ReadError::TooLong { .. } | ReadError::NotUtf8(_))) => {
      output.retry(format_args!("reading events: {fault}"))
    }
  }
}

enum Forwarded {
  Closed,
  Stopped,
  OutputClosed,
}

fn forward<Reader>(
  reading: &mut Reader,
  output: &mut Output<'_>,
  read: impl FnMut(&mut Reader, &mut Line) -> Result<Transfer<LinePart>, ReadError>,
) -> Result<Forwarded, ReadError> {
  let Ok(frame) = Line::new(SOURCE_FRAME_BYTES, LineEnding::OptionalAtEof);
  iterate_effect_with(
    (frame, read, output),
    |(mut buffer, mut receive, destination)| {
      move |source: &mut Reader| {
        let received = receive(source, &mut buffer)?;
        let Ok(sent) = destination.forward_line(received, &buffer);
        Ok(match sent {
          None => Step::Again((buffer, receive, destination)),
          Some(reason) => Step::Halt(reason),
        })
      }
    },
    |fault| ReadError::Io(io::Error::other(fault)),
  )
  .run(reading)
}

impl Output<'_> {
  fn connected(&mut self, change: Change) -> Result<(), std::sync::mpsc::SendError<Change>> {
    self.say.send(change)?;
    self
      .outage
      .update(Observation::Connected, self.group, self.say)
  }

  fn forward_line(
    &mut self,
    received: Transfer<LinePart>,
    frame: &Line,
  ) -> Result<Option<Forwarded>, Never> {
    match received {
      Transfer::Complete(LinePart::Complete) => {}
      Transfer::Complete(LinePart::End | LinePart::Partial) => {
        return Ok(Some(Forwarded::Closed));
      }
      Transfer::Interrupted => return Ok(Some(Forwarded::Stopped)),
    }

    let Ok(change) = line_change(self.group.clone(), frame);
    let sent = self.connected(change);

    Ok(match sent {
      Ok(()) => None,
      Err(_closed) => Some(Forwarded::OutputClosed),
    })
  }
}

pub(crate) fn line_change(event_group: EventGroup, frame: &Line) -> Result<Change, Never> {
  let Ok(line) = frame.bytes();
  let ended = match line.strip_suffix(b"\r") {
    Some(stripped) => stripped,
    None => line,
  };
  let Ok(text) = decode(ended);
  Ok(Change {
    event_group,
    text: text.text.into_owned(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unusable_monitor_stops_the_worker_and_invalidates_the_reading() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    for kind in [
      io::ErrorKind::NotFound,
      io::ErrorKind::PermissionDenied,
      io::ErrorKind::InvalidInput,
    ] {
      let mut outage = Monitor::Waiting;
      let Ok(exit) = worker_attempt(
        &mut |_| {
          Output {
            group: &EventGroup::Sound,
            say: &say,
            outage: &mut outage,
          }
          .launch_failed("monitor", io::Error::from(kind))
        },
        &stop.waiting,
      );
      assert!(matches!(
        exit,
        ControlFlow::Break(Exit::Failure(Cause::Fail(error))) if error.kind() == kind
      ));
      let Ok(changes) = heard.try_iter();
      assert!(changes.map(|change| change.text).eq([REFRESH]));
    }

    let retry = Output {
      group: &EventGroup::Sound,
      say: &say,
      outage: &mut Monitor::Waiting,
    }
    .launch_failed("monitor", io::Error::from(io::ErrorKind::WouldBlock));
    assert!(matches!(retry, Ok(Round::Another)));
    Ok(())
  }

  #[test]
  fn bus_configuration_failure_preserves_its_cause_and_never_reconnects() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let mut outage = Monitor::Waiting;
    let mut failed = |error| {
      bus_result(
        Exit::Failure(Cause::Fail(error)),
        Output {
          group: &EventGroup::Wifi,
          say: &say,
          outage: &mut outage,
        },
      )
    };
    assert!(matches!(
      failed(ConnectionError::Stopped),
      Err(Cause::Interrupt)
    ));
    let Ok(changes) = heard.try_iter();
    assert_eq!(changes.count(), 0);
    assert!(matches!(failed(ConnectionError::Ended), Ok(Round::Another)));
    for fault in [
      ConnectionError::Nowhere,
      ConnectionError::AuthenticationLineTooLong,
      ConnectionError::Error(console_bus_freedesktop::messages::Error::Version(9)),
    ] {
      assert!(matches!(
        failed(fault.clone()),
        Err(Cause::Fail(error)) if error.get_ref().and_then(|source| source.downcast_ref::<ConnectionError>()) == Some(&fault)
      ));
    }
    let Ok(changes) = heard.try_iter();
    assert!(changes.map(|change| change.text).eq([REFRESH]));
    Ok(())
  }

  #[test]
  fn a_monitor_that_repeatedly_survives_backoff_reset_still_has_a_restart_limit() -> io::Result<()>
  {
    let mut restarts = Restarts::new(RESTART_WINDOW).map_err(io::Error::other)?;
    let short = Duration::from_secs(1);

    for second in [5, 11, 17, 23, 29] {
      assert_eq!(
        Restarts::reserve(Duration::from_secs(second), short).run(&mut restarts),
        Ok(short)
      );
    }

    assert_eq!(
      Restarts::reserve(Duration::from_secs(35), short).run(&mut restarts),
      Ok(Duration::from_secs(31))
    );
    assert_eq!(
      Restarts::reserve(Duration::from_secs(71), short).run(&mut restarts),
      Ok(short)
    );
    assert_eq!(
      Restarts::reserve(Duration::from_secs(160), short).run(&mut restarts),
      Ok(short)
    );
    Ok(())
  }

  #[test]
  fn reconnecting_refreshes_hardware_once_after_repeated_failures() -> io::Result<()> {
    let updates = [REFRESH, REFRESH];

    for (group, expected) in [
      (EventGroup::Sound, updates.as_slice()),
      (EventGroup::Network, &updates),
      (EventGroup::Wifi, &updates),
      (EventGroup::Bluetooth, &updates),
      (EventGroup::Battery, &updates),
      (EventGroup::Player, &updates),
      (EventGroup::Notifications, &updates),
    ] {
      let wake = latch::LocalWakeups::run(latch::pipe())?;
      let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
      let mut outage = Monitor::Waiting;
      outage
        .update(Observation::Connected, &group, &say)
        .map_err(io::Error::other)?;

      for _ in 0..3 {
        assert_eq!(
          outage.retry(&group, &say, format_args!("closed")),
          Ok(Round::Another)
        );
      }

      check_group(&group, &say, &mut outage)?;
      let Ok(published) = heard.try_iter();
      let lines: Vec<_> = published.map(|change| change.text).collect();

      assert_eq!(lines, expected);
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_group(group: &EventGroup, say: &Publisher, outage: &mut Monitor) -> io::Result<()> {
    outage
      .update(Observation::Connected, group, say)
      .map_err(io::Error::other)?;
    outage
      .update(Observation::Connected, group, say)
      .map_err(io::Error::other)?;
    Ok(())
  }

  #[test]
  fn a_rejected_first_line_after_a_quiet_restart_still_refreshes_the_mixer() -> io::Result<()> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let mut outage = Monitor::Interrupted;
    outage
      .update(Observation::Idle, &EventGroup::Sound, &say)
      .map_err(io::Error::other)?;
    let ended = relay(
      b"Event 'new' on client #42\n".as_slice(),
      Output {
        group: &EventGroup::Sound,
        say: &say,
        outage: &mut outage,
      },
      |input, frame| {
        let Ok(()) = frame.clear();
        let read = console_core_bounded_reads::Effect::run(frame.read(), input)?;
        Ok(read.map_or(Transfer::Interrupted, |_| {
          Transfer::Complete(LinePart::Complete)
        }))
      },
    );
    assert!(matches!(ended, Err(Cause::Interrupt)));
    let Ok(published) = heard.try_iter();
    let lines: Vec<_> = published.map(|change| change.text).collect();
    assert_eq!(lines, [REFRESH, "Event 'new' on client #42", REFRESH]);

    for interest in [
      crate::again::sound,
      crate::again::mixer,
      crate::again::playback,
    ] {
      assert_eq!(interest(REFRESH), Ok(crate::again::Worth::Querying));
    }

    Ok(())
  }

  fn passed_on(reading: &[u8], say: &Publisher) -> Attempt {
    relay(
      reading,
      Output {
        group: &EventGroup::Compositor,
        say,
        outage: &mut Monitor::Waiting,
      },
      |input, frame| {
        let Ok(()) = frame.clear();
        let read = console_core_bounded_reads::Effect::run(frame.read(), input)?;

        Ok(Transfer::Complete(
          read.map_or(LinePart::End, |_| LinePart::Complete),
        ))
      },
    )
  }

  #[test]
  fn a_line_that_is_not_utf8_is_passed_on_and_so_is_every_line_after_it() -> std::io::Result<()> {
    let said: &[u8] =
      b"windowtitlev2>>5634f2a0,tradu\xe7\xe3ocoletiva.docx\nactivewindowv2>>5634f2a0\n";
    let wake = console_operating_system::latch::LocalWakeups::run(
      console_operating_system::latch::pipe(),
    )?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let ended = passed_on(said, &say);
    let Ok(published) = heard.try_iter();
    let lines: Vec<String> = published.map(|change| change.text).collect();

    assert!(matches!(ended, Ok(Round::Another)));
    assert_eq!(
      lines,
      [
        "windowtitlev2>>5634f2a0,traduçãocoletiva.docx",
        "activewindowv2>>5634f2a0"
      ]
    );

    Ok(())
  }

  #[test]
  fn a_line_is_passed_on_without_its_ending() -> std::io::Result<()> {
    let said: &[u8] = b"workspacev2>>2,2\r\nfocusedmonv2>>eDP-1,2";
    let wake = console_operating_system::latch::LocalWakeups::run(
      console_operating_system::latch::pipe(),
    )?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let ended = passed_on(said, &say);
    let Ok(published) = heard.try_iter();
    let lines: Vec<String> = published.map(|change| change.text).collect();

    assert!(matches!(ended, Ok(Round::Another)));
    assert_eq!(lines, ["workspacev2>>2,2", "focusedmonv2>>eDP-1,2"]);

    Ok(())
  }
}
