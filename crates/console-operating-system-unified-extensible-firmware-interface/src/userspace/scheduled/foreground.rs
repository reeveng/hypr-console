//! Bound a foreground turn by trap count. Probe, child tasks and desktop clients
//! share the timer and restore protocol. Each caller interprets the returned
//! syscall or invalid opcode according to its own process contract.
use super::{
  Address, Effect, Error, RestrictedExecution, Task, TaskTrap, Vector, classify, timer,
};
#[cfg(feature = "desktop-clients")]
use super::{Boot, BootstrapProcessor, Budget, SchedulingTimer};
use core::task::Poll;

pub(super) enum Stop {
  Call,
  Fault,
}

#[cfg(feature = "desktop-clients")]
pub(super) fn usage(system: &mut Boot) -> Result<(Budget, u64), Error> {
  let budget = system.kernel.budget(system.root, system.root_job)?;
  let objects = system.kernel.object_count()?;
  Ok((budget, objects))
}

#[cfg(feature = "desktop-clients")]
pub(super) fn verify_usage(system: &mut Boot, baseline: (Budget, u64)) -> Result<(), Error> {
  let after = usage(system)?;
  (after == baseline).then_some(()).ok_or(Error::Accounting)
}

impl Task {
  #[cfg(feature = "desktop-clients")]
  pub(super) fn foreground(&mut self, stack: Address, limit: u32) -> Result<Stop, Error> {
    let Ok(mut controls) = BootstrapProcessor::run(RestrictedExecution::acquire());
    let _timer =
      timer::LocalInterruptTimer::run(SchedulingTimer::start()).map_err(Error::Timer)?;

    for _ in 0..limit {
      let result = self.foreground_step(stack, &mut controls)?;

      match result {
        Poll::Pending => {}
        Poll::Ready(stop) => return Ok(stop),
      }
    }

    Err(Error::DispatchLimit)
  }

  pub(super) fn foreground_step(
    &mut self,
    stack: Address,
    controls: &mut RestrictedExecution,
  ) -> Result<Poll<Stop>, Error> {
    let trap = self
      .context
      .restore(self.root, stack)
      .run(controls)
      .map_err(|_| Error::Program)?;
    let Ok(arrival) = classify(Vector(trap.reason));

    interrupt(arrival)
  }
}

fn interrupt(arrival: TaskTrap) -> Result<Poll<Stop>, Error> {
  match arrival {
    TaskTrap::Timer => {
      let Ok(()) = timer::LocalInterruptTimer::run(timer::tick());
      Ok(Poll::Pending)
    }
    TaskTrap::Spurious => Ok(Poll::Pending),
    TaskTrap::SystemCall => Ok(Poll::Ready(Stop::Call)),
    TaskTrap::InvalidOpcode => Ok(Poll::Ready(Stop::Fault)),
    TaskTrap::Exception(_) => Err(Error::Program),
  }
}
