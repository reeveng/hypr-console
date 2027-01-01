//! A service and its driver each receive a private address space, a job
//! and one end of a new channel. Only the supervisor can launch this pair.
//! Reap both processes before the next operation can reuse either page set.

use super::{
  AddressSpace, Error, Kernel, TASK_SHARE, Task, Turn, context::Context, foreground::Stop,
  frame::Call, spawn,
};
use crate::{
  serial::Serial,
  timer::{self, LocalInterruptTimer},
};
use console_kernel::handles::{CreatedProcess, HandleValue, ProcessId};
use core::fmt::Write;
use core::{
  cell::{RefCell, RefMut},
  future::{Future, poll_fn},
  pin::pin,
  task::{self, Poll, Waker},
};

#[derive(Clone, Copy)]
pub(super) enum Behavior {
  Run,
  #[cfg(feature = "native-network")]
  Stall,
}

impl Behavior {
  pub(super) fn extension(self) -> u64 {
    match self {
      Self::Run => 0,
      #[cfg(feature = "native-network")]
      Self::Stall => 1,
    }
  }
}

pub(super) struct Pair<'a> {
  pub(super) service: &'a mut Task,
  pub(super) driver: &'a mut Task,
  pub(super) spaces: &'a mut [AddressSpace; 2],
}

pub(super) struct Pool<'a> {
  owner: ProcessId,
  provider_job: HandleValue,
  driver_job: HandleValue,
  spaces: &'a mut [AddressSpace; 2],
}

impl<'a> Pool<'a> {
  pub(super) fn reserve(
    kernel: &mut Kernel,
    owner: ProcessId,
    root_job: HandleValue,
    spaces: &'a mut [AddressSpace; 2],
  ) -> Result<Self, Error> {
    let provider_job = kernel.create_job(owner, root_job, TASK_SHARE)?;
    let driver_job = kernel.create_job(owner, root_job, TASK_SHARE)?;
    Ok(Self {
      owner,
      provider_job,
      driver_job,
      spaces,
    })
  }

  pub(super) fn borrow(&mut self) -> Pool<'_> {
    Pool {
      spaces: self.spaces,
      ..*self
    }
  }

  pub(super) fn release(&self, kernel: &mut Kernel) -> Result<(), Error> {
    for job in [self.driver_job, self.provider_job] {
      kernel.kill(self.owner, job)?;
      kernel.close(self.owner, job)?;
    }
    Ok(())
  }

  pub(super) async fn with_pair<T>(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    service: &[u8],
    driver: &[u8],
    run: impl AsyncFnOnce(Pair<'_>) -> Result<T, Error>,
  ) -> Result<T, Error> {
    let owner = self.owner;
    let before = self.charges(cpu)?;
    let [memory, link] = self.spaces;
    let mut first = Task::isolated(
      &mut *cpu.kernel()?,
      owner,
      self.provider_job,
      memory,
      service,
    )?;
    let result = Task::isolated(&mut *cpu.kernel()?, owner, self.driver_job, link, driver);
    let outcome = match result {
      Ok(mut second) => {
        let connected = connect(&mut *cpu.kernel()?, owner, &mut first, &mut second);
        let response = match connected {
          Ok(()) => {
            run(Pair {
              service: &mut first,
              driver: &mut second,
              spaces: self.spaces,
            })
            .await
          }
          Err(error) => Err(error),
        };
        destroy(&mut *cpu.kernel()?, owner, second.process).and(response)
      }
      Err(error) => Err(error),
    };
    destroy(&mut *cpu.kernel()?, owner, first.process)?;
    let after = self.charges(cpu)?;
    (before == after).then_some(()).ok_or(Error::Accounting)?;
    outcome
  }

  fn charges(&self, cpu: &Dispatch<'_, '_>) -> Result<[super::Budget; 2], Error> {
    let mut kernel = cpu.kernel()?;
    let provider = kernel.budget(self.owner, self.provider_job)?;
    let driver = kernel.budget(self.owner, self.driver_job)?;
    Ok([provider, driver])
  }
}

// The only shared state is borrowed for one trap or one IPC transition.
// A stopped task retains its context and ticket, never the CPU or kernel.
pub(super) struct Dispatch<'a, 'cpu> {
  kernel: RefCell<&'a mut Kernel>,
  turn: RefCell<&'a mut Turn<'cpu>>,
}

impl<'a, 'cpu> Dispatch<'a, 'cpu> {
  pub(super) fn new(kernel: &'a mut Kernel, turn: &'a mut Turn<'cpu>) -> Self {
    Self {
      kernel: RefCell::new(kernel),
      turn: RefCell::new(turn),
    }
  }

  pub(super) fn kernel(&self) -> Result<RefMut<'_, Kernel>, Error> {
    let kernel = self
      .kernel
      .try_borrow_mut()
      .map_err(|_| Error::Accounting)?;
    Ok(RefMut::map(kernel, |value| &mut **value))
  }

  fn step(&self, task: &mut Task) -> Result<Poll<Stop>, Error> {
    let mut turn = self.turn.try_borrow_mut().map_err(|_| Error::Accounting)?;
    task.foreground_step(turn.stack, turn.controls)
  }
}

// These futures are driven only by the supervisor. Every suspension is an
// explicit handoff before a trap or between device polls. The call, trap and
// device budgets bound all paths, including those that produce no syscalls.
pub(super) fn run<T>(work: impl Future<Output = T>) -> T {
  run_with(work, &mut || {})
}

pub(super) fn run_with<T>(work: impl Future<Output = T>, peer: &mut dyn FnMut()) -> T {
  // SAFETY REVIEW: owner=supervisor | bounds=one stack-pinned future | lifetime=until the result is returned | synchronization=exclusive polling on the bootstrap processor
  let mut task = pin!(work);

  let mut cx = task::Context::from_waker(Waker::noop());

  loop {
    let step = task.as_mut().poll(&mut cx);

    match step {
      Poll::Ready(value) => return value,
      Poll::Pending => peer(),
    }
  }
}

// One peer turn per handoff. Return each result to its own client as soon
// as it is ready, and always drive an unfinished peer through teardown.
#[cfg(feature = "native-network")]
pub(super) fn alongside<A, B>(
  work: impl Future<Output = A>,
  client: impl FnOnce(&mut dyn FnMut()) -> B,
) -> (A, B) {
  // SAFETY REVIEW: owner=supervisor | bounds=one stack-pinned peer | lifetime=through client return and peer cleanup | synchronization=one exclusive poll per handoff
  let mut peer = pin!(work);
  let mut cx = task::Context::from_waker(Waker::noop());
  let mut result = Poll::Pending;
  let reply = client(&mut || match result {
    Poll::Pending => result = peer.as_mut().poll(&mut cx),
    Poll::Ready(_) => {}
  });
  let completed = match result {
    Poll::Ready(value) => value,
    Poll::Pending => run(peer),
  };
  (completed, reply)
}

async fn yield_turn() {
  let mut state = Poll::Pending;
  poll_fn(|_| core::mem::replace(&mut state, Poll::Ready(()))).await
}

fn connect(
  kernel: &mut Kernel,
  owner: ProcessId,
  first: &mut Task,
  second: &mut Task,
) -> Result<(), Error> {
  let (near, far) = kernel.create_channel(owner)?;

  if let Err(error) = deliver(kernel, owner, near, first) {
    kernel.close(owner, far)?;
    return Err(error);
  }

  deliver(kernel, owner, far, second)
}

fn deliver(
  kernel: &mut Kernel,
  owner: ProcessId,
  endpoint: HandleValue,
  task: &mut Task,
) -> Result<(), Error> {
  if let Err(error) = kernel.write(owner, task.process.channel, &[], &[endpoint]) {
    kernel.close(owner, endpoint)?;
    return Err(Error::Handle(error));
  }

  let message = kernel.read(task.process.id, task.bootstrap)?;
  kernel.close(task.process.id, task.bootstrap)?;

  match (message.bytes.as_slice(), message.handles.as_slice()) {
    ([], [handle]) => {
      let Ok(()) = task.grant_channel(*handle);
      Ok(())
    }
    _ => Err(Error::Transport),
  }
}

fn destroy(kernel: &mut Kernel, owner: ProcessId, process: CreatedProcess) -> Result<(), Error> {
  kernel.kill(owner, process.process)?;
  kernel.close(owner, process.channel)?;
  kernel.close(owner, process.process)?;
  Ok(())
}

// Services compute between calls. A driver may have to wait for the other
// device to make progress across many polls under host I/O contention.
const SERVICE_TRAPS: u32 = 64;
pub(super) const DRIVER_TRAPS: u32 = 1024;

impl Task {
  fn isolated(
    kernel: &mut Kernel,
    owner: ProcessId,
    job: HandleValue,
    space: &mut AddressSpace,
    image: &[u8],
  ) -> Result<Self, Error> {
    let root = space.load(image)?;
    let process = spawn(kernel, owner, job)?;
    let Ok(context) = Context::initial(0);
    let result = Self::bootstrap(kernel, process)
      .and_then(|bootstrap| Self::loaded(bootstrap, process, root, context));

    match result {
      Ok(task) => Ok(task),
      Err(error) => destroy(kernel, owner, process).and(Err(error)),
    }
  }

  pub(super) async fn until_call(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    remaining: &mut u32,
  ) -> Result<Call, Error> {
    let Ok(handle) = self.endpoint.wire_number();

    let mut preemptions = 0_u32;

    for _ in 0..(*remaining).min(DRIVER_TRAPS) {
      yield_turn().await;
      *remaining = remaining.checked_sub(1).ok_or(Error::DispatchLimit)?;
      let Ok(before) = LocalInterruptTimer::run(timer::ticks());
      let event = cpu.step(self)?;

      match event {
        Poll::Pending => {
          let Ok(after) = LocalInterruptTimer::run(timer::ticks());
          match after.checked_sub(before) {
            Some(0) => continue,
            Some(_) => preemptions = preemptions.checked_add(1).ok_or(Error::Accounting)?,
            None => return Err(Error::Accounting),
          }

          match preemptions {
            2 => {
              let _trace = writeln!(
                Serial,
                "console-kernel: timer preempted {:?} twice at {:#x}\r",
                self.process.id, self.context.instruction
              );
            }
            _ => {}
          }
        }
        Poll::Ready(Stop::Fault) => return Err(Error::Program),
        Poll::Ready(Stop::Call) => {
          let Ok(call) = self.context.call();
          return (call.handle == handle)
            .then_some(call)
            .ok_or(Error::Transport);
        }
      }
    }

    let _trace = writeln!(
      Serial,
      "console-kernel: trap limit reached for {:?}\r",
      self.process.id
    );
    Err(Error::DispatchLimit)
  }

  pub(super) async fn next_call(&mut self, cpu: &Dispatch<'_, '_>) -> Result<Call, Error> {
    let mut remaining = SERVICE_TRAPS;
    self.until_call(cpu, &mut remaining).await
  }
}
