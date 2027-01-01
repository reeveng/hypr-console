//! One process-local worker reaps detached children as they become ready.
//! Reserve a slot and register the launch before spawning. Only the launcher
//! can fill the cell. Once it releases its reference, the worker takes the
//! child or releases the empty slot after a failed launch. No launch or wait
//! runs under the registry lock. Contending callers retry the lock for up to
//! 100 ms. A full registry refuses the launch without sleeping for capacity.

mod supervision;

use console_core_effect_hosted::portable::Effect;
use console_core_effect_hosted::semaphore::{Busy, Permit, Semaphore};
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use std::fs::File;
use std::io;
use std::num::NonZeroU32;
use std::os::fd::OwnedFd;
use std::process::{ChildStdin, Command};
use std::sync::mpsc::{
  Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};
use std::sync::{Arc, OnceLock};
use std::thread::Builder;
use supervision::{Endpoint, Event, Registration, Work};

use console_core_effect_hosted::synchronized_reference::Mutex;
use console_core_effect_hosted::{Step, iterate_effect};
use console_core_iteration::Endless;
use console_core_never::Never;
use console_operating_system_descriptors::{
  Conditions, IoCondition, WatchSource, classify_io, wait_sources,
};
use console_operating_system_linux_process_execution::{ExitWatch, watch_exit};
use console_operating_system_waiting::{
  Schedule,
  clock::{Clock, LiveClock},
  until_some,
};
use console_program_lifetime::threads::{LocalThreads, let_go, spawn};
use console_program_lifetime::{Detached, LocalChildren};
use rustix::io::{Errno, retry_on_intr, write};

use console_operating_system_linux_interprocess_communication::latch::{self, LocalWakeups};

const CAPACITY: u32 = 64;
const REGISTRATION_TIMEOUT: Duration = Duration::from_millis(100);
const REGISTRATION_RETRY: Duration = Duration::from_millis(1);

struct Registry {
  slots: Semaphore,
  worker: Mutex<Option<Reaper>>,
}

#[doc = "One charge follows a child through the queue, pidfd watch and polling fallback."]
struct Admitted<'slot, Handle = Detached> {
  handle: Handle,
  _permit: Permit<'slot>,
}

type Pending<'slot> = Admitted<'slot, Arc<OnceLock<Detached>>>;

struct Reaper {
  register: SyncSender<Pending<'static>>,
  wake: Arc<File>,
}

struct WatchedChild<'slot> {
  admitted: Admitted<'slot>,
  ready: Option<OwnedFd>,
}

static REAPER: Registry = Registry::new();
const CHECK_WITHOUT_PIDFD: Duration = Duration::from_millis(100);

#[doc = "The reaper owns the process. A caller that requested a pipe owns its input."]
pub struct BackgroundChild {
  pub id: u32,
  pub stdin: Option<ChildStdin>,
}

#[must_use = "reserve a reaper slot and launch when the effect runs"]
pub fn spawn_in_background() -> impl Effect<BackgroundChild, io::Error, Command> {
  |command: &mut Command| REAPER.launch(command)
}

impl Registry {
  #[must_use]
  const fn new() -> Self {
    let Ok(slots) = Semaphore::new(CAPACITY);
    Self {
      slots,
      worker: Mutex::new(None),
    }
  }

  #[doc = "Serialize reservations so only a permit return can race the semaphore update. At most CAPACITY permits can return before the next reservation."]
  fn register(
    &'static self,
    handle: Arc<OnceLock<Detached>>,
    clock: &mut impl Clock,
  ) -> io::Result<Arc<File>> {
    let Ok(patience) = Schedule::asking_every(REGISTRATION_TIMEOUT, REGISTRATION_RETRY);
    let Ok(available) = until_some(patience, || Ok(self.worker.try_lock())).run(clock);
    let mut slot = available
      .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "child reaper is busy"))?;

    for _ in 0..=CAPACITY {
      let acquired = Semaphore::acquire(NonZeroU32::MIN).run(&mut &self.slots);
      let permit = match acquired {
        Ok(permit) => permit,
        Err(Busy) => continue,
      };
      let pending = Pending {
        handle,
        _permit: permit,
      };
      return submit(&mut slot, pending);
    }

    Err(io::Error::new(
      io::ErrorKind::WouldBlock,
      "child reaper is full",
    ))
  }

  fn launch(&'static self, command: &mut Command) -> io::Result<BackgroundChild> {
    let handle = Arc::new(OnceLock::new());
    let Ok(mut clock) = LiveClock::started();
    let wake = self.register(Arc::clone(&handle), &mut clock)?;

    let launched = console_program_lifetime::let_go()
      .run(command)
      .map(|mut child| {
        let Ok(id) = child.id();
        let Ok(stdin) = child.take_stdin();
        handle.get_or_init(|| child);
        BackgroundChild { id, stdin }
      });
    drop(handle);
    let Ok(()) = Reaper::wake(&wake);
    launched
  }
}

#[doc = "One existing send, one replacement start and its send. Never wait for capacity under the lock."]
fn submit(slot: &mut Option<Reaper>, admitted: Pending<'static>) -> io::Result<Arc<File>> {
  let endpoint = match slot {
    Some(_) => Endpoint::Existing,
    None => Endpoint::Missing,
  };
  let mut attempt = Attempt {
    slot,
    pending: Some(admitted),
  };
  let run = Registration::program(endpoint, None, 3, perform);

  let result = run.run(&mut attempt);

  match result {
    Ok(Registration::Transferred) => slot
      .as_ref()
      .map(|worker| Arc::clone(&worker.wake))
      .ok_or_else(|| io::Error::other("missing child reaper")),
    Ok(Registration::Retained) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
    Ok(Registration::Existing | Registration::Starting | Registration::Fresh) | Err(_) => {
      Err(io::Error::other("child registration did not settle"))
    }
  }
}

struct Attempt<'a> {
  slot: &'a mut Option<Reaper>,
  pending: Option<Pending<'static>>,
}

#[must_use = "run one nonblocking registration operation"]
fn perform<'a>(work: Work) -> impl Effect<Event, Never, Attempt<'a>> {
  move |attempt: &mut Attempt<'a>| {
    Ok(match work {
      Work::Start => match Reaper::start() {
        Ok(started) => {
          *attempt.slot = Some(started);
          Event::Started
        }
        Err(fault) => {
          console_core_logging::warn!("could not start child reaper: {fault}");
          Event::Failed
        }
      },
      Work::Submit => return attempt.send(),
    })
  }
}

impl Attempt<'_> {
  fn send(&mut self) -> Result<Event, Never> {
    let worker = match self.slot.as_ref() {
      Some(worker) => worker,
      None => return Ok(Event::Disconnected),
    };
    let child = match self.pending.take() {
      Some(child) => child,
      None => return Ok(Event::Queued),
    };

    Ok(match worker.register.try_send(child) {
      Ok(()) => Event::Queued,
      Err(TrySendError::Full(returned)) => {
        self.pending = Some(returned);
        Event::Full
      }
      Err(TrySendError::Disconnected(returned)) => {
        self.pending = Some(returned);
        *self.slot = None;
        Event::Disconnected
      }
    })
  }
}

impl Reaper {
  fn start() -> io::Result<Self> {
    let wake = LocalWakeups::run(latch::pipe())?;
    let Ok(capacity) = console_core_number_conversion::index(CAPACITY);
    let (register, children) = sync_channel(capacity);
    let worker = LocalThreads::run(spawn(
      Builder::new().name(String::from("detached child reaper")),
      move || {
        let Ok(()) = serve(&children, &wake.waiting);
      },
    ))?;
    let Ok(()) = let_go(worker);

    Ok(Self {
      register,
      wake: Arc::new(wake.saying),
    })
  }

  fn wake(writer: &File) -> Result<(), Never> {
    match retry_on_intr(|| write(writer, &[1])) {
      Ok(_) => {}
      Err(Errno::AGAIN) => return Ok(()),
      Err(fault) => console_core_logging::error!("could not wake child reaper: {fault}"),
    }

    Ok(())
  }
}

struct Monitor<'a, 'slot> {
  incoming: &'a Receiver<Pending<'slot>>,
  pending: Vec<Pending<'slot>>,
  wake: &'a OwnedFd,
  children: Vec<WatchedChild<'slot>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
  Descriptors,
  Timed,
  Draining,
}

fn serve(incoming: &Receiver<Pending<'static>>, wake: &OwnedFd) -> Result<(), Never> {
  let mut monitor = Monitor {
    incoming,
    pending: Vec::new(),
    wake,
    children: Vec::new(),
  };
  let driver = iterate_effect(Mode::Descriptors, monitor_turn);

  match driver.run(&mut monitor) {
    Ok(()) => {}
    Err(fault) => console_core_logging::error!("child reaper stopped: {fault}"),
  }

  Ok(())
}

#[must_use = "run one bounded pass over the admitted children"]
fn monitor_turn<'a, 'slot: 'a>(
  mode: Mode,
) -> impl Effect<Step<Mode, ()>, Endless, Monitor<'a, 'slot>> {
  move |monitor: &mut Monitor<'a, 'slot>| {
    monitor.children = std::mem::take(&mut monitor.children)
      .into_iter()
      .flat_map(|mut watched| {
        let Ok(state) = running(&mut watched.admitted.handle);

        match state {
          ChildState::Running => Some(watched),
          ChildState::Reaped => None,
        }
      })
      .collect();

    let Ok(next) = match mode {
      Mode::Descriptors => monitor.watch(),
      Mode::Timed => monitor.timed(),
      Mode::Draining => monitor.drain(),
    };
    Ok(next)
  }
}

impl Monitor<'_, '_> {
  fn collect_launches(&mut self, mode: Mode) -> Result<(), Never> {
    for pending in std::mem::take(&mut self.pending) {
      let cell = match Arc::try_unwrap(pending.handle) {
        Ok(cell) => cell,
        Err(handle) => {
          self.pending.push(Pending { handle, ..pending });
          continue;
        }
      };
      let handle = match cell.into_inner() {
        Some(child) => child,
        None => continue,
      };
      let admitted = Admitted {
        handle,
        _permit: pending._permit,
      };
      let watched = match mode {
        Mode::Descriptors => {
          let Ok(child) = WatchedChild::watch(admitted);
          child
        }
        Mode::Timed | Mode::Draining => WatchedChild {
          admitted,
          ready: None,
        },
      };
      self.children.push(watched);
    }

    Ok(())
  }

  fn watch(&mut self) -> Result<Step<Mode, ()>, Never> {
    let Ok(()) = LocalWakeups::run(latch::drain(self.wake));

    for _ in 0..CAPACITY {
      match self.incoming.try_recv() {
        Ok(admitted) => self.pending.push(admitted),
        Err(TryRecvError::Disconnected) => return Ok(Step::Again(Mode::Draining)),
        Err(TryRecvError::Empty) => break,
      }
    }

    let Ok(()) = self.collect_launches(Mode::Descriptors);
    self.poll()
  }

  fn poll(&mut self) -> Result<Step<Mode, ()>, Never> {
    let mut descriptors = vec![WatchSource::from((self.wake, Conditions::READABLE))];
    let mut timeout = self.pending.first().map(|_| &CHECK_WITHOUT_PIDFD);

    for child in &self.children {
      match &child.ready {
        Some(ready) => descriptors.push(WatchSource::from((ready, Conditions::READABLE))),
        None => timeout = Some(&CHECK_WITHOUT_PIDFD),
      }
    }

    let ready = classify_io(wait_sources(&mut descriptors, timeout).map(drop));
    drop(descriptors);
    Ok(match ready {
      Ok(()) | Err((IoCondition::Interrupted, _)) => Step::Again(Mode::Descriptors),
      Err((_, fault)) => {
        console_core_logging::warn!("could not poll child reaper: {fault}");
        return self.fallback();
      }
    })
  }

  fn fallback(&mut self) -> Result<Step<Mode, ()>, Never> {
    for child in &mut self.children {
      child.ready = None;
    }

    Ok(Step::Again(Mode::Timed))
  }

  fn timed(&mut self) -> Result<Step<Mode, ()>, Never> {
    let Ok(()) = self.collect_launches(Mode::Timed);

    match self.incoming.recv_timeout(CHECK_WITHOUT_PIDFD) {
      Ok(admitted) => self.pending.push(admitted),
      Err(RecvTimeoutError::Timeout) => return Ok(Step::Again(Mode::Timed)),
      Err(RecvTimeoutError::Disconnected) => return Ok(Step::Again(Mode::Draining)),
    }

    Ok(Step::Again(Mode::Timed))
  }

  fn drain(&mut self) -> Result<Step<Mode, ()>, Never> {
    let Ok(()) = self.collect_launches(Mode::Draining);

    match (self.children.as_slice(), self.pending.as_slice()) {
      ([], []) => Ok(Step::Halt(())),
      ([_, ..], _) | (_, [_, ..]) => {
        let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(CHECK_WITHOUT_PIDFD));
        Ok(Step::Again(Mode::Draining))
      }
    }
  }
}

enum ChildState {
  Running,
  Reaped,
}

fn running(child: &mut Detached) -> Result<ChildState, Never> {
  Ok(match LocalChildren::run(child.try_wait()) {
    Ok(None) => ChildState::Running,
    Ok(Some(_)) => ChildState::Reaped,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
      std::cmp::Ordering::Equal => ChildState::Running,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("could not reap a detached child: {fault}");
        ChildState::Reaped
      }
    },
  })
}

impl<'slot> WatchedChild<'slot> {
  fn watch(child: Admitted<'slot>) -> Result<Self, Never> {
    let Ok(id) = child.handle.id();
    let ready = match watch_exit(id) {
      Ok(ExitWatch::Descriptor(descriptor)) => Some(descriptor),
      Ok(ExitWatch::Polling) => None,
      Err(fault) => {
        console_core_logging::debug!("reaping child {id} without a pidfd: {fault}");
        None
      }
    };

    Ok(Self {
      admitted: child,
      ready,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_external_programs::{ExternalCommand, Program};
  use console_operating_system_waiting::{Outcome, Ready, clock::TestClock, until};
  use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
  use std::process::Stdio;

  #[test]
  fn competing_launches_share_the_available_slots() -> io::Result<()> {
    static REGISTRY: Registry = Registry::new();
    const LAUNCHES: usize = 8;
    let start = std::sync::Barrier::new(LAUNCHES);
    let launch = || {
      let Ok(mut command) = Program::True.command();
      start.wait();
      REGISTRY.launch(&mut command)
    };
    let children = std::thread::scope(|scope| {
      let workers = std::array::from_fn::<_, LAUNCHES, _>(|_| scope.spawn(launch));
      workers.map(console_program_lifetime::threads::join_scoped)
    });

    for child in children {
      let launched = child.map_err(|fault| io::Error::other(fault.to_string()))?;
      let started = launched?;
      let raw = i32::try_from(started.id).map_err(io::Error::other)?;
      let pid = Pid::from_raw(raw).ok_or(io::ErrorKind::InvalidData)?;
      assert_eq!(prepare_reaped(pid), Ok(Outcome::Happened));
    }

    let mut slot = REGISTRY
      .worker
      .try_lock()
      .ok_or(io::ErrorKind::WouldBlock)?;
    *slot = None;
    Ok(())
  }

  #[test]
  fn registration_contention_has_a_deadline_and_leaves_every_slot_free() -> io::Result<()> {
    static REGISTRY: Registry = Registry::new();
    let guard = REGISTRY
      .worker
      .try_lock()
      .ok_or(io::ErrorKind::WouldBlock)?;
    let mut clock = TestClock::default();
    let timed_out = REGISTRY.register(Arc::new(OnceLock::new()), &mut clock);
    assert_eq!(
      timed_out.map(drop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::WouldBlock)
    );
    assert_eq!(clock.elapsed, REGISTRATION_TIMEOUT);
    drop(guard);
    let capacity = NonZeroU32::new(CAPACITY).ok_or(io::ErrorKind::InvalidInput)?;
    let _all = Semaphore::acquire(capacity)
      .run(&mut &REGISTRY.slots)
      .map_err(|Busy| io::ErrorKind::WouldBlock)?;
    Ok(())
  }

  #[test]
  fn a_full_reaper_refuses_before_spawn_and_recovers_after_a_failed_launch() -> io::Result<()> {
    static REGISTRY: Registry = Registry::new();
    let capacity = NonZeroU32::new(CAPACITY).ok_or(io::ErrorKind::InvalidInput)?;
    let held = Semaphore::acquire(capacity)
      .run(&mut &REGISTRY.slots)
      .map_err(|Busy| io::ErrorKind::WouldBlock)?;
    let Ok(mut invalid) = Program::True.command();
    invalid.current_dir("/dev/null");
    let attempt = |command: &mut Command| {
      REGISTRY
        .launch(command)
        .map(drop)
        .map_err(|fault| fault.kind())
    };
    assert_eq!(attempt(&mut invalid), Err(io::ErrorKind::WouldBlock));
    drop(held);
    assert_eq!(attempt(&mut invalid), Err(io::ErrorKind::NotADirectory));
    let Ok(patience) = Schedule::of(Duration::from_secs(3));
    let Ok(restored) = LiveClock::run(until(patience, || {
      Ok(
        match Semaphore::acquire(capacity).run(&mut &REGISTRY.slots) {
          Ok(_all) => Ready::Yes,
          Err(Busy) => Ready::NotYet,
        },
      )
    }));
    assert_eq!(restored, Outcome::Happened);
    let Ok(mut command) = Program::True.command();
    let started = REGISTRY.launch(&mut command)?;
    let raw = i32::try_from(started.id).map_err(io::Error::other)?;
    let pid = Pid::from_raw(raw).ok_or(io::ErrorKind::InvalidData)?;
    assert_eq!(prepare_reaped(pid), Ok(Outcome::Happened));
    let mut slot = REGISTRY
      .worker
      .try_lock()
      .ok_or(io::ErrorKind::WouldBlock)?;
    *slot = None;
    Ok(())
  }

  #[test]
  fn fallback_keeps_the_charge_until_the_last_child_exits() -> io::Result<()> {
    let Ok(one) = Semaphore::new(1);
    let permit = Semaphore::acquire(NonZeroU32::MIN)
      .run(&mut &one)
      .map_err(|_| io::ErrorKind::WouldBlock)?;
    let Ok(mut command) = Program::Cat.command();
    command.stdin(Stdio::piped()).stdout(Stdio::null());
    let mut handle = console_program_lifetime::let_go().run(&mut command)?;
    let Ok(input) = handle.take_stdin();
    let stdin = input.ok_or(io::ErrorKind::BrokenPipe)?;
    let admitted = Admitted {
      handle,
      _permit: permit,
    };
    let Ok(child) = WatchedChild::watch(admitted);
    let wake = LocalWakeups::run(latch::pipe())?;
    let (send, incoming) = sync_channel(1);
    let mut monitor = Monitor {
      incoming: &incoming,
      pending: Vec::new(),
      wake: &wake.waiting,
      children: vec![child],
    };
    assert_eq!(monitor.fallback(), Ok(Step::Again(Mode::Timed)));
    assert!(matches!(
      monitor.children.as_slice(),
      [WatchedChild { ready: None, .. }]
    ));
    drop(send);
    assert_eq!(
      monitor_turn(Mode::Timed).run(&mut monitor),
      Ok(Step::Again(Mode::Draining))
    );
    assert!(matches!(
      Semaphore::acquire(NonZeroU32::MIN).run(&mut &one),
      Err(Busy)
    ));
    drop(stdin);
    let Ok(patience) = Schedule::of(Duration::from_secs(3));
    let Ok(ended) = LiveClock::run(console_operating_system_waiting::until_handed(
      patience,
      &mut monitor,
      |owner| {
        Ok(match monitor_turn(Mode::Draining).run(owner) {
          Ok(Step::Halt(())) => Ready::Yes,
          Ok(Step::Again(_)) | Err(Endless) => Ready::NotYet,
        })
      },
    ));
    assert_eq!(ended, Outcome::Happened);
    let _returned = Semaphore::acquire(NonZeroU32::MIN)
      .run(&mut &one)
      .map_err(|_| io::ErrorKind::WouldBlock)?;
    Ok(())
  }

  #[test]
  fn an_earlier_child_cannot_hold_up_reaping_the_next_one() -> io::Result<()> {
    let Ok(mut slow_command) = Program::Cat.command();
    slow_command.stdin(Stdio::piped()).stdout(Stdio::null());
    let slow = spawn_in_background().run(&mut slow_command)?;
    let input = slow.stdin.ok_or(io::ErrorKind::BrokenPipe)?;

    let Ok(mut quick_command) = Program::True.command();
    let quick = spawn_in_background().run(&mut quick_command)?;
    let raw = i32::try_from(quick.id).map_err(io::Error::other)?;
    let pid = Pid::from_raw(raw).ok_or(io::ErrorKind::InvalidData)?;

    let Ok(reaped) = prepare_reaped(pid);
    drop(input);

    assert_eq!(reaped, Outcome::Happened);
    Ok(())
  }

  #[cfg(test)]
  fn prepare_reaped(pid: Pid) -> core::result::Result<Outcome, Never> {
    let Ok(patience) = Schedule::of(Duration::from_secs(3));
    LiveClock::run(until(patience, || {
      let state = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG,
      );
      Ok(match state {
        Err(Errno::CHILD) => Ready::Yes,
        Ok(_) => Ready::NotYet,
        Err(fault) => {
          console_core_logging::trace!("waiting for the child reaper: {fault}");

          Ready::NotYet
        }
      })
    }))
  }
}
