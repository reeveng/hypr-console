//! Translate the retained storage and client programs into process-local grants.
//! Only the supervisor holds the sealed source, the volume and the program
//! record. A replacement gets a fresh context and a read/execute copy.

use alloc::string::String;
use alloc::vec::Vec;
use console_core_checksums::sha256::Sha256;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_core_state_machine::portable::Effect;
use console_kernel::document_store::{Commit, Document, Store, publish, reopen};
use console_kernel::handles::{
  ByteCount, CreatedProcess, HandleValue, Kernel, ProcessId, Right, Rights, Share,
};
use console_kernel::files::{ContentHash, Digest, FileId, Files, Operation, Path};
use console_kernel::programs::{Candidate, Exit, Fault, Lifetime, Session};
use console_kernel::software::{Kind, Name, Object, StorePath};

use super::{AddressSpace, Error};
mod permissions;
use crate::virtio_block::recovery::{Volume, installation};
pub(super) use permissions::Admission;
use permissions::Client;

const CLIENT: Program = Program(2);
const PREFERENCES: FileId = FileId(*b"client-settings1");
const STORAGE: Program = Program(1);
const GENERATION: Generation = Generation(1);
const RECORD: FileId = FileId(*b"storage-receipt1");

#[derive(Clone)]
struct Content;

impl Digest for Content {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    let mut hash = Sha256::default();

    for part in parts {
      let Ok(()) = hash.update(part);
    }

    let Ok(bytes) = hash.finalize();
    Ok(ContentHash(bytes))
  }
}

pub(super) struct Installed {
  programs: Session<Content>,
  client: Client,
  path: StorePath,
  context: Context,
  executable: HandleValue,
  volume: Volume,
  initial: Option<Document>,
}

impl From<Fault> for Error {
  fn from(error: Fault) -> Self {
    Error::Experiment(super::ExperimentError::Admission(error))
  }
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "Store labels are owned by the generation prepared before the session starts."
  )
)]
fn add(
  software: &mut console_kernel::software::Store<Content>,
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
  let Ok(mut software) = console_kernel::software::Store::new(Content);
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
  software: &mut console_kernel::software::Store<Content>,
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
  software: console_kernel::software::Store<Content>,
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
        bytes: record.to_vec(),
      },
      Operation::Create {
        file: PREFERENCES,
        at: Path(String::from(".editor")),
        bytes: Vec::new(),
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
) -> Result<(Session<Content>, StorePath, Context, Client), Error> {
  let client_image = super::Program::Client.bytes()?;
  let (mut programs, path, editor) = admit(image, client_image, record)?;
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

fn mount() -> Result<(Volume, Vec<u8>, Store), Error> {
  let approved = super::Program::Server.bytes()?;
  let (mut volume, image) =
    crate::virtio_block::LocalBlockStorage::run(installation::mount(approved))
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))?;
  let store = reopen()
    .run(&mut volume)
    .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))?;
  Ok((volume, image, store))
}

impl Installed {
  pub(super) fn open(
    kernel: &mut Kernel,
    root: ProcessId,
    resource: HandleValue,
    document: HandleValue,
  ) -> Result<Self, Error> {
    let (volume, image, store) = mount()?;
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

  fn executable(&self) -> Result<&[u8], Fault> {
    self.programs.executable(self.context, &self.path)?;
    self.programs.read_object(self.context, &self.path)
  }

  pub(super) fn load(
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

  pub(super) fn replace(&mut self, exit: Exit) -> Result<(), Error> {
    self.programs.end(self.context, exit)?;
    let started = self.programs.restart(self.context)?;
    self.context = started.context;
    self.verify_record()
  }

  pub(super) fn verify_record(&mut self) -> Result<(), Error> {
    let store = reopen()
      .run(&mut self.volume)
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))?;
    let Ok(record) = store.record();
    let settings = self.programs.settings(self.context)?;

    match Equality::from(settings.bytes == record) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Error::Experiment(super::ExperimentError::Publication)),
    }
  }

  pub(super) fn publish(&mut self, request: Document, store: &Store) -> Result<(), Error> {
    let settings = self.programs.settings(self.context)?;
    let base = settings.version;
    let outcome = publish(request)
      .run(&mut self.volume)
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))?;

    match outcome {
      Commit::Published | Commit::Recovered => {
        let Ok(record) = store.record();
        let _version = self.programs.save_settings(self.context, base, &record)?;
        Ok(())
      }
      Commit::Conflict => Err(Error::Experiment(super::ExperimentError::Publication)),
    }
  }

  pub(super) fn initial(&self) -> Result<Option<Document>, Never> {
    Ok(self.initial)
  }

  pub(super) fn finish(&mut self, kernel: &mut Kernel, root: ProcessId) -> Result<(), Error> {
    self.verify_record()?;
    self.programs.end(self.context, Exit::Completed)?;
    let _exit = self.programs.join(self.context)?;
    kernel.close(root, self.executable)?;
    self
      .volume
      .close()
      .map_err(|fault| Error::Experiment(super::ExperimentError::Storage(fault)))
  }
}
