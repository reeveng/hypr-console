//! A bounded, one-way progress pipe over a child's bootstrap channel.
//! The parent can drain buffered packets after the writer exits. A join
//! consumes the result only after the final packet and end of stream.
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};
use console_kernel::handles::{
  ChannelPacket, CreatedProcess, HandleError, HandleValue, Kernel, ProcessId,
};
use console_operating_system_consoleos_programs::Exit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
  Running(CreatedProcess),
  Draining {
    channel: HandleValue,
    process: HandleValue,
    exit: Exit,
  },
  Ended {
    process: HandleValue,
    exit: Exit,
  },
  Joined,
}

enum Request {
  Finish(ProcessId, Exit),
  Drained,
  Join,
}

enum Work {
  Exit(ProcessId),
  Kill(HandleValue),
  CloseChannel(HandleValue),
  CloseProcess(HandleValue, Exit),
  Refused(HandleError),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Exit(_) | Self::Kill(_) | Self::CloseProcess(..) => &[Service::Process],
      Self::CloseChannel(_) => &[Service::Channels],
      Self::Refused(_) => &[],
    })
  }
}

impl Work {
  #[must_use = "run this effect against the kernel for the spawning parent"]
  fn perform(self, parent: ProcessId) -> impl Effect<Option<Exit>, HandleError, Kernel> {
    move |kernel: &mut Kernel| match self {
      Self::Exit(source) => kernel.exit(source).map(|()| None),
      Self::Kill(process) => kernel.kill(parent, process).map(|()| None),
      Self::CloseChannel(channel) => kernel.close(parent, channel).map(|()| None),
      Self::CloseProcess(process, exit) => kernel.close(parent, process).map(|()| Some(exit)),
      Self::Refused(error) => Err(error),
    }
  }
}

impl State {
  fn running(self) -> Result<CreatedProcess, HandleError> {
    match self {
      Self::Running(process) => Ok(process),
      Self::Draining { .. } | Self::Ended { .. } | Self::Joined => Err(HandleError::BadState),
    }
  }

  fn finish(&mut self, source: ProcessId, exit: Exit) -> Result<Work, Never> {
    let active = self.running().and_then(|child| {
      (source == child.id)
        .then_some(child)
        .ok_or(HandleError::ProcessNotFound)
    });

    match active {
      Err(fault) => Ok(Work::Refused(fault)),
      Ok(running) => {
        *self = Self::Draining {
          channel: running.channel,
          process: running.process,
          exit,
        };

        Ok(match exit {
          Exit::Completed => Work::Exit(running.id),
          Exit::Cancelled | Exit::Failed => Work::Kill(running.process),
        })
      }
    }
  }

  fn drained(&mut self) -> Result<Work, Never> {
    Ok(match *self {
      Self::Draining {
        channel,
        process,
        exit,
      } => {
        *self = Self::Ended { process, exit };
        Work::CloseChannel(channel)
      }
      Self::Running(_) => Work::Refused(HandleError::PeerClosed),
      Self::Ended { .. } | Self::Joined => Work::Refused(HandleError::BadState),
    })
  }

  fn join(&mut self) -> Result<Work, Never> {
    Ok(match *self {
      Self::Ended { process, exit } => {
        *self = Self::Joined;
        Work::CloseProcess(process, exit)
      }
      Self::Running(_) | Self::Draining { .. } => Work::Refused(HandleError::ShouldWait),
      Self::Joined => Work::Refused(HandleError::BadState),
    })
  }
}

#[doc = "Owner = The spawning parent owns both handles charged to its job."]
#[doc = "Lifetime = 1 child from successful creation through drain and join."]
#[doc = "Cost = 1 kernel operation per transition and at most two live handles."]
#[doc = "Failure = A failed operation leaves the proposed transition uncommitted."]
#[doc = "Recovery = The owner can retry the failed step with the original handles."]
#[doc = "Late events = A stale source, repeated finish or second join is refused."]
#[doc = "Authorize Initialize by spawning parent -> none"]
#[doc = "Authorize Finish by process monitor -> Exit, Kill, Refused"]
#[doc = "Authorize Drained by channel reader -> CloseChannel, Refused"]
#[doc = "Authorize Join by spawning parent -> CloseProcess, Refused"]
impl SingleEffectMachine for State {
  type Input = CreatedProcess;
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    process: &CreatedProcess,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Running(*process),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let Ok(work) = match request {
      Request::Finish(source, exit) => state.finish(source, exit),
      Request::Drained => state.drained(),
      Request::Join => state.join(),
    };

    Ok(SingleTransition {
      state,
      effect: Some(work),
    })
  }
}

pub struct Child {
  parent: ProcessId,
  state: State,
}

impl Child {
  pub fn spawn(
    kernel: &mut Kernel,
    parent: ProcessId,
    job: HandleValue,
  ) -> Result<Self, HandleError> {
    Self::launch(parent, job).run(kernel)
  }

  #[doc = "Validate the parent's job handle and charge the job only at launch."]
  #[must_use = "run this effect against the kernel to create a child"]
  pub fn launch(parent: ProcessId, job: HandleValue) -> impl Effect<Self, HandleError, Kernel> {
    move |kernel: &mut Kernel| {
      let process = kernel.create_process(parent, job)?;
      let Ok(started) = State::initialize(&process, None);
      Ok(Self {
        parent,
        state: started.state,
      })
    }
  }

  pub fn running(&self) -> Result<CreatedProcess, HandleError> {
    self.state.running()
  }

  pub fn finish(
    &mut self,
    kernel: &mut Kernel,
    source: ProcessId,
    exit: Exit,
  ) -> Result<(), HandleError> {
    self
      .change(Request::Finish(source, exit))
      .run(kernel)
      .map(|_| ())
  }

  pub fn read(&mut self, kernel: &mut Kernel) -> Result<Option<ChannelPacket>, HandleError> {
    self.next_packet().run(kernel)
  }

  #[doc = "One nonblocking pull. ShouldWait leaves the stream open. None marks"]
  #[doc = "the end after both a confirmed exit and the last buffered packet."]
  #[must_use = "run this effect to request the next packet"]
  pub fn next_packet(&mut self) -> impl Effect<Option<ChannelPacket>, HandleError, Kernel> {
    move |kernel: &mut Kernel| {
      let channel = match self.state {
        State::Joined => return Err(HandleError::BadState),
        State::Ended { .. } => return Ok(None),
        State::Running(process) => process.channel,
        State::Draining { channel, .. } => channel,
      };

      self.receive(kernel, channel)
    }
  }

  fn receive(
    &mut self,
    kernel: &mut Kernel,
    channel: HandleValue,
  ) -> Result<Option<ChannelPacket>, HandleError> {
    match kernel.read_packet(self.parent, channel) {
      Ok(packet) => Ok(Some(packet)),
      Err(fault) => {
        (fault == HandleError::PeerClosed)
          .then_some(())
          .ok_or(fault)?;
        let _ = self.change(Request::Drained).run(kernel)?;
        Ok(None)
      }
    }
  }

  pub fn join(&mut self, kernel: &mut Kernel) -> Result<Exit, HandleError> {
    let exit = self.change(Request::Join).run(kernel)?;
    exit.ok_or(HandleError::BadState)
  }

  #[must_use = "run this effect to commit the child transition"]
  fn change(&mut self, request: Request) -> impl Effect<Option<Exit>, HandleError, Kernel> {
    move |kernel: &mut Kernel| {
      let mut proposed = self.state;
      let Ok(effect) = proposed.observe(request);
      let work = effect.ok_or(HandleError::BadState)?;

      let receipt = work.perform(self.parent).run(kernel)?;
      self.state = proposed;
      Ok(receipt)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_kernel::handles::ByteCount;

  #[test]
  fn dropped_work_neither_charges_a_job_nor_consumes_progress() -> Result<(), HandleError> {
    let mut system = Kernel::boot(ByteCount(262_144))?;
    let kernel = &mut system.kernel;
    let parent = system.root;
    let job = system.root_job;
    let baseline = kernel.budget(parent, job)?;
    drop(Child::launch(parent, job));
    assert_eq!(kernel.budget(parent, job), Ok(baseline));
    let mut child = Child::launch(parent, job).run(kernel)?;
    let running = child.running()?;
    write_progress(&mut child, kernel, running.id)?;
    drop(child.next_packet());
    assert_eq!(child.next_packet().run(kernel), Ok(Some([7; 24])));
    assert_eq!(child.finish(kernel, running.id, Exit::Completed), Ok(()));
    assert_eq!(child.next_packet().run(kernel), Ok(None));
    assert_eq!(child.join(kernel), Ok(Exit::Completed));
    assert_eq!(kernel.budget(parent, job), Ok(baseline));
    Ok(())
  }

  #[test]
  fn revoked_kill_authority_does_not_publish_an_exit() -> Result<(), HandleError> {
    let mut system = Kernel::boot(ByteCount(262_144))?;
    let kernel = &mut system.kernel;
    let parent = system.root;
    let job = system.root_job;
    let baseline = kernel.budget(parent, job)?;
    let mut child = Child::spawn(kernel, parent, job)?;
    let running = child.running()?;
    kernel.close(parent, running.process)?;
    assert_eq!(
      child.finish(kernel, running.id, Exit::Cancelled),
      Err(HandleError::BadHandle)
    );
    assert_eq!(child.running(), Ok(running));
    assert_eq!(kernel.exit(running.id), Ok(()));
    assert_eq!(kernel.close(parent, running.channel), Ok(()));
    assert_eq!(kernel.budget(parent, job), Ok(baseline));
    Ok(())
  }

  #[test]
  fn buffered_progress_precedes_the_only_exit_and_late_exit_cannot_hit_replacement()
  -> Result<(), HandleError> {
    let mut system = Kernel::boot(ByteCount(262_144))?;
    let kernel = &mut system.kernel;
    let parent = system.root;
    let job = system.root_job;
    let baseline = kernel.budget(parent, job)?;
    let mut previous = None;

    for exit in [Exit::Cancelled, Exit::Failed, Exit::Completed] {
      let mut child = Child::spawn(kernel, parent, job)?;
      let id = exercise(&mut child, kernel, previous, exit)?;
      assert_eq!(kernel.budget(parent, job), Ok(baseline));
      previous = Some(id);
    }

    Ok(())
  }

  fn exercise(
    child: &mut Child,
    kernel: &mut Kernel,
    previous: Option<ProcessId>,
    exit: Exit,
  ) -> Result<ProcessId, HandleError> {
    let running = child.running()?;
    let id = running.id;

    match previous {
      Some(old) => assert_eq!(
        child.finish(kernel, old, Exit::Failed),
        Err(HandleError::ProcessNotFound)
      ),
      None => {}
    }

    write_progress(child, kernel, id)?;
    assert_eq!(child.join(kernel), Err(HandleError::ShouldWait));
    child.finish(kernel, id, exit)?;
    assert_eq!(child.join(kernel), Err(HandleError::ShouldWait));
    assert_eq!(child.finish(kernel, id, exit), Err(HandleError::BadState));
    assert_eq!(child.read(kernel), Ok(Some([7; 24])));
    assert_eq!(child.read(kernel), Ok(None));
    assert_eq!(child.read(kernel), Ok(None));
    assert_eq!(child.join(kernel), Ok(exit));
    assert_eq!(child.read(kernel), Err(HandleError::BadState));
    assert_eq!(child.join(kernel), Err(HandleError::BadState));
    Ok(id)
  }

  fn write_progress(
    child: &mut Child,
    kernel: &mut Kernel,
    id: ProcessId,
  ) -> Result<(), HandleError> {
    assert_eq!(child.read(kernel), Err(HandleError::ShouldWait));
    let handles = kernel.handles(id)?;
    let output = handles.first().copied().ok_or(HandleError::BadHandle)?;
    kernel.write(id, output, &[7; 24], &[])
  }
}
