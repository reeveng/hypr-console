//! A bounded, one-way progress pipe over a child's bootstrap channel.
//! The parent can drain buffered packets after the writer exits. A join
//! consumes the result only after the final packet and end of stream.
use console_kernel::handles::{
  ChannelPacket, CreatedProcess, HandleError, HandleValue, Kernel, ProcessId,
};
use console_kernel::programs::Exit;

#[derive(Clone, Copy)]
enum State {
  Running,
  Draining(Exit),
  Ended(Exit),
  Joined,
}

pub struct Child {
  parent: ProcessId,
  process: CreatedProcess,
  state: State,
}

impl Child {
  pub fn spawn(
    kernel: &mut Kernel,
    parent: ProcessId,
    job: HandleValue,
  ) -> Result<Self, HandleError> {
    let process = kernel.create_process(parent, job)?;
    Ok(Self {
      parent,
      process,
      state: State::Running,
    })
  }

  pub fn running(&self) -> Result<CreatedProcess, HandleError> {
    match self.state {
      State::Running => Ok(self.process),
      State::Draining(_) | State::Ended(_) | State::Joined => Err(HandleError::BadState),
    }
  }

  pub fn finish(
    &mut self,
    kernel: &mut Kernel,
    source: ProcessId,
    exit: Exit,
  ) -> Result<(), HandleError> {
    let running = self.running()?;
    (source == running.id)
      .then_some(())
      .ok_or(HandleError::ProcessNotFound)?;

    match exit {
      Exit::Completed => kernel.exit(source),
      Exit::Cancelled | Exit::Failed => kernel.kill(self.parent, running.process),
    }?;

    self.state = State::Draining(exit);
    Ok(())
  }

  pub fn read(&mut self, kernel: &mut Kernel) -> Result<Option<ChannelPacket>, HandleError> {
    match self.state {
      State::Joined => Err(HandleError::BadState),
      State::Ended(_) => Ok(None),
      State::Running | State::Draining(_) => self.receive(kernel),
    }
  }

  fn receive(&mut self, kernel: &mut Kernel) -> Result<Option<ChannelPacket>, HandleError> {
    match (
      kernel.read_packet(self.parent, self.process.channel),
      self.state,
    ) {
      (Err(HandleError::PeerClosed), State::Draining(exit)) => {
        kernel.close(self.parent, self.process.channel)?;
        self.state = State::Ended(exit);
        Ok(None)
      }
      (result, _) => result.map(Some),
    }
  }

  pub fn join(&mut self, kernel: &mut Kernel) -> Result<Exit, HandleError> {
    match self.state {
      State::Running | State::Draining(_) => Err(HandleError::ShouldWait),
      State::Joined => Err(HandleError::BadState),
      State::Ended(exit) => {
        kernel.close(self.parent, self.process.process)?;
        self.state = State::Joined;
        Ok(exit)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_kernel::handles::ByteCount;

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
    child.finish(kernel, id, exit)?;
    assert_eq!(child.join(kernel), Err(HandleError::ShouldWait));
    assert_eq!(child.finish(kernel, id, exit), Err(HandleError::BadState));
    assert_eq!(child.read(kernel), Ok(Some([7; 24])));
    assert_eq!(child.read(kernel), Ok(None));
    assert_eq!(child.join(kernel), Ok(exit));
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
