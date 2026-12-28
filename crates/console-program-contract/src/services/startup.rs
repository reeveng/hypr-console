//! Providers journal mutations by operation and stage. Prepare checks the
//! selected disk and approval again before writing. Activation makes a
//! verified, flushed generation a trial, retaining its rollback target.
//! Enter resumes on the other side of a reboot with the same operation.

use console_core_computer_concepts::ByteCount;
use console_core_effect::portable::Effect;
use console_core_state_machine::identity::{Grant, Operation};
use console_core_state_machine::sequence::{Completion, Issued, Sequence, State};
pub use console_core_state_machine::startup::{
  Boot, Destination, Disk, Fallback, Fault, Firmware, Image, Installation, Inventory, Login,
  Observation, Outcome, Root, Selection, Setup, Startup, System, Target, Volume,
};
use console_core_state_machine::{Never, RestorableMachine};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Source {
  Removable(Grant),
  Network(Grant),
  Recovery(Grant),
  Host(Grant),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Drive {
  pub disk: Disk,
  pub capacity: ByteCount,
  pub installed: Option<Root>,
}

pub trait Bootstrap {
  fn firmware(&mut self) -> Result<Inventory, Fault>;

  fn source(&mut self, inventory: Inventory, index: u32) -> Result<Option<Source>, Fault>;

  fn load(&mut self, source: Source) -> Result<Image, Fault>;

  fn drive(&mut self, inventory: Inventory, index: u32) -> Result<Option<Drive>, Fault>;

  fn approve(&mut self, drive: Drive, image: Image) -> Result<Grant, Fault>;
}

#[must_use = "obtain the initial hardware and memory grants"]
pub fn firmware<P: Bootstrap>() -> impl Effect<Inventory, Fault, P> {
  P::firmware
}

#[must_use = "enumerate boot sources visible to this firmware"]
pub fn source<P: Bootstrap>(
  inventory: Inventory,
  index: u32,
) -> impl Effect<Option<Source>, Fault, P> {
  move |provider: &mut P| provider.source(inventory, index)
}

#[must_use = "read the candidate image without activating it"]
pub fn load<P: Bootstrap>(source: Source) -> impl Effect<Image, Fault, P> {
  move |provider: &mut P| provider.load(source)
}

#[must_use = "inspect a drive before requesting installation"]
pub fn drive<P: Bootstrap>(
  inventory: Inventory,
  index: u32,
) -> impl Effect<Option<Drive>, Fault, P> {
  move |provider: &mut P| provider.drive(inventory, index)
}

#[must_use = "obtain explicit approval for this image and disk together"]
pub fn provision<P: Bootstrap>(drive: Drive, image: Image) -> impl Effect<Target, Fault, P> {
  move |provider: &mut P| {
    let approval = provider.approve(drive, image)?;
    Ok(Target::Install(
      image,
      Destination::Provision {
        disk: drive.disk,
        approval,
      },
    ))
  }
}

pub trait Discovery {
  fn discover(&mut self, operation: Operation, target: Target) -> Result<Inventory, Fault>;
}

pub trait Installer {
  fn verify(&mut self, operation: Operation, plan: Installation) -> Result<Grant, Fault>;

  fn prepare(
    &mut self,
    operation: Operation,
    plan: Installation,
    verified: Grant,
  ) -> Result<Volume, Fault>;

  fn stage(
    &mut self,
    operation: Operation,
    plan: Installation,
    verified: Grant,
    volume: Volume,
  ) -> Result<(), Fault>;

  fn activate(
    &mut self,
    operation: Operation,
    root: Root,
    destination: Destination,
  ) -> Result<Selection, Fault>;
}

pub trait Loader {
  fn select(&mut self, operation: Operation, inventory: Inventory) -> Result<Selection, Fault>;

  fn enter(&mut self, operation: Operation, selection: Selection) -> Result<Grant, Fault>;

  fn mount(&mut self, operation: Operation, root: Root, kernel: Grant) -> Result<Grant, Fault>;

  fn start_services(
    &mut self,
    operation: Operation,
    root: Root,
    store: Grant,
  ) -> Result<Grant, Fault>;

  fn confirm(&mut self, operation: Operation, system: System) -> Result<(), Fault>;

  fn recover(&mut self, operation: Operation, fallback: Fallback) -> Result<(), Fault>;
}

pub trait Desktop {
  fn authenticate(&mut self, operation: Operation, system: System) -> Result<Login, Fault>;

  fn start_desktop(&mut self, operation: Operation, login: Login) -> Result<(), Fault>;
}

pub type Progress = State<Startup, Outcome>;
pub type Reply = Completion<Startup, Result<Observation, Fault>>;

#[must_use = "supply the machine that owns this installation"]
pub fn start<P: Discovery + Installer + Loader + Desktop>(
  operation: Operation,
  target: Target,
  previous: Option<Progress>,
  limit: u32,
) -> impl Effect<Progress, Never, P> {
  let initial = Issued {
    operation,
    stage: Startup::Discover(target),
  };
  Sequence::checkpoint(initial, previous, limit, perform)
}

#[must_use = "feed the correlated reply back into the startup sequence"]
pub fn perform<P: Discovery + Installer + Loader + Desktop>(
  request: Issued<Startup>,
) -> impl Effect<Reply, Never, P> {
  move |provider: &mut P| {
    let operation = request.operation;
    let reply = match request.stage {
      Startup::Discover(target) => provider
        .discover(operation, target)
        .map(Observation::Discovered),
      Startup::Setup(setup) => install(operation, setup).run(provider),
      Startup::Boot(boot) => boot_system(operation, boot).run(provider),
      Startup::Select(_)
      | Startup::Recover(..)
      | Startup::Authenticate(_)
      | Startup::StartDesktop(_) => session(request, provider),
    };

    Ok(Completion { request, reply })
  }
}

#[must_use = "run with the installer for the selected disk"]
pub fn install<P: Installer>(
  operation: Operation,
  setup: Setup,
) -> impl Effect<Observation, Fault, P> {
  move |provider: &mut P| match setup {
    Setup::Verify(plan) => provider.verify(operation, plan).map(Observation::Verified),
    Setup::Prepare(plan, image) => provider
      .prepare(operation, plan, image)
      .map(Observation::Prepared),
    Setup::Stage(plan, image, volume) => provider
      .stage(operation, plan, image, volume)
      .map(|()| Observation::Staged),
    Setup::Activate(root, destination) => provider
      .activate(operation, root, destination)
      .map(Observation::Selected),
  }
}

#[must_use = "run with the loader that owns the selected generation"]
pub fn boot_system<P: Loader>(
  operation: Operation,
  boot: Boot,
) -> impl Effect<Observation, Fault, P> {
  move |provider: &mut P| match boot {
    Boot::Enter(selection) => provider
      .enter(operation, selection)
      .map(Observation::Entered),
    Boot::Mount(selection, kernel) => provider
      .mount(operation, selection.root, kernel)
      .map(Observation::Mounted),
    Boot::StartServices(selection, store) => provider
      .start_services(operation, selection.root, store)
      .map(Observation::Started),
    Boot::Confirm(_, system) => provider
      .confirm(operation, system)
      .map(|()| Observation::Confirmed),
  }
}

fn session<P: Loader + Desktop>(
  request: Issued<Startup>,
  provider: &mut P,
) -> Result<Observation, Fault> {
  let operation = request.operation;

  match request.stage {
    Startup::Select(inventory) => provider
      .select(operation, inventory)
      .map(Observation::Selected),
    Startup::Recover(fallback, _) => provider
      .recover(operation, fallback)
      .map(|()| Observation::Recovered),
    Startup::Authenticate(system) => provider
      .authenticate(operation, system)
      .map(Observation::Authenticated),
    Startup::StartDesktop(login) => provider
      .start_desktop(operation, login)
      .map(|()| Observation::Presented),
    Startup::Discover(_) | Startup::Setup(_) | Startup::Boot(_) => Err(Fault::InvalidReply),
  }
}
