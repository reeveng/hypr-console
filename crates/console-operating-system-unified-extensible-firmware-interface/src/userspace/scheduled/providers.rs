//! A service and its driver each receive a private address space, a job
//! and one end of a new channel. Only the supervisor can launch this pair.
//! Reap both processes before the next operation can reuse either page set.

use super::{
  AddressSpace, Error, Kernel, Task, Turn, context::Context, foreground::Stop, frame::Call,
  session::Host, spawn,
};
use console_kernel::handles::{CreatedProcess, HandleValue, ProcessId};
use core::task::Poll;

pub(super) struct Pair<'a> {
  pub(super) service: &'a mut Task,
  pub(super) driver: &'a mut Task,
  pub(super) spaces: &'a mut [AddressSpace; 2],
}

impl Host<'_, '_> {
  pub(super) fn with_pair<T>(
    &mut self,
    service: &[u8],
    driver: &[u8],
    run: impl FnOnce(&mut Kernel, &mut Turn<'_>, Pair<'_>) -> Result<T, Error>,
  ) -> Result<T, Error> {
    let [memory, link] = self.spaces;
    let owner = self.owner;
    let mut first = Task::isolated(self.kernel, owner, self.provider_job, memory, service)?;
    let result = Task::isolated(self.kernel, owner, self.driver_job, link, driver);
    let outcome = match result {
      Ok(mut second) => {
        let connected = connect(self.kernel, owner, &mut first, &mut second);
        let response = connected.and_then(|()| {
          run(
            self.kernel,
            &mut self.turn,
            Pair {
              service: &mut first,
              driver: &mut second,
              spaces: self.spaces,
            },
          )
        });
        destroy(self.kernel, owner, second.process).and(response)
      }
      Err(error) => Err(error),
    };
    destroy(self.kernel, owner, first.process).and(outcome)
  }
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

  pub(super) fn until_call(
    &mut self,
    turn: &mut Turn<'_>,
    remaining: &mut u32,
  ) -> Result<Call, Error> {
    let Ok(handle) = self.endpoint.wire_number();

    for _ in 0..*remaining {
      *remaining = remaining.checked_sub(1).ok_or(Error::DispatchLimit)?;
      let event = self.foreground_step(turn.stack, turn.controls)?;

      match event {
        Poll::Pending => {}
        Poll::Ready(Stop::Fault) => return Err(Error::Program),
        Poll::Ready(Stop::Call) => {
          let Ok(call) = self.context.call();
          return (call.handle == handle)
            .then_some(call)
            .ok_or(Error::Transport);
        }
      }
    }

    Err(Error::DispatchLimit)
  }

  pub(super) fn next_call(&mut self, turn: &mut Turn<'_>) -> Result<Call, Error> {
    self.until_call(turn, &mut 64)
  }
}
