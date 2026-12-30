//! The supervisor gives each foreground client a private page of code and
//! stack. No task receives a disk address or a pointer to another stack.
//! A storage trap is served only during the matching, approved host call.
use super::{
  Address, AddressSpace, Boot, Budget, Error, Program, Reserved, Task, boot_kernel, children,
  foreground::{Stop, usage, verify_usage},
};
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::programs::Exit;
use console_operating_system_consoleos::{
  files::document::Revision, process_supervision::pipe::Child,
};
use console_program_contract::configuration;

pub(crate) mod draft;
use draft::{DocumentReading, DocumentWriting, Submission};

#[derive(Clone, Copy)]
pub(crate) enum Owner {
  Editor,
  Reader,
}

pub(crate) enum Edit<'a> {
  Append(&'a [u8]),
  Backspace,
  Show,
}

pub(crate) trait ClientIo: DocumentReading + DocumentWriting + StorageReplacement {
  fn edit(&mut self, owner: Owner, action: Edit<'_>) -> Result<[u8; 64], configuration::Error>;

  fn finish_save(&mut self) -> Result<(), configuration::Error>;

  fn acknowledge_write(&mut self, number: u64) -> Result<(), configuration::Error>;
}

pub(crate) trait StorageReplacement {
  fn replace_service(&mut self) -> Result<(), configuration::Error>;
}

struct Process {
  child: Child,
  task: Task,
}

impl Process {
  fn start(system: &mut Boot, space: &mut AddressSpace, program: Program) -> Result<Self, Error> {
    let child = Child::spawn(&mut system.kernel, system.root, system.root_job)?;
    let process = child.running()?;
    let task = Task::start(&mut system.kernel, process, space, program, 0)?;
    Ok(Self { child, task })
  }

  fn finish(&mut self, system: &mut Boot, exit: Exit) -> Result<(), Error> {
    self
      .child
      .finish(&mut system.kernel, self.task.process.id, exit)?;
    children::join(&mut self.child, &mut system.kernel, exit)
  }

  fn run(&mut self, stack: Address, (command, argument): (u64, u64)) -> Result<Stop, Error> {
    self.task.context.registers.rax = command;
    self.task.context.registers.rcx = argument;
    self.task.foreground(stack, 64)
  }

  fn request(
    &mut self,
    stack: Address,
    command: (u64, u64),
  ) -> Result<(u64, u64), configuration::Error> {
    match self.run(stack, command) {
      Ok(Stop::Call) => Ok((
        self.task.context.registers.rax,
        self.task.context.registers.rcx,
      )),
      Ok(Stop::Fault) | Err(_) => Err(configuration::Error::Unavailable),
    }
  }
}

pub(crate) struct Clients {
  system: Boot,
  baseline: (Budget, u64),
  editor: Process,
  reader: Process,
  storage: Process,
  pending: Option<u64>,
}

impl Clients {
  pub(crate) fn new(memory: &mut Reserved) -> Result<Self, Error> {
    let mut system = boot_kernel()?;
    let baseline = usage(&mut system)?;
    let [a, b, service] = &mut memory.desktop;
    let editor = Process::start(&mut system, a, Program::FIELD)?;
    let reader = Process::start(&mut system, b, Program::FIELD)?;
    let storage = Process::start(&mut system, service, Program::DRAFT)?;
    Ok(Self {
      system,
      baseline,
      editor,
      reader,
      storage,
      pending: None,
    })
  }

  pub(crate) fn reset(&mut self, memory: &mut Reserved) -> Result<(), Error> {
    for process in [&mut self.editor, &mut self.reader, &mut self.storage] {
      process.finish(&mut self.system, Exit::Cancelled)?;
    }

    verify_usage(&mut self.system, self.baseline)?;
    let fresh = Self::new(memory)?;
    *self = fresh;
    Ok(())
  }

  fn retire_storage(&mut self, stack: Address) -> Result<(), Error> {
    let stop = self.storage.run(stack, (0, 0))?;

    match stop {
      Stop::Fault => self.storage.finish(&mut self.system, Exit::Failed),
      Stop::Call => Err(Error::Program),
    }
  }

  fn replace(&mut self, stack: Address, space: &mut AddressSpace) -> Result<(), Error> {
    let before = usage(&mut self.system)?;
    let previous = self.storage.task.process.id;
    self.retire_storage(stack)?;
    let replacement = Process::start(&mut self.system, space, Program::DRAFT)?;
    self.storage = replacement;
    self.verify_replacement(previous, before)
  }

  fn verify_replacement(
    &mut self,
    previous: super::ProcessId,
    before: (Budget, u64),
  ) -> Result<(), Error> {
    children::check_stale(
      &mut self.storage.child,
      &mut self.system.kernel,
      Some(previous),
    )?;
    let () = (self.storage.task.process.id != previous)
      .then_some(())
      .ok_or(Error::Accounting)?;
    verify_usage(&mut self.system, before)?;
    let Ok(()) = crate::input::line(format_args!(
      "Storage fault reaped. Replacement has fresh authority"
    ));
    Ok(())
  }
}

pub(crate) struct Host<'a, T> {
  pub(crate) clients: &'a mut Clients,
  pub(crate) files: &'a mut T,
  pub(crate) memory: &'a mut Reserved,
  pub(crate) stack: Address,
}

impl Edit<'_> {
  fn request(self, space: &mut AddressSpace) -> Result<(u64, u64), configuration::Error> {
    match self {
      Edit::Append(input) => Self::append(space, input),
      Edit::Backspace => Ok((2, 0)),
      Edit::Show => Ok((0, 0)),
    }
  }

  fn append(space: &mut AddressSpace, input: &[u8]) -> Result<(u64, u64), configuration::Error> {
    let [_, fragment] = space
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    fragment.fill(0);
    let target = fragment
      .get_mut(..input.len())
      .ok_or(configuration::Error::Full)?;

    for (byte, value) in target.iter_mut().zip(input) {
      *byte = *value;
    }

    let Ok(length) = console_core_number_conversion::fixed_index(input.len());
    Ok((1, length))
  }
}

fn field(space: &mut AddressSpace, size: u64) -> Result<[u8; 64], configuration::Error> {
  let [output, _] = space
    .fields()
    .map_err(|_| configuration::Error::Unavailable)?;
  let revision = Revision {
    number: 0,
    text: *output,
  };
  let text = revision.contents()?;

  (u64::try_from(text.len()) == Ok(size))
    .then_some(*output)
    .ok_or(configuration::Error::InvalidData)
}

impl<T: DocumentReading + DocumentWriting> ClientIo for Host<'_, T> {
  fn edit(&mut self, owner: Owner, action: Edit<'_>) -> Result<[u8; 64], configuration::Error> {
    let [a, b, _] = &mut self.memory.desktop;
    let (process, space) = match (owner, self.clients.pending) {
      (Owner::Editor, Some(_)) => return Err(configuration::Error::Unavailable),
      (Owner::Editor, None) => (&mut self.clients.editor, a),
      (Owner::Reader, _) => (&mut self.clients.reader, b),
    };
    process.edit(self.stack, space, action)
  }

  fn acknowledge_write(&mut self, number: u64) -> Result<(), configuration::Error> {
    draft::WriteSession::acknowledge(self, number)
  }

  fn finish_save(&mut self) -> Result<(), configuration::Error> {
    self.release_editor()
  }
}

impl<T> Host<'_, T> {
  fn release_editor(&mut self) -> Result<(), configuration::Error> {
    let number = match self.clients.pending {
      Some(id) => id,
      None => return Ok(()),
    };
    let (status, _) = self.clients.editor.request(self.stack, (4, number))?;
    let () = (status == 0)
      .then_some(())
      .ok_or(configuration::Error::Unavailable)?;
    self.clients.pending = None;
    Ok(())
  }
}

impl<T> StorageReplacement for Host<'_, T> {
  fn replace_service(&mut self) -> Result<(), configuration::Error> {
    let [_, _, space] = &mut self.memory.desktop;
    self
      .clients
      .replace(self.stack, space)
      .map_err(|_| configuration::Error::Unavailable)?;
    self.release_editor()
  }
}

impl Process {
  fn edit(
    &mut self,
    stack: Address,
    space: &mut AddressSpace,
    action: Edit<'_>,
  ) -> Result<[u8; 64], configuration::Error> {
    let command = action.request(space)?;
    let (result, size) = self.request(stack, command)?;

    match result {
      0 => field(space, size),
      1 => Err(configuration::Error::Full),
      _ => Err(configuration::Error::Unavailable),
    }
  }
}

impl<T: DocumentReading> DocumentReading for Host<'_, T> {
  fn reopen(&mut self) -> Result<Option<Revision>, configuration::Error> {
    draft::read().run(self)
  }
}

impl<T: DocumentWriting> DocumentWriting for Host<'_, T> {
  fn save(&mut self, edit: Revision) -> Result<Submission, configuration::Error> {
    draft::write(edit).run(self)
  }
}

impl<T: DocumentWriting> draft::WriteSession for Host<'_, T> {
  fn editor(&mut self, number: u64) -> Result<Revision, configuration::Error> {
    let () = self
      .clients
      .pending
      .is_none()
      .then_some(())
      .ok_or(configuration::Error::Unavailable)?;
    let (status, id) = self.clients.editor.request(self.stack, (3, number))?;
    let () = (status == 3)
      .then_some(())
      .ok_or(configuration::Error::Unavailable)?;
    self.clients.pending = Some(id);
    let [editor, _, _] = &mut self.memory.desktop;
    let [text, _] = editor
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    Ok(Revision {
      number: id,
      text: *text,
    })
  }

  fn stage(&mut self, edit: Revision) -> Result<Revision, configuration::Error> {
    let [_, _, space] = &mut self.memory.desktop;
    let [_, input] = space
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    *input = edit.text;
    let (status, number) = self.clients.storage.request(self.stack, (1, edit.number))?;
    let () = (status == 1)
      .then_some(())
      .ok_or(configuration::Error::Unavailable)?;
    let [output, _] = space
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    Ok(Revision {
      number,
      text: *output,
    })
  }

  fn publish(&mut self, edit: Revision) -> Result<Submission, configuration::Error> {
    self.files.save(edit)
  }

  fn acknowledge(&mut self, number: u64) -> Result<(), configuration::Error> {
    let response = self.clients.storage.request(self.stack, (4, number))?;
    (response == (5, number))
      .then_some(())
      .ok_or(configuration::Error::DurabilityUnknown)
  }
}

impl<T: DocumentReading> draft::ReadSession for Host<'_, T> {
  fn request_read(&mut self) -> Result<(), configuration::Error> {
    let response = self.clients.storage.request(self.stack, (2, 0))?;
    (response == (2, 0))
      .then_some(())
      .ok_or(configuration::Error::Unavailable)
  }

  fn load(&mut self) -> Result<Option<Revision>, configuration::Error> {
    self.files.reopen()
  }

  fn deliver(&mut self, text: [u8; 64]) -> Result<[u8; 64], configuration::Error> {
    let [_, _, space] = &mut self.memory.desktop;
    let [_, input] = space
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    *input = text;
    let (status, _) = self.clients.storage.request(self.stack, (4, 0))?;
    let () = (status == 5)
      .then_some(())
      .ok_or(configuration::Error::Unavailable)?;
    let [output, _] = space
      .fields()
      .map_err(|_| configuration::Error::Unavailable)?;
    Ok(*output)
  }
}
