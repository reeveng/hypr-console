//! Two approved x86-64 packages for the installed application lifecycle test.
//! Each whole image fits in the same record as its durable publication number.
use super::{
  Address, Boot, Budget, Context, Error, Reserved, Task, boot_kernel, children, foreground::Stop,
};
use console_operating_system_consoleos::process_supervision::pipe::Child;
use console_operating_system_consoleos::programs::Exit;
use console_program_contract::configuration;

#[cfg(feature = "test-program")]
pub(crate) mod fixture;
mod installation;

pub(crate) use installation::{Change, Package};

const _: () = assert!(console_kernel::interrupts::USER_SYSCALL.0 == 0x80);

pub(crate) trait Packages {
  #[cfg(feature = "test-program")]
  fn test_program<'page>(
    &mut self,
    page: &'page mut [u8; 4096],
  ) -> Result<fixture::Program<'page>, configuration::Error>;

  fn installed(&mut self) -> Result<Package, configuration::Error>;

  fn change(&mut self, command: Change) -> Result<Package, configuration::Error>;
}

pub(crate) struct Live {
  system: Boot,
  child: Child,
  task: Task,
  baseline: (Budget, u64),
}

impl Live {
  pub(crate) fn launch(memory: &mut Reserved, installed: Package) -> Result<Self, Error> {
    match installed {
      Package::Empty => Err(Error::Program),
      Package::First | Package::Second => {
        let Ok(image) = installed.image();
        Self::start(memory, &image)
      }
    }
  }

  fn start(memory: &mut Reserved, image: &[u8]) -> Result<Self, Error> {
    let mut system = boot_kernel()?;
    let baseline = super::foreground::usage(&mut system)?;
    let child = Child::spawn(&mut system.kernel, system.root, system.root_job)?;
    let task = Self::load(&mut system, &child, memory, image)?;
    Ok(Self {
      system,
      child,
      task,
      baseline,
    })
  }

  fn load(
    system: &mut Boot,
    child: &Child,
    memory: &mut Reserved,
    image: &[u8],
  ) -> Result<Task, Error> {
    let process = child.running()?;
    let [_, _, space] = &mut memory.scheduled;
    let root = space.load(image)?;
    let bootstrap = Task::bootstrap(&mut system.kernel, process)?;
    let Ok(context) = Context::initial(0);
    Task::loaded(bootstrap, process, root, context)
  }

  pub(crate) fn resume(&mut self, stack: Address) -> Result<u64, Error> {
    let stop = self.task.foreground(stack, 32)?;

    match stop {
      Stop::Call => Ok(self.task.context.registers.rax),
      Stop::Fault => Err(Error::Program),
    }
  }

  #[doc = "The disposable guest borrows the same address-space slot as Probe. Only the native exit call is available."]
  #[cfg(feature = "test-program")]
  pub(crate) fn test(
    memory: &mut Reserved,
    stack: Address,
    program: fixture::Program<'_>,
  ) -> Result<u64, Error> {
    let Ok((code, offset)) = program.parts();
    let mut live = Self::start(memory, code)?;
    let status = live.exit_status(stack, offset);
    let exit = match &status {
      Ok(0) => Exit::Completed,
      Ok(1..) => Exit::Failed,
      Err(_trap_failure) => Exit::Failed,
    };
    live.finish(exit)?;
    status
  }

  #[cfg(feature = "test-program")]
  fn exit_status(&mut self, stack: Address, offset: u64) -> Result<u64, Error> {
    use console_operating_system_consoleos::interprocess_communication::system_call::EXIT;
    let entry = &mut self.task.context.instruction;
    let target = entry.checked_add(offset).ok_or(Error::Program)?;
    *entry = target;
    let call = self.resume(stack)?;

    match call {
      EXIT => Ok(self.task.context.registers.rdi),
      _ => Err(Error::Transport),
    }
  }

  pub(crate) fn close(self) -> Result<(), Error> {
    self.finish(Exit::Cancelled)
  }

  fn finish(mut self, exit: Exit) -> Result<(), Error> {
    self
      .child
      .finish(&mut self.system.kernel, self.task.process.id, exit)?;
    children::join(&mut self.child, &mut self.system.kernel, exit)?;
    super::foreground::verify_usage(&mut self.system, self.baseline)
  }
}
