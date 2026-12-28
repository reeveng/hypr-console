//! Run three successive children on the retired service's address-space slot.
//! Keep the parent and kernel alive across cancellation, fault and clean exit.
use super::{
  Address, Arguments, Caller, Client, Command, Error, HandleError, Kernel, Packet, Registers,
  RestrictedExecution, Task, decode, foreground::Stop, programs,
};
#[cfg(feature = "native-session")]
use super::{Budget, Program, Runtime, Serial};
use console_core_arithmetic::WithinLimitsAdd;
use console_kernel::handles::{ProcessId, WAITING_MESSAGES_LIMIT};
use console_kernel::programs::Exit;
use console_operating_system_consoleos::process_supervision::pipe::Child;
#[cfg(feature = "native-session")]
use core::fmt::Write;
use core::task::Poll;

pub(super) enum Pause {
  Exit(Exit),
  Full,
  Input(u64),
}

#[cfg(feature = "native-session")]
impl Runtime<'_> {
  pub(super) fn check_children(
    &mut self,
    stack: Address,
    controls: &mut RestrictedExecution,
  ) -> Result<(), Error> {
    let baseline = self.child_usage()?;
    let mut previous = None;

    for (mode, expected) in [
      (0, Exit::Cancelled),
      (1, Exit::Failed),
      (2, Exit::Completed),
    ] {
      let id = self.check_child((mode, expected), previous, stack, controls)?;
      previous = Some(id);
      let after = self.child_usage()?;
      let () = (after == baseline).then_some(()).ok_or(Error::Accounting)?;
      let _written = writeln!(
        Serial,
        "console-kernel: progress pipe drained to EOF and joined {expected:?} once\r"
      );
    }

    Ok(())
  }

  fn child_usage(&mut self) -> Result<(Budget, u64), Error> {
    let budget = self
      .kernel
      .budget(self.parent.process, self.parent.root_job)?;
    let objects = self.kernel.object_count()?;
    Ok((budget, objects))
  }

  fn check_child(
    &mut self,
    (mode, expected): (u64, Exit),
    previous: Option<ProcessId>,
    stack: Address,
    controls: &mut RestrictedExecution,
  ) -> Result<ProcessId, Error> {
    let (mut child, mut task) = self.launch_child(mode, previous)?;
    let pause = run(&mut task, &mut self.kernel, stack, controls)?;
    let exit = outcome(pause, expected)?;
    child.finish(&mut self.kernel, task.process.id, exit)?;
    drain(&mut child, &mut self.kernel, exit)?;
    Ok(task.process.id)
  }

  fn launch_child(
    &mut self,
    mode: u64,
    previous: Option<ProcessId>,
  ) -> Result<(Child, Task), Error> {
    let mut child = Child::spawn(&mut self.kernel, self.parent.process, self.parent.root_job)?;
    check_stale(&mut child, &mut self.kernel, previous)?;
    let process = child.running()?;
    let mut task = Task::start(
      &mut self.kernel,
      process,
      self.server_space,
      Program::CHILD,
      mode,
    )?;
    let Ok(()) = task.grant_channel(task.bootstrap);
    Ok((child, task))
  }
}

#[cfg(feature = "native-session")]
fn outcome(pause: Pause, expected: Exit) -> Result<Exit, Error> {
  let exit = match pause {
    Pause::Exit(exit) => exit,
    Pause::Full => Exit::Cancelled,
    Pause::Input(_unexpected_identifier) => return Err(Error::Transport),
  };
  (exit == expected).then_some(exit).ok_or(Error::Program)
}

pub(super) fn check_stale(
  child: &mut Child,
  kernel: &mut Kernel,
  previous: Option<ProcessId>,
) -> Result<(), Error> {
  let retired = match previous {
    Some(matched_retired) => matched_retired,
    None => return Ok(()),
  };

  match child.finish(kernel, retired, Exit::Completed) {
    Err(HandleError::ProcessNotFound) => Ok(()),
    Ok(()) | Err(_) => Err(Error::Accounting),
  }
}

pub(super) fn run(
  task: &mut Task,
  kernel: &mut Kernel,
  stack: Address,
  controls: &mut RestrictedExecution,
) -> Result<Pause, Error> {
  for _ in 0..super::DISPATCH_LIMIT {
    let stopped = task.foreground_step(stack, controls)?;
    let result = handle_stop(stopped, task, kernel)?;

    match result {
      None => {}
      Some(pause) => return Ok(pause),
    }
  }

  Err(Error::DispatchLimit)
}

fn handle_stop(
  stopped: Poll<Stop>,
  task: &mut Task,
  kernel: &mut Kernel,
) -> Result<Option<Pause>, Error> {
  match stopped {
    Poll::Pending => Ok(None),
    Poll::Ready(Stop::Fault) => Ok(Some(Pause::Exit(Exit::Failed))),
    Poll::Ready(Stop::Call) => syscall(task, kernel),
  }
}

fn syscall(task: &mut Task, kernel: &mut Kernel) -> Result<Option<Pause>, Error> {
  let Registers {
    rax: number,
    rdi: handle,
    rsi: identifier,
    rdx: operation,
    rcx: value,
    ..
  } = task.context.registers;
  let Ok(channel) = task.endpoint.wire_number();
  let Ok(command) = decode(
    Caller::Client { channel },
    Arguments {
      number,
      handle,
      identifier,
      operation,
      value,
    },
  );

  match command {
    Command::Exit(0) => Ok(Some(Pause::Exit(Exit::Completed))),
    Command::Client(Client::Take(id)) => Ok(Some(Pause::Input(id.0))),
    Command::Client(Client::Submit(packet)) => submit(task, kernel, packet),
    Command::Client(Client::Call(_) | Client::Cancel(_) | Client::Restart)
    | Command::Server(_)
    | Command::Exit(1..)
    | Command::Heartbeat
    | Command::Rejected => Err(Error::Transport),
  }
}

#[doc = "A full pipe parks the child until the parent cancels it."]
fn submit(task: &mut Task, kernel: &mut Kernel, packet: Packet) -> Result<Option<Pause>, Error> {
  let () = packet
    .operation
    .is_none()
    .then_some(())
    .ok_or(Error::Transport)?;
  let bytes = [
    packet.identifier.0.to_le_bytes(),
    [0; 8],
    packet.value.to_le_bytes(),
  ];

  match kernel.write(task.process.id, task.endpoint, bytes.as_flattened(), &[]) {
    Ok(()) => {
      task.context.registers.rax = programs::OK;
      Ok(None)
    }
    Err(HandleError::ChannelFull) => Ok(Some(Pause::Full)),
    Err(error) => Err(Error::Handle(error)),
  }
}

pub(super) fn drain(child: &mut Child, kernel: &mut Kernel, exit: Exit) -> Result<(), Error> {
  let count = match exit {
    Exit::Cancelled => WAITING_MESSAGES_LIMIT,
    Exit::Completed | Exit::Failed => 1,
  };

  for index in 0..count {
    let value = u64::from(index).within_limits_add(1).to_le_bytes();
    let expected = [value, [0; 8], value];
    check_message(child, kernel, expected)?;
  }

  join(child, kernel, exit)
}

fn check_message(
  child: &mut Child,
  kernel: &mut Kernel,
  expected: [[u8; 8]; 3],
) -> Result<(), Error> {
  let received = child.read(kernel)?;
  let actual = received.ok_or(Error::Transport)?;
  (actual == expected.as_flattened())
    .then_some(())
    .ok_or(Error::Transport)
}

pub(super) fn join(child: &mut Child, kernel: &mut Kernel, exit: Exit) -> Result<(), Error> {
  let trailing = child.read(kernel)?;
  trailing.is_none().then_some(()).ok_or(Error::Transport)?;
  let joined = child.join(kernel)?;
  let () = (joined == exit).then_some(()).ok_or(Error::Accounting)?;
  (child.join(kernel) == Err(HandleError::BadState))
    .then_some(())
    .ok_or(Error::Accounting)
}
