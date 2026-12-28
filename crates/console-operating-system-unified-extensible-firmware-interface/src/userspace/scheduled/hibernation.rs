//! Two separate QEMU boots, with only the marked VirtIO disk in common.
use super::{BootstrapProcessor, Context, Program, Reserved, RestrictedExecution, programs};
use crate::userspace::paging::STACK_TOP;
use crate::virtio_block::{Error, recovery::hibernation::ScratchDisk};
use console_core_arithmetic::WithinLimitsSubtract;
use console_kernel::hibernation::Checkpoint;
use console_kernel::interrupts::{Address, USER_SYSCALL};
use console_operating_system_sleep::{Effect, Progress, hibernate, restore};
use core::fmt;

pub(crate) enum Outcome {
  Saved,
  Resumed,
}

pub(crate) enum Failure {
  Storage(Error),
  Task(super::Error),
  Execution,
}

impl fmt::Display for Failure {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Storage(error) => write!(out, "{error}"),
      Self::Task(error) => write!(out, "{error}"),
      Self::Execution => out.write_str("unexpected user continuation"),
    }
  }
}

#[must_use = "provide the reserved task memory for hibernation"]
pub(crate) fn check(trap_stack: Address) -> impl Effect<Outcome, Failure, Reserved> {
  move |memory: &mut Reserved| run(memory, trap_stack)
}

fn run(memory: &mut Reserved, trap_stack: Address) -> Result<Outcome, Failure> {
  let (disk, space, root, image) = prepare_hibernation(memory)?;

  match image {
    Some(saved) => {
      let Ok(page) = space.task_stack();
      let Ok(mut context) = Context::from_image(saved, page);
      enter(&mut context, root, trap_stack)?;

      checked_program(context)
    }
    None => sleep_new_task(disk, space, root, trap_stack),
  }
}

fn sleep_new_task(
  disk: ScratchDisk<'_>,
  space: &mut crate::userspace::paging::AddressSpace,
  root: u64,
  trap_stack: Address,
) -> Result<Outcome, Failure> {
  let Ok(mut context) = Context::initial(0);
  enter(&mut context, root, trap_stack)?;

  match context.registers.rax {
    1 => {}
    _ => return Err(Failure::Execution),
  }

  let Ok(page) = space.task_stack();
  let Ok(saved) = context.capture(page);
  resume_after_hibernation(disk, saved)
}

fn checked_program(context: Context) -> Result<Outcome, Failure> {
  match context.registers.rax {
    42 => Ok(Outcome::Resumed),
    _ => Err(Failure::Execution),
  }
}

fn prepare_hibernation(
  memory: &mut Reserved,
) -> Result<
  (
    ScratchDisk<'_>,
    &mut crate::userspace::paging::AddressSpace,
    u64,
    Option<crate::virtio_block::recovery::hibernation::RestoredTask>,
  ),
  Failure,
> {
  BootstrapProcessor::run(memory.prepare())
    .map_err(super::Error::from)
    .map_err(Failure::Task)?;
  let program = Program::HIBERNATE.bytes().map_err(Failure::Task)?;
  let instruction = programs::resume_address().map_err(Failure::Task)?;
  let mut disk = ScratchDisk(Checkpoint {
    program,
    instruction,
    stack: STACK_TOP.within_limits_subtract(8),
  });
  let [space, ..] = &mut memory.scheduled;
  let root = space
    .load(program)
    .map_err(super::Error::from)
    .map_err(Failure::Task)?;
  let image = restore().run(&mut disk).map_err(Failure::Storage)?;
  Ok((disk, space, root, image))
}

fn resume_after_hibernation(
  mut disk: ScratchDisk<'_>,
  saved: console_kernel::hibernation::Image,
) -> Result<Outcome, Failure> {
  let progress = hibernate(saved).run(&mut disk).map_err(Failure::Storage)?;

  match progress {
    Progress::Committed => Ok(Outcome::Saved),
    Progress::Requested => Err(Failure::Execution),
  }
}

fn enter(context: &mut Context, root: u64, trap_stack: Address) -> Result<(), Failure> {
  let Ok(mut controls) = BootstrapProcessor::run(RestrictedExecution::acquire());
  let trap = context
    .restore(root, trap_stack)
    .run(&mut controls)
    .map_err(|_| Failure::Execution)?;

  const SYSTEM_CALL: u64 = USER_SYSCALL.0;

  match trap.reason {
    SYSTEM_CALL => Ok(()),
    _ => Err(Failure::Execution),
  }
}
