use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::{
  filesystem::{self, Access, File, Opened, PlatformError},
  portable::Effect,
};
use console_core_number_conversion::checked_index;
use console_core_state_machine::distinct::Distinct;
use console_core_state_machine::identity::{Grant, Operation, User};
use console_kernel::handles::{self, Boot, ChannelHandle, CreatedProcess, Kernel};
use console_operating_system_consoleos::{
  files::{
    Configuration,
    directory::{self, Directory, Update},
    versioned::{
      self, Error, Permit,
      import::{Imported, ImportedFile},
      provision::Namespaces,
      watch,
    },
  },
  filesystem::{Client, Connection, Failure, Service, folders, migration, poll, subscribe},
  interprocess_communication::supervised,
};
use console_program_contract::{
  configuration,
  save::{Action, Event},
  services::storage::{Block, BlockReading, BlockSynchronization, BlockWriting},
};
use core::num::NonZeroU64;

const OWNER: User = User(11);
const ARCHIVE: &[u8; 80] =
  b"!<arch>\ncaf\xc3\xa9.txt/      0           0     0     100644  12        \x60\nHello world!";

struct Disk(Vec<[u8; 512]>);

impl Disk {
  fn blank() -> Result<Self, console_core_state_machine::Never> {
    Ok(Self(vec![[0; 512]; 32]))
  }
}

impl BlockReading for Disk {
  type Error = Error;

  fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let source = self.0.get(index).ok_or(Error::OutOfRange)?;
    let block: &mut [u8; 512] = into.try_into().map_err(|_| Error::OutOfRange)?;
    *block = *source;
    Ok(())
  }
}

impl BlockWriting for Disk {
  type Error = Error;

  fn write_blocks(&mut self, Block(number): Block, bytes: &[u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let target = self.0.get_mut(index).ok_or(Error::OutOfRange)?;
    let block = bytes.try_into().map_err(|_| Error::OutOfRange)?;
    *target = block;
    Ok(())
  }
}

impl BlockSynchronization for Disk {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    Ok(())
  }
}

#[derive(Debug)]
pub enum TestFailure {
  Kernel(handles::HandleError),
  Connection(Failure),
  Configuration(configuration::Error),
  Folder(folders::Failure),
  Platform(PlatformError<Failure>),
  Storage(Error),
  Migration(migration::Failure),
  EndpointCount,
  NamespaceMismatch(Option<u128>),
  IdentityMismatch(File),
  ArchiveLayout,
  UnexpectedGrant,
  MissingChild,
  UnexpectedSave(Event),
  MissingNotification,
}

fn connect() -> Result<(Boot, CreatedProcess, Connection), TestFailure> {
  let mut boot =
    Kernel::boot_with_memory_backing(handles::ByteCount(65536), handles::ByteCount(0), 0)
      .map_err(TestFailure::Kernel)?;
  let server = boot
    .kernel
    .create_process(boot.root, boot.root_job)
    .map_err(TestFailure::Kernel)?;
  let handles = boot
    .kernel
    .handles(server.id)
    .map_err(TestFailure::Kernel)?;
  let handle = match handles.as_slice() {
    [endpoint] => *endpoint,
    [] | [_, _, ..] => return Err(TestFailure::EndpointCount),
  };
  let connection = Connection::bind(
    OWNER,
    ChannelHandle {
      process: boot.root,
      handle: server.channel,
    },
    ChannelHandle {
      process: server.id,
      handle,
    },
  )?;
  Ok((boot, server, connection))
}

fn release(mut boot: Boot, server: CreatedProcess) -> Result<(), TestFailure> {
  boot
    .kernel
    .kill(boot.root, server.process)
    .map_err(TestFailure::Kernel)?;
  boot
    .kernel
    .close(boot.root, server.channel)
    .map_err(TestFailure::Kernel)?;
  boot
    .kernel
    .close(boot.root, server.process)
    .map_err(TestFailure::Kernel)
}

fn source() -> Result<Directory, TestFailure> {
  let Ok(disk) = Disk::blank();
  let mut config = Configuration::open(disk).map_err(TestFailure::Configuration)?;
  let mut downloaded = Directory::open(&mut config).map_err(TestFailure::Configuration)?;
  downloaded
    .add_child(directory::Folder::Home, "download.a", ARCHIVE)
    .map_err(TestFailure::Configuration)?;
  downloaded
    .write(&mut config)
    .map_err(TestFailure::Configuration)?;
  Directory::open(&mut config).map_err(TestFailure::Configuration)
}

fn migrated(source: &Directory) -> Result<migration::Mounted<'_, Disk>, TestFailure> {
  let Ok(counter) = Disk::blank();
  let Ok(destination) = Disk::blank();
  let mut issuer =
    Namespaces::initialize(counter, NonZeroU64::MIN).map_err(TestFailure::Storage)?;
  let installed = migration::install(OWNER, source, destination, 32)
    .run(&mut issuer)
    .map_err(TestFailure::Migration)?;
  let root = installed.service.root().map_err(TestFailure::Storage)?;
  let mut namespace = Distinct::Current(Some(root.namespace));
  let reserved = issuer.last_reserved().map_err(TestFailure::Storage)?;
  let Ok(reservation_change) = namespace.changed(reserved);

  match reservation_change {
    Some(&observed) => return Err(TestFailure::NamespaceMismatch(observed)),
    None => {}
  }

  let Ok(volume) = installed.service.into_volume();
  let Ok(device) = volume.into_device();
  let mounted = migration::resume(OWNER, source, device, 32, root.namespace)
    .run(&mut ())
    .map_err(TestFailure::Migration)?;
  let mut identities = Distinct::Current(&installed.identities);
  let Ok(change) = identities.changed(&mounted.identities);

  match change {
    Some(observed) => Err(TestFailure::IdentityMismatch(observed.home)),
    None => Ok(mounted),
  }
}

fn archive_in<'a>(identities: &Imported<'a>) -> Result<ImportedFile<'a>, TestFailure> {
  match identities.files {
    [Some(archive), None, None, None] => Ok(archive),
    [None, ..] | [_, Some(_), ..] | [_, _, Some(_), _] | [_, _, _, Some(_)] => {
      Err(TestFailure::ArchiveLayout)
    }
  }
}

struct Folders<'a> {
  service: Service<Disk>,
  connection: Connection,
  boot: &'a mut Boot,
  home: File,
  work: File,
  permits: Vec<Permit>,
}

impl<'a> Folders<'a> {
  fn bind(
    boot: &'a mut Boot,
    connection: Connection,
    service: Service<Disk>,
    identities: &Imported<'_>,
    archive: File,
  ) -> Result<Self, console_core_state_machine::Never> {
    let (home, work) = (identities.home, identities.work);
    let permits = vec![
      Permit {
        grant: Grant(1),
        file: home,
        access: Access::Edit,
      },
      Permit {
        grant: Grant(2),
        file: work,
        access: Access::Edit,
      },
      Permit {
        grant: Grant(3),
        file: archive,
        access: Access::Transfer,
      },
    ];
    Ok(Self {
      service,
      connection,
      boot,
      home,
      work,
      permits,
    })
  }

  fn client(&mut self) -> Result<Client<'_, Disk>, TestFailure> {
    self
      .service
      .client(
        &mut self.connection,
        &mut self.boot.kernel,
        self.boot.root,
        &self.permits,
      )
      .map_err(TestFailure::Connection)
  }

  fn view(&mut self) -> Result<folders::View<'_, Disk>, TestFailure> {
    let (home, work) = (self.home, self.work);
    let client = self.client()?;
    client.folders(home, work).map_err(TestFailure::Folder)
  }

  fn extract(&mut self) -> Result<File, TestFailure> {
    let mut view = self.view()?;
    directory::stage(Update::Extract).run(&mut view)?;

    match directory::read().run(&mut view) {
      Err(folders::Failure::MissingPermit(original, Access::Read)) => Ok(original),
      Err(fault) => Err(TestFailure::Folder(fault)),
      Ok(_) => Err(TestFailure::UnexpectedGrant),
    }
  }

  fn move_and_copy(&mut self, original: File) -> Result<(), TestFailure> {
    self.permits.push(Permit {
      grant: Grant(4),
      file: original,
      access: Access::Transfer,
    });
    let mut view = self.view()?;
    directory::stage(Update::Move(directory::EXTRACTED, "work/text")).run(&mut view)?;
    directory::stage(Update::Copy("work/text", "home/copy"))
      .run(&mut view)
      .map_err(TestFailure::Folder)
  }
}

#[test]
fn boot_folder_effects_keep_move_identity_and_require_fresh_grants_for_copies()
-> Result<(), TestFailure> {
  let directory = source()?;
  let migration::Mounted {
    service,
    identities,
  } = migrated(&directory)?;
  let archive = archive_in(&identities)?;
  let (mut boot, server, connection) = connect()?;
  let (home, work) = (identities.home, identities.work);
  let Ok(mut folders) = Folders::bind(&mut boot, connection, service, &identities, archive.file);
  let client = folders.client()?;
  let invalid = client.folders(home, home);
  assert_eq!(
    invalid.map(|_view| ()),
    Err(folders::Failure::Directory(
      configuration::Error::InvalidData
    ))
  );
  let original = folders.extract()?;
  folders.move_and_copy(original)?;
  let mut lookup = folders.client()?;
  let destination = filesystem::open(Grant(2), work, Access::Read).run(&mut lookup)?;
  let moved = filesystem::lookup(destination, "text").run(&mut lookup)?;
  assert_eq!(moved.file, original);
  let parent = filesystem::open(Grant(1), home, Access::Read).run(&mut lookup)?;
  let copy = filesystem::lookup(parent, "copy").run(&mut lookup)?;
  assert_ne!(copy.file, original);
  let mut ungranted = lookup.folders(home, work)?;
  assert_eq!(
    directory::stage(Update::Delete("work/text")).run(&mut ungranted),
    Err(folders::Failure::MissingPermit(copy.file, Access::Read))
  );
  folders.permits.push(Permit {
    grant: Grant(5),
    file: copy.file,
    access: Access::Read,
  });
  let mut read_only = folders.view()?;
  assert_eq!(
    directory::stage(Update::Delete("home/copy")).run(&mut read_only),
    Err(folders::Failure::MissingPermit(copy.file, Access::Transfer))
  );
  directory::stage(Update::Delete("work/text")).run(&mut read_only)?;
  directory::stage(Update::Delete(directory::ARCHIVE)).run(&mut read_only)?;
  directory::stage(Update::Download(ARCHIVE)).run(&mut read_only)?;
  let mut reader = folders.client()?;
  let replacement = filesystem::lookup(parent, "download.a").run(&mut reader)?;
  assert_ne!(replacement.file, archive.file);
  let opened = filesystem::open(Grant(5), copy.file, Access::Read).run(&mut reader)?;
  let mut bytes = [0; 12];
  assert_eq!(
    filesystem::read(opened, BytePosition(0), &mut bytes).run(&mut reader),
    Ok(ByteCount(12))
  );
  assert_eq!(&bytes, b"Hello world!");
  assert_eq!(directory.read(archive.path), Ok(ARCHIVE.as_slice()));
  release(boot, server)
}

impl From<PlatformError<Failure>> for TestFailure {
  fn from(error: PlatformError<Failure>) -> Self {
    Self::Platform(error)
  }
}

impl From<folders::Failure> for TestFailure {
  fn from(error: folders::Failure) -> Self {
    Self::Folder(error)
  }
}

impl From<Failure> for TestFailure {
  fn from(error: Failure) -> Self {
    Self::Connection(error)
  }
}

fn commit(
  client: &mut Client<'_, Disk>,
  base: Opened,
  operation: Operation,
) -> Result<(Operation, filesystem::Version), TestFailure> {
  let edit =
    versioned::prepare_edit(operation, base.version, b"saved").map_err(TestFailure::Storage)?;
  let reply = versioned::dispatch(base, Action::Commit(edit), b"saved").run(client)?;

  match reply {
    Event::Committed(id, version) => Ok((id, version)),
    Event::Save(_) | Event::Refused(..) | Event::Lost(_) | Event::Receipt(..) => {
      Err(TestFailure::UnexpectedSave(reply))
    }
  }
}

#[test]
fn migrated_files_keep_identity_through_listing_edit_receipt_and_notification()
-> Result<(), TestFailure> {
  let directory = source()?;
  let migration::Mounted {
    mut service,
    identities,
  } = migrated(&directory)?;
  let archive = archive_in(&identities)?;
  let permits = [
    Permit {
      grant: Grant(1),
      file: identities.home,
      access: Access::Read,
    },
    Permit {
      grant: Grant(2),
      file: archive.file,
      access: Access::Edit,
    },
  ];
  let (mut boot, server, mut connection) = connect()?;
  let mut client = service.client(&mut connection, &mut boot.kernel, boot.root, &permits)?;
  let home = filesystem::open(Grant(1), identities.home, Access::Read).run(&mut client)?;
  let mut short = [7; 2];
  let insufficient = Failure::Storage(Error::NameBufferTooSmall { required: 10 });
  assert_eq!(
    filesystem::next_child(home, None, &mut short).run(&mut client),
    Err(PlatformError::from((
      "FileSystem",
      "next_child",
      insufficient
    )))
  );
  assert_eq!(short, [7; 2]);
  let mut buffer = [0; 24];
  let child = filesystem::next_child(home, None, &mut buffer).run(&mut client)?;
  let entry = child.ok_or(TestFailure::MissingChild)?;
  assert_eq!(entry.name, "download.a");
  assert_eq!(entry.item.file, archive.file);
  let base = filesystem::open(Grant(2), entry.item.file, Access::Edit).run(&mut client)?;
  let cursor = subscribe(Grant(2), archive.file).run(&mut client)?;
  let operation = Operation(31);
  let (id, version) = commit(&mut client, base, operation)?;
  assert_eq!(id, operation);
  assert_eq!(version.file, archive.file);
  assert_eq!(
    versioned::dispatch(base, Action::Lookup(operation), &[]).run(&mut client),
    Ok(Event::Receipt(operation, Some(version)))
  );
  let change = poll(cursor).run(&mut client)?;
  let (notification, next) = match change {
    watch::Poll::Changed { event, next } => (event, next),
    watch::Poll::CaughtUp | watch::Poll::Closed => return Err(TestFailure::MissingNotification),
  };
  assert_eq!(notification, watch::Event::Revised(version.revision));
  assert_eq!(poll(next).run(&mut client), Ok(watch::Poll::CaughtUp));
  let mut original = [0; 80];
  assert_eq!(
    filesystem::read(base, BytePosition(0), &mut original).run(&mut client),
    Ok(ByteCount(80))
  );
  assert_eq!(original, *ARCHIVE);
  assert_eq!(directory.read(archive.path), Ok(ARCHIVE.as_slice()));
  let mut restricted = service.client(&mut connection, &mut boot.kernel, boot.root, &[])?;
  let denied = Failure::Storage(Error::Denied);
  assert_eq!(
    poll(cursor).run(&mut restricted),
    Err(PlatformError::from(("FileSystem", "poll", denied)))
  );
  release(boot, server)
}

#[test]
fn wrong_caller_and_revocation_prevent_delivery_without_leaking_bytes() -> Result<(), TestFailure>
{
  let directory = source()?;
  let migration::Mounted {
    mut service,
    identities,
  } = migrated(&directory)?;
  let archive = archive_in(&identities)?;
  let permits = [Permit {
    grant: Grant(2),
    file: archive.file,
    access: Access::Read,
  }];
  let (mut boot, server, mut connection) = connect()?;
  let mut impostor = service.client(&mut connection, &mut boot.kernel, server.id, &permits)?;
  let stale = Failure::Admission(supervised::Failure::Stale);
  assert_eq!(
    filesystem::open(Grant(2), archive.file, Access::Read).run(&mut impostor),
    Err(PlatformError::from(("FileSystem", "open", stale)))
  );
  let mut client = service.client(&mut connection, &mut boot.kernel, boot.root, &permits)?;
  let denied = Failure::Storage(Error::Denied);
  assert_eq!(
    filesystem::open(Grant(2), archive.file, Access::Edit).run(&mut client),
    Err(PlatformError::from(("FileSystem", "open", denied)))
  );
  let snapshot = filesystem::open(Grant(2), archive.file, Access::Read).run(&mut client)?;
  let mut output = [7; 8];
  let read = filesystem::read(snapshot, BytePosition(0), &mut output);
  let Ok(()) = connection.revoke();
  let mut revoked = service.client(&mut connection, &mut boot.kernel, boot.root, &permits)?;
  let refusal = Failure::Admission(supervised::Failure::Revoked);
  assert_eq!(
    read.run(&mut revoked),
    Err(PlatformError::from(("FileSystem", "read", refusal)))
  );
  assert_eq!(output, [7; 8]);
  release(boot, server)
}
