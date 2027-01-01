//! An installer never chooses a disk from discovery order. The approval
//! names the selected disk. A trial boot keeps its previous generation until
//! the base services start; an authentication refusal is not a boot fault.

use console_core_state_machine_contract::Fit;
use console_core_state_machine_contract::identity::{Generation, Grant, Session, User};
use console_core_state_machine_contract::{EffectDependencies, Never, Service};
use console_core_state_machine_sequence::sequence::{Next, Stage};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Firmware {
  Bios,
  Uefi,
  Hosted,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Inventory {
  pub firmware: Firmware,
  pub hardware: Grant,
  pub memory: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Disk(pub u128);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Volume(pub u128);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Destination {
  Provision {
    disk: Disk,
    approval: Grant,
  },
  Update {
    volume: Volume,
    installed: Generation,
  },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Image {
  pub source: Grant,
  pub generation: Generation,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Target {
  Install(Image, Destination),
  Installed,
  Hosted,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Installation {
  pub inventory: Inventory,
  pub image: Image,
  pub destination: Destination,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Root {
  pub volume: Volume,
  pub generation: Generation,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fallback {
  Previous(Root),
  RecoveryMedia,
  Host,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Selection {
  pub root: Root,
  pub fallback: Fallback,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct System {
  pub root: Root,
  pub services: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Login {
  pub user: User,
  pub session: Session,
  pub access: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Unsupported,
  Denied,
  InvalidImage,
  DiskChanged,
  NoSpace,
  Interrupted,
  Unavailable,
  Damaged,
  InvalidReply,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Outcome {
  Desktop(Login),
  Failed(Fault),
  Recovered { cause: Fault, fallback: Fallback },
  RecoveryFailed { cause: Fault, recovery: Fault },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Setup {
  Verify(Installation),
  Prepare(Installation, Grant),
  Stage(Installation, Grant, Volume),
  Activate(Root, Destination),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Boot {
  Enter(Selection),
  Mount(Selection, Grant),
  StartServices(Selection, Grant),
  Confirm(Selection, System),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Startup {
  Discover(Target),
  Setup(Setup),
  Select(Inventory),
  Boot(Boot),
  Authenticate(System),
  StartDesktop(Login),
  Recover(Fallback, Fault),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Observation {
  Discovered(Inventory),
  Verified(Grant),
  Prepared(Volume),
  Staged,
  Selected(Selection),
  Entered(Grant),
  Mounted(Grant),
  Started(Grant),
  Confirmed,
  Authenticated(Login),
  Presented,
  Recovered,
}

type Decision = Result<Next<Startup, Outcome>, Never>;

impl Stage for Startup {
  type Reply = Result<Observation, Fault>;
  type Output = Outcome;

  fn advance(self, reply: Self::Reply) -> Decision {
    match reply {
      Err(fault) => self.failed(fault),
      Ok(observation) => self.observed(observation),
    }
  }
}

impl Startup {
  fn failed(self, fault: Fault) -> Decision {
    Ok(match self {
      Self::Boot(boot) => {
        let Ok(selection) = boot.selection();
        Next::Run(Self::Recover(selection.fallback, fault))
      }
      Self::Recover(_, cause) => Next::Finish(Outcome::RecoveryFailed {
        cause,
        recovery: fault,
      }),
      Self::Discover(_)
      | Self::Setup(_)
      | Self::Select(_)
      | Self::Authenticate(_)
      | Self::StartDesktop(_) => Next::Finish(Outcome::Failed(fault)),
    })
  }

  fn observed(self, observation: Observation) -> Decision {
    match self {
      Self::Setup(setup) => setup.advance(observation),
      Self::Boot(boot) => boot.advance(observation),
      Self::Discover(_) | Self::Select(_) => self.discovered(observation),
      Self::Authenticate(_) | Self::StartDesktop(_) | Self::Recover(..) => {
        self.finish(observation)
      }
    }
  }

  fn discovered(self, observation: Observation) -> Decision {
    match (self, observation) {
      (
        Self::Discover(Target::Install(image, destination)),
        Observation::Discovered(inventory),
      ) => {
        let setup = Installation {
          inventory,
          image,
          destination,
        };
        Ok(Next::Run(Self::Setup(Setup::Verify(setup))))
      }
      (
        Self::Discover(Target::Installed | Target::Hosted),
        Observation::Discovered(inventory),
      ) => Ok(Next::Run(Self::Select(inventory))),
      (Self::Select(_), Observation::Selected(selection)) => {
        Ok(Next::Run(Self::Boot(Boot::Enter(selection))))
      }
      (
        Self::Discover(_)
        | Self::Setup(_)
        | Self::Boot(_)
        | Self::Select(_)
        | Self::Authenticate(_)
        | Self::StartDesktop(_)
        | Self::Recover(..),
        Observation::Discovered(_)
        | Observation::Verified(_)
        | Observation::Prepared(_)
        | Observation::Staged
        | Observation::Selected(_)
        | Observation::Entered(_)
        | Observation::Mounted(_)
        | Observation::Started(_)
        | Observation::Confirmed
        | Observation::Authenticated(_)
        | Observation::Presented
        | Observation::Recovered,
      ) => self.failed(Fault::InvalidReply),
    }
  }

  fn finish(self, observation: Observation) -> Decision {
    match (self, observation) {
      (Self::Authenticate(_), Observation::Authenticated(login)) => {
        Ok(Next::Run(Self::StartDesktop(login)))
      }
      (Self::StartDesktop(login), Observation::Presented) => {
        Ok(Next::Finish(Outcome::Desktop(login)))
      }
      (Self::Recover(fallback, cause), Observation::Recovered) => {
        Ok(Next::Finish(Outcome::Recovered { cause, fallback }))
      }
      (
        Self::Discover(_)
        | Self::Setup(_)
        | Self::Boot(_)
        | Self::Select(_)
        | Self::Authenticate(_)
        | Self::StartDesktop(_)
        | Self::Recover(..),
        Observation::Discovered(_)
        | Observation::Verified(_)
        | Observation::Prepared(_)
        | Observation::Staged
        | Observation::Selected(_)
        | Observation::Entered(_)
        | Observation::Mounted(_)
        | Observation::Started(_)
        | Observation::Confirmed
        | Observation::Authenticated(_)
        | Observation::Presented
        | Observation::Recovered,
      ) => self.failed(Fault::InvalidReply),
    }
  }
}

impl Setup {
  fn advance(self, observation: Observation) -> Decision {
    let next = match (self, observation) {
      (Self::Verify(plan), Observation::Verified(image)) => Self::Prepare(plan, image),
      (Self::Prepare(plan, image), Observation::Prepared(volume)) => {
        Self::Stage(plan, image, volume)
      }
      (Self::Stage(plan, _, volume), Observation::Staged) => Self::Activate(
        Root {
          volume,
          generation: plan.image.generation,
        },
        plan.destination,
      ),
      (Self::Activate(root, _), Observation::Selected(selection)) => {
        return activated(root, selection);
      }
      (
        Self::Verify(_) | Self::Prepare(..) | Self::Stage(..) | Self::Activate(..),
        Observation::Discovered(_)
        | Observation::Verified(_)
        | Observation::Prepared(_)
        | Observation::Staged
        | Observation::Selected(_)
        | Observation::Entered(_)
        | Observation::Mounted(_)
        | Observation::Started(_)
        | Observation::Confirmed
        | Observation::Authenticated(_)
        | Observation::Presented
        | Observation::Recovered,
      ) => {
        return Startup::Setup(self).failed(Fault::InvalidReply);
      }
    };

    Ok(Next::Run(Startup::Setup(next)))
  }
}

fn activated(root: Root, selection: Selection) -> Decision {
  let Ok(fit) = Fit::between(&root, &selection.root);

  match fit {
    Fit::Same => Ok(Next::Run(Startup::Boot(Boot::Enter(selection)))),
    Fit::Different => Ok(Next::Finish(Outcome::Failed(Fault::DiskChanged))),
  }
}

impl Boot {
  fn selection(self) -> Result<Selection, Never> {
    Ok(match self {
      Self::Enter(boot)
      | Self::Mount(boot, _)
      | Self::StartServices(boot, _)
      | Self::Confirm(boot, _) => boot,
    })
  }

  fn advance(self, observation: Observation) -> Decision {
    let next = match (self, observation) {
      (Self::Enter(boot), Observation::Entered(kernel)) => Self::Mount(boot, kernel),
      (Self::Mount(boot, _), Observation::Mounted(store)) => Self::StartServices(boot, store),
      (Self::StartServices(boot, _), Observation::Started(services)) => Self::Confirm(
        boot,
        System {
          root: boot.root,
          services,
        },
      ),
      (Self::Confirm(_, system), Observation::Confirmed) => {
        return Ok(Next::Run(Startup::Authenticate(system)));
      }
      (
        Self::Enter(_) | Self::Mount(..) | Self::StartServices(..) | Self::Confirm(..),
        Observation::Discovered(_)
        | Observation::Verified(_)
        | Observation::Prepared(_)
        | Observation::Staged
        | Observation::Selected(_)
        | Observation::Entered(_)
        | Observation::Mounted(_)
        | Observation::Started(_)
        | Observation::Confirmed
        | Observation::Authenticated(_)
        | Observation::Presented
        | Observation::Recovered,
      ) => {
        return Startup::Boot(self).failed(Fault::InvalidReply);
      }
    };

    Ok(Next::Run(Startup::Boot(next)))
  }
}

impl EffectDependencies for Startup {
  fn services(&self) -> Result<&'static [Service], Never> {
    match self {
      Self::Discover(_) => Ok(&[Service::Firmware]),
      Self::Setup(_) => Ok(&[Service::Installation]),
      Self::Select(_) | Self::Boot(_) | Self::Recover(..) => Ok(&[Service::Boot]),
      Self::Authenticate(_) => Ok(&[Service::Identity]),
      Self::StartDesktop(_) => Ok(&[Service::Session]),
    }
  }
}
