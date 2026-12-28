//! One interactive child at a time. A blocked input operation retains the
//! original user stack and register file across focus changes and seat locks.
use super::foreground::{usage, verify_usage};
use super::{
  Address, Boot, BootstrapProcessor, Budget, Error, Kernel, ProcessId, Program, Reserved,
  RestrictedExecution, SchedulingTimer, Task, boot_kernel,
  children::{self, Pause},
  programs, timer,
};
use console_kernel::programs::Exit;
use console_operating_system_consoleos::process_supervision::pipe::Child;

mod lifecycle;
use console_core_state_machine::portable::Effect;
pub(crate) use lifecycle::Command;
use lifecycle::{Launch, Plan, Wait};

pub(crate) enum Notice {
  Waiting(u64),
  Full,
  Busy,
  Joined(Exit),
  Empty,
}

struct Running {
  child: Child,
  task: Task,
}

pub(crate) struct Terminal {
  system: Boot,
  baseline: (Budget, u64),
  active: Option<(Running, Wait)>,
  previous: Option<ProcessId>,
  sequence: u64,
}

impl Terminal {
  pub(crate) fn new() -> Result<Self, Error> {
    let mut system = boot_kernel()?;
    let baseline = usage(&mut system)?;
    Ok(Self {
      system,
      baseline,
      active: None,
      previous: None,
      sequence: 2,
    })
  }

  #[must_use = "provide this session's reserved child address space"]
  pub(crate) fn apply(
    &mut self,
    command: Command,
    stack: Address,
  ) -> impl Effect<Notice, Error, Reserved> {
    move |memory: &mut Reserved| {
      let waiting = self.active.as_ref().map(|(_, wait)| *wait);
      let Ok(plan) = command.plan(waiting);

      match plan {
        Plan::Start(mode) => self.start(mode, memory, stack),
        Plan::Resume(token) => self.resume(token, stack),
        Plan::Cancel => self.cancel(),
        Plan::Busy => Ok(Notice::Busy),
        Plan::Empty => Ok(Notice::Empty),
      }
    }
  }

  fn cancel(&mut self) -> Result<Notice, Error> {
    let (running, wait) = self.active.take().ok_or(Error::Accounting)?;
    self.finish(running, wait, Exit::Cancelled)
  }

  fn resume(&mut self, token: u64, stack: Address) -> Result<Notice, Error> {
    let (mut running, wait) = self.active.take().ok_or(Error::Accounting)?;
    running.task.context.registers.rax = programs::OK;
    running.task.context.registers.rcx = token;
    let stopped = dispatch(&mut running.task, &mut self.system.kernel, stack)?;

    match stopped {
      Pause::Exit(exit) => self.finish(running, wait, exit),
      Pause::Full | Pause::Input(_) => Err(Error::Transport),
    }
  }

  fn mode(&mut self, request: Launch) -> Result<u64, Error> {
    match request {
      Launch::Input => {
        let next = self.sequence.checked_add(1).ok_or(Error::Accounting)?;
        self.sequence = next;
        Ok(next)
      }
      Launch::Stream => Ok(0),
      Launch::Fault => Ok(1),
    }
  }

  fn start(
    &mut self,
    request: Launch,
    memory: &mut Reserved,
    stack: Address,
  ) -> Result<Notice, Error> {
    let mode = self.mode(request)?;
    let mut running = self.spawn(memory, mode)?;
    let stopped = dispatch(&mut running.task, &mut self.system.kernel, stack)?;
    self.observe(running, stopped, mode)
  }

  fn spawn(&mut self, memory: &mut Reserved, mode: u64) -> Result<Running, Error> {
    let system = &mut self.system;
    let mut child = Child::spawn(&mut system.kernel, system.root, system.root_job)?;
    children::check_stale(&mut child, &mut system.kernel, self.previous)?;
    let process = child.running()?;
    let [space, ..] = &mut memory.scheduled;
    let mut task = Task::start(&mut system.kernel, process, space, Program::CHILD, mode)?;
    let Ok(()) = task.grant_channel(task.bootstrap);
    Ok(Running { child, task })
  }

  fn observe(
    &mut self,
    mut running: Running,
    stopped: Pause,
    mode: u64,
  ) -> Result<Notice, Error> {
    let (wait, notice) = match (mode, stopped) {
      (0, Pause::Full) => (Wait::Space, Notice::Full),
      (1, Pause::Exit(Exit::Failed)) => return self.finish(running, Wait::Space, Exit::Failed),
      (3.., Pause::Input(marker)) => {
        self.verify_marker(&mut running.child, (mode, marker))?;
        (Wait::Key(marker), Notice::Waiting(marker))
      }
      (_, Pause::Full | Pause::Input(_) | Pause::Exit(_)) => return Err(Error::Program),
    };
    self.active = Some((running, wait));
    Ok(notice)
  }

  fn verify_marker(
    &mut self,
    child: &mut Child,
    (mode, marker): (u64, u64),
  ) -> Result<(), Error> {
    let () = (mode == marker).then_some(()).ok_or(Error::Program)?;
    let received = child.read(&mut self.system.kernel)?;
    let packet = received.ok_or(Error::Transport)?;
    let expected = [marker.to_le_bytes(), [0; 8], marker.to_le_bytes()];
    (packet == expected.as_flattened())
      .then_some(())
      .ok_or(Error::Transport)
  }

  fn finish(&mut self, mut running: Running, wait: Wait, exit: Exit) -> Result<Notice, Error> {
    let process = running.child.running()?;
    let kernel = &mut self.system.kernel;
    running.child.finish(kernel, process.id, exit)?;
    wait.reap(&mut running.child, kernel, exit)?;
    self.previous = Some(process.id);
    verify_usage(&mut self.system, self.baseline)?;
    Ok(Notice::Joined(exit))
  }
}

impl Wait {
  fn reap(self, child: &mut Child, kernel: &mut Kernel, exit: Exit) -> Result<(), Error> {
    match self {
      Self::Key(_) => children::join(child, kernel, exit),
      Self::Space => children::drain(child, kernel, exit),
    }
  }
}

fn dispatch(task: &mut Task, kernel: &mut Kernel, stack: Address) -> Result<Pause, Error> {
  let Ok(mut controls) = BootstrapProcessor::run(RestrictedExecution::acquire());
  let _timer = timer::LocalInterruptTimer::run(SchedulingTimer::start()).map_err(Error::Timer)?;
  children::run(task, kernel, stack, &mut controls)
}

#[doc = "Run a job without file, input or display grants while the editor waits for its receipt."]
pub(crate) struct Worker {
  system: Boot,
  child: Child,
  task: Task,
  baseline: (Budget, u64),
  observed: Progress,
}

enum Progress {
  New,
  Preempted,
  Reported,
}

impl Worker {
  pub(crate) fn turn(
    active: &mut Option<Self>,
    pending: Option<()>,
    memory: &mut Reserved,
    stack: Address,
  ) -> Result<(), Error> {
    let worker = match (pending, active.as_mut()) {
      (None, _) => return Self::stop(active),
      (Some(()), Some(running)) => running,
      (Some(()), None) => {
        let started = Self::start(memory)?;
        active.insert(started)
      }
    };
    worker.dispatch(stack)
  }

  fn start(memory: &mut Reserved) -> Result<Self, Error> {
    let mut system = boot_kernel()?;
    let baseline = usage(&mut system)?;
    let child = Child::spawn(&mut system.kernel, system.root, system.root_job)?;
    let [_, space, _] = &mut memory.scheduled;
    let running_child = child.running()?;
    let task = Task::start(&mut system.kernel, running_child, space, Program::BUSY, 0)?;
    Ok(Self {
      system,
      child,
      task,
      baseline,
      observed: Progress::New,
    })
  }

  fn dispatch(&mut self, stack: Address) -> Result<(), Error> {
    use super::{Vector, classify};
    let before = self.task.context.registers.rax;
    let Ok(mut controls) = BootstrapProcessor::run(RestrictedExecution::acquire());
    let _timer =
      timer::LocalInterruptTimer::run(SchedulingTimer::start()).map_err(Error::Timer)?;
    let trap = self
      .task
      .context
      .restore(self.task.root, stack)
      .run(&mut controls)
      .map_err(|_| Error::Program)?;
    let Ok(arrival) = classify(Vector(trap.reason));

    self.interrupt(arrival, before)
  }

  fn interrupt(&mut self, arrival: super::TaskTrap, before: u64) -> Result<(), Error> {
    use super::TaskTrap;

    match arrival {
      TaskTrap::Timer => {
        let Ok(()) = timer::LocalInterruptTimer::run(timer::tick());
        self.record_progress(before)
      }
      TaskTrap::Spurious => Ok(()),
      TaskTrap::InvalidOpcode | TaskTrap::Exception(_) | TaskTrap::SystemCall => {
        Err(Error::Program)
      }
    }
  }

  fn record_progress(&mut self, before: u64) -> Result<(), Error> {
    use core::cmp::Ordering::{Equal, Greater, Less};

    match (&self.observed, self.task.context.registers.rax.cmp(&before)) {
      (_, Less | Equal) | (Progress::Reported, _) => {}
      (Progress::New, Greater) => self.observed = Progress::Preempted,
      (Progress::Preempted, Greater) => {
        self.observed = Progress::Reported;
        let Ok(()) = crate::serial::PrimarySerialPort::run(crate::serial::print(
          "console-kernel: Worker preempted and resumed while Editor waited",
        ));
      }
    }

    Ok(())
  }

  pub(crate) fn stop(active: &mut Option<Self>) -> Result<(), Error> {
    let mut worker = match active.take() {
      Some(running) => running,
      None => return Ok(()),
    };

    let kernel = &mut worker.system.kernel;
    worker
      .child
      .finish(kernel, worker.task.process.id, Exit::Cancelled)?;
    children::join(&mut worker.child, kernel, Exit::Cancelled)?;
    verify_usage(&mut worker.system, worker.baseline)
  }
}
