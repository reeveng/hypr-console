//! Translate the retained storage and client programs into process-local grants.
//! Only the supervisor holds the sealed source, the volume and the program
//! record. A replacement gets a fresh context and a read/execute copy.

use alloc::string::String;
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;
use console_core_effect::channel_schema::Schema;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_core_state_machine::portable::Effect;
use console_kernel::handles::{
  ByteCount, CreatedProcess, HandleValue, Kernel, ProcessId, Right, Rights, Share,
};
use console_operating_system_consoleos::block_channel;
use console_operating_system_consoleos::file_versions::{FileId, Files, Operation, Path};
use console_operating_system_consoleos::interprocess_communication::block;
use console_operating_system_consoleos::interprocess_communication::document_store::{
  Commit, Document, Store,
};
use console_operating_system_consoleos::program_runtime::Content;
use console_operating_system_consoleos::programs::{
  Candidate, Desktop, Exit, Fault, Lifetime, Session, save_settings,
};
use console_operating_system_consoleos::publication::Record;
use console_operating_system_consoleos::software::{Kind, Name, Object, StorePath};

use super::{
  AddressSpace, Error,
  filesystem::{ResultOfCall, damaged},
  storage::{Permissions, Storage},
};
#[cfg(feature = "native-network")]
mod connected;
mod permissions;
use crate::virtio_block::recovery::{Volume, installation};
use permissions::Client;

use super::{
  Address, Boot, BootstrapProcessor, Cause, Experiment, Parent, ROOT_BUDGET, Reserved,
  RestrictedExecution, TASK_SHARE, Turn, launch_tasks, run,
};
use crate::timer::{LocalInterruptTimer, SchedulingTimer};
use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_consoleos::interprocess_communication::document_store::RECORD_BYTES;

pub(super) struct Host<'a, 'cpu> {
  pub(super) kernel: &'a mut Kernel,
  pub(super) owner: ProcessId,
  pub(super) driver_job: HandleValue,
  pub(super) provider_job: HandleValue,
  pub(super) spaces: &'a mut [AddressSpace; 2],
  pub(super) turn: Turn<'cpu>,
}

struct Mount<'a> {
  service: Installed,
  devices: Devices<'a>,
}

pub(super) struct Devices<'a> {
  pub(super) owner: ProcessId,
  pub(super) reader_job: HandleValue,
  pub(super) driver_job: HandleValue,
  pub(super) provider_job: HandleValue,
  pub(super) spaces: &'a mut [AddressSpace; 2],
}

impl Devices<'_> {
  pub(super) fn host<'a, 'cpu>(
    &'a mut self,
    kernel: &'a mut Kernel,
    turn: Turn<'cpu>,
  ) -> Result<Host<'a, 'cpu>, Never> {
    Ok(Host {
      kernel,
      owner: self.owner,
      driver_job: self.driver_job,
      provider_job: self.provider_job,
      spaces: self.spaces,
      turn,
    })
  }

  pub(super) fn release(&self, kernel: &mut Kernel) -> Result<(), Error> {
    for job in [self.reader_job, self.driver_job, self.provider_job] {
      kernel.kill(self.owner, job)?;
      kernel.close(self.owner, job)?;
    }

    Ok(())
  }
}

impl Storage for Mount<'_> {
  fn permissions(&mut self) -> &mut dyn Permissions {
    &mut self.service
  }

  fn initial(&self) -> Result<Option<Document>, Never> {
    Ok(self.service.initial)
  }

  fn load(
    &self,
    kernel: &mut Kernel,
    root: ProcessId,
    process: CreatedProcess,
    space: &mut AddressSpace,
  ) -> Result<u64, Error> {
    self.service.load(kernel, root, process, space)
  }

  fn replace(&mut self, exit: Exit) -> Result<(), Error> {
    self.service.replace(exit)
  }

  fn verify_record(&mut self, kernel: &mut Kernel, turn: Turn<'_>) -> Result<(), Error> {
    let Ok(mut host) = self.devices.host(kernel, turn);
    self.service.verify_record(&mut host)
  }

  fn publish(
    &mut self,
    kernel: &mut Kernel,
    turn: Turn<'_>,
    request: Document,
    destination: &mut [u8; 16],
  ) -> Result<Commit, Error> {
    let Ok(mut host) = self.devices.host(kernel, turn);
    self.service.publish(&mut host, request, destination)
  }

  fn offer_transfer(&mut self, kernel: &mut Kernel, turn: Turn<'_>) -> Result<(), Error> {
    let Ok(mut host) = self.devices.host(kernel, turn);
    self.service.offer_transfer(&mut host)
  }

  fn finish(&mut self, kernel: &mut Kernel, root: ProcessId) -> Result<(), Error> {
    let result = self.service.finish(kernel, root);
    self.devices.release(kernel).and(result)
  }
}

type Transfer = fn(&mut Installed, &mut Host<'_, '_>) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub(crate) struct Services {
  transfer: Option<Transfer>,
}

impl Services {
  pub(crate) const OFFLINE: Self = Self { transfer: None };
}

#[must_use = "provide the private task pages for the installed session"]
pub(crate) fn check(
  stack: Address,
  services: Services,
) -> impl Effect<(), Cause<Error>, Reserved> {
  move |memory: &mut Reserved| {
    let Boot {
      mut kernel,
      root,
      root_job,
      executable_resource,
    } = Kernel::boot_with_memory_backing(
      ROOT_BUDGET,
      ByteCount(RECORD_BYTES.within_limits_add(console_kernel::memory::PAGE)),
      2,
    )
    .map_err(|error| Cause::Fail(Error::Handle(error)))?;
    let reserved = Parent::reserve(&mut kernel, root, root_job).map_err(Cause::Fail)?;
    #[cfg(feature = "native-ipc-benchmark")]
    let Ok(ring_frame) = memory.prepare_benchmark_ring();
    let mut devices = Devices::reserve(&mut kernel, root, root_job, &mut memory.providers)
      .map_err(Cause::Fail)?;
    let mut installed = install(
      &mut kernel,
      &mut devices,
      stack,
      executable_resource,
      reserved.document,
    )
    .map_err(Cause::Fail)?;

    installed.transfer = services.transfer;
    let reader = (devices.reader_job, &mut memory.reader);
    let mut mount = Mount {
      service: installed,
      devices,
    };
    let parent = Parent {
      installed: Some(&mut mount),
      ..reserved
    };
    let runtime = launch_tasks(
      &mut memory.scheduled,
      Experiment::Smoke,
      kernel,
      parent,
      Some(reader),
      #[cfg(feature = "native-ipc-benchmark")]
      ring_frame,
    )
    .map_err(Cause::Fail)?;
    run(runtime, stack)
  }
}

impl<'a> Devices<'a> {
  fn reserve(
    kernel: &mut Kernel,
    owner: ProcessId,
    root_job: HandleValue,
    spaces: &'a mut [AddressSpace; 2],
  ) -> Result<Self, Error> {
    let reader_job = kernel.create_job(owner, root_job, TASK_SHARE)?;
    let driver_job = kernel.create_job(owner, root_job, TASK_SHARE)?;
    let provider_job = kernel.create_job(owner, root_job, TASK_SHARE)?;
    Ok(Self {
      owner,
      reader_job,
      driver_job,
      provider_job,
      spaces,
    })
  }
}

fn install(
  kernel: &mut Kernel,
  devices: &mut Devices<'_>,
  stack: Address,
  resource: HandleValue,
  document: HandleValue,
) -> Result<Installed, Error> {
  let _timer = LocalInterruptTimer::run(SchedulingTimer::start()).map_err(Error::Timer)?;
  let Ok(mut controls) = BootstrapProcessor::run(RestrictedExecution::acquire());
  let root = devices.owner;
  let Ok(mut host) = devices.host(
    kernel,
    Turn {
      stack,
      controls: &mut controls,
    },
  );
  Installed::open(&mut host, root, resource, document)
}

const CLIENT: Program = Program(2);
const PREFERENCES: FileId = FileId(*b"client-settings1");
const STORAGE: Program = Program(1);
const GENERATION: Generation = Generation(1);
const RECORD: FileId = FileId(*b"storage-receipt1");

const RECORD_SECTORS: u64 = 2;

pub(super) fn record_volume(service: u64) -> Result<block::Volume, Error> {
  let generation = service.checked_add(1).ok_or(Error::Accounting)?;
  Ok(block::Volume {
    generation,
    sectors: RECORD_SECTORS,
  })
}

pub(super) fn storage_error(fault: block_channel::Error<Error>) -> Error {
  match fault {
    block_channel::Error::Device(error) => error,
    block_channel::Error::Damaged => Error::Experiment(super::ExperimentError::Publication),
    block_channel::Error::Transport(_)
    | block_channel::Error::Protocol(_)
    | block_channel::Error::Driver(_) => Error::Transport,
  }
}

pub(super) struct Installed {
  programs: Session<Content, Desktop>,
  client: Client,
  path: StorePath,
  context: Context,
  executable: HandleValue,
  volume: Volume,
  initial: Option<Document>,
  attempts: u64,
  transfer: Option<Transfer>,
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "Store labels are owned by the generation prepared before the session starts."
  )
)]
fn add(
  software: &mut console_operating_system_consoleos::software::Store<Content>,
  label: &str,
  object: Object,
) -> Result<StorePath, Fault> {
  let name = Name::new(String::from(label))?;
  let Ok(path) = software.path(&name, &object);
  software.add(&path, object)?;
  Ok(path)
}

fn executable(content: Vec<u8>) -> Result<Object, Never> {
  Ok(Object {
    kind: Kind::Program,
    references: Default::default(),
    content,
  })
}

fn admit(
  bytes: Vec<u8>,
  client_image: &[u8],
  record: [u8; 16],
) -> Result<(Session<Content>, StorePath, StorePath), Fault> {
  let Ok(mut software) = console_operating_system_consoleos::software::Store::new(Content);
  let Ok(server) = executable(bytes);
  let Ok(client) = executable(client_image.to_vec());
  let path = add(&mut software, "storage", server)?;
  let editor = add(&mut software, "editor", client)?;
  let root = session_root(&mut software, &path, &editor)?;
  let files = documents(record)?;
  start_generation(software, files, root, path, editor)
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "The empty root object is created during generation assembly before either program starts."
  )
)]
fn session_root(
  software: &mut console_operating_system_consoleos::software::Store<Content>,
  path: &StorePath,
  editor: &StorePath,
) -> Result<StorePath, Fault> {
  add(
    software,
    "session",
    Object {
      kind: Kind::Data,
      references: [path.clone(), editor.clone()].into_iter().collect(),
      content: Vec::new(),
    },
  )
}

fn start_generation(
  software: console_operating_system_consoleos::software::Store<Content>,
  files: Files<Content>,
  root: StorePath,
  path: StorePath,
  editor: StorePath,
) -> Result<(Session<Content>, StorePath, StorePath), Fault> {
  let Ok(mut programs) = Session::open(software, files);
  programs.install(GENERATION, root)?;
  admit_programs(&mut programs, &path, &editor)?;
  Ok((programs, path, editor))
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "Initial paths and file contents are owned by the file store before the session begins serving requests."
  )
)]
fn documents(record: [u8; 16]) -> Result<Files<Content>, Fault> {
  let Ok(empty) = Files::new(Content);
  empty
    .apply(&[
      Operation::Create {
        file: RECORD,
        at: Path(String::from("Documents/report.txt")),
        bytes: &record,
      },
      Operation::Create {
        file: PREFERENCES,
        at: Path(String::from(".editor")),
        bytes: &[],
      },
    ])
    .map_err(Fault::Files)
}

fn admit_programs(
  programs: &mut Session<Content>,
  server: &StorePath,
  editor: &StorePath,
) -> Result<(), Fault> {
  for (program, path, settings) in [(STORAGE, server, RECORD), (CLIENT, editor, PREFERENCES)] {
    programs.admit(Candidate {
      generation: GENERATION,
      program,
      path,
      settings,
      kinds: &[],
    })?;
  }

  Ok(())
}

fn launch(
  image: Vec<u8>,
  record: [u8; 16],
) -> Result<(Session<Content, Desktop>, StorePath, Context, Client), Error> {
  let client_image = super::Program::CLIENT.bytes()?;
  let (admitted, path, editor) = admit(image, client_image, record)?;
  let Ok(mut programs) = admitted.into_desktop();
  let started = programs.launch(STORAGE, Lifetime::Supervised)?;
  programs.executable(started.context, &path)?;
  let client = Client::start(&mut programs, &editor, client_image)?;
  Ok((programs, path, started.context, client))
}

fn seal(
  kernel: &mut Kernel,
  root: ProcessId,
  resource: HandleValue,
  code: &[u8],
) -> Result<HandleValue, Error> {
  let Ok(length) = fixed_index(code.len());
  let writable = kernel.create_memory(root, ByteCount(length))?;
  let destination = kernel.write_memory(root, writable)?;

  for (place, byte) in destination.iter_mut().zip(code) {
    *place = *byte;
  }

  kernel
    .replace_as_executable(root, writable, resource)
    .map_err(Error::Handle)
}

fn mount(host: &mut Host<'_, '_>) -> Result<(Volume, Vec<u8>, Store), Error> {
  let approved = super::Program::SERVER.bytes()?;
  let (mut volume, image) =
    crate::virtio_block::LocalBlockStorage::run(installation::mount(approved))
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))?;
  let grant = record_volume(0)?;
  let slot = host.execute(&mut volume.0, grant, None, None)?;
  let mut store = Store::default();

  match slot {
    ResultOfCall::Verified(Some(document)) => {
      let Ok(_commit) = store.commit(document);
    }
    ResultOfCall::Verified(None) => {}
    ResultOfCall::Committed(_) => return Err(damaged()),
  }

  Ok((volume, image, store))
}

impl Installed {
  pub(super) fn open(
    host: &mut Host<'_, '_>,
    root: ProcessId,
    resource: HandleValue,
    document: HandleValue,
  ) -> Result<Self, Error> {
    let (volume, image, store) = mount(host)?;
    let kernel = &mut *host.kernel;
    let Ok(initial) = store.published();
    let Ok(record) = store.record();
    let (programs, path, context, client) = launch(image, record)?;
    let code = programs.read_object(context, &path)?;
    let executable = seal(kernel, root, resource, code)?;
    let installed = Self {
      programs,
      client,
      path,
      context,
      executable,
      volume,
      initial,
      attempts: 1,
      transfer: None,
    };
    installed.restore(kernel, root, document)?;
    Ok(installed)
  }

  fn restore(
    &self,
    kernel: &mut Kernel,
    root: ProcessId,
    document: HandleValue,
  ) -> Result<(), Error> {
    let settings = self.programs.settings(self.context)?;
    let source = <[u8; 16]>::try_from(settings.bytes)
      .map_err(|_| Error::Experiment(super::ExperimentError::Publication))?;
    let storage = kernel.write_memory(root, document)?;
    let target = <&mut [u8; 16]>::try_from(storage)
      .map_err(|_| Error::Experiment(super::ExperimentError::Publication))?;
    *target = source;
    Ok(())
  }

  fn next_volume(&mut self) -> Result<block::Volume, Error> {
    let grant = record_volume(self.attempts)?;
    self.attempts = grant.generation;
    Ok(grant)
  }

  fn executable(&self) -> Result<&[u8], Fault> {
    self.programs.executable(self.context, &self.path)?;
    self.programs.read_object(self.context, &self.path)
  }
}

impl Installed {
  fn load(
    &self,
    kernel: &mut Kernel,
    root: ProcessId,
    process: CreatedProcess,
    space: &mut AddressSpace,
  ) -> Result<u64, Error> {
    let approved = self.executable()?;
    let Ok(rights) = Rights::from_rights(&[Right::Read, Right::Execute]);
    let grant = kernel.share(
      root,
      Share {
        source: self.executable,
        target: process.process,
        rights,
      },
    )?;
    let code = kernel.read_memory(process.id, grant)?;

    match Equality::from(code == approved) {
      Equality::Equal => space.load(code).map_err(Error::Paging),
      Equality::Unequal => Err(Error::Program),
    }
  }

  fn replace(&mut self, exit: Exit) -> Result<(), Error> {
    self.programs.end(self.context, exit)?;
    let started = self.programs.restart(self.context)?;
    self.context = started.context;
    Ok(())
  }

  fn verify_record(&mut self, host: &mut Host<'_, '_>) -> Result<(), Error> {
    let grant = self.next_volume()?;
    let settings = self.programs.settings(self.context)?;
    let bytes = <&[u8; 16]>::try_from(settings.bytes).map_err(|_| damaged())?;
    let retained = Record
      .decode_effect(bytes)
      .run(&mut ())
      .map_err(|_| damaged())?;
    let Ok(expected) = retained.published();
    let result = host.execute(&mut self.volume.0, grant, None, expected)?;

    match result {
      ResultOfCall::Verified(actual) if expected == actual => Ok(()),
      _ => Err(damaged()),
    }
  }

  fn publish(
    &mut self,
    host: &mut Host<'_, '_>,
    request: Document,
    destination: &mut [u8; 16],
  ) -> Result<Commit, Error> {
    let settings = self.programs.settings(self.context)?;

    match Equality::from(settings.bytes == *destination) {
      Equality::Unequal => return Err(Error::Experiment(super::ExperimentError::Publication)),
      Equality::Equal => {}
    }

    let base = settings.version;
    let grant = self.next_volume()?;
    let mut retained = Record
      .decode_effect(destination)
      .run(&mut ())
      .map_err(|_| damaged())?;
    let Ok(expected) = retained.published();
    let outcome = match host.execute(&mut self.volume.0, grant, Some(request), expected)? {
      ResultOfCall::Committed(commit) => commit,
      ResultOfCall::Verified(_) => return Err(damaged()),
    };

    match outcome {
      Commit::Conflict => return Ok(outcome),
      Commit::Recovered | Commit::Published => {
        let Ok(_commit) = retained.commit(request);
      }
    }

    let record = Record
      .encode_effect(&retained)
      .run(&mut ())
      .map_err(|_| damaged())?;

    match Equality::from(record == *destination) {
      Equality::Equal => {}
      Equality::Unequal => {
        let _version = save_settings(self.context, base, &record).run(&mut self.programs)?;
        *destination = record;
      }
    }

    Ok(outcome)
  }

  fn offer_transfer(&mut self, host: &mut Host<'_, '_>) -> Result<(), Error> {
    match self.transfer {
      Some(exchange) => exchange(self, host),
      None => Ok(()),
    }
  }

  fn finish(&mut self, kernel: &mut Kernel, root: ProcessId) -> Result<(), Error> {
    self.programs.end(self.context, Exit::Completed)?;
    let _exit = self.programs.join(self.context)?;
    kernel.close(root, self.executable)?;
    self
      .volume
      .0
      .close()
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))
  }
}
