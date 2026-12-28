use console_core_computer_concepts::ByteCount;
use console_core_effect::portable::Effect;
use console_program_contract::services::identity::{Generation, Grant, Operation, Session, User};
use console_program_contract::services::startup::{
  self, Bootstrap, Desktop, Destination, Discovery, Disk, Drive, Fallback, Fault, Firmware,
  Image, Installation, Installer, Inventory, Loader, Login, Root, Selection, Source, System,
  Target, Volume,
};

pub const ROOT: Root = Root {
  volume: Volume(1),
  generation: Generation(2),
};
pub const PREVIOUS: Root = Root {
  volume: Volume(1),
  generation: Generation(1),
};
pub const LOGIN: Login = Login {
  user: User(1),
  session: Session(2),
  access: Grant(3),
};
pub const IMAGE: Image = Image {
  source: Grant(4),
  generation: ROOT.generation,
};
pub const DISK: Destination = Destination::Provision {
  disk: Disk(5),
  approval: Grant(6),
};
const DRIVE: Drive = Drive {
  disk: Disk(5),
  capacity: ByteCount(1_000_000),
  installed: None,
};
const MEDIA: Source = Source::Removable(IMAGE.source);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Status {
  Blank,
  Prepared,
  Staged,
  Trial,
  Installed(Root),
  Recovery,
}

pub struct Computer {
  pub firmware: Firmware,
  pub status: Status,
  pub verification: Result<Grant, Fault>,
  pub mount: Result<Grant, Fault>,
  pub desktop: Option<Login>,
}

pub const BLANK: Computer = Computer {
  firmware: Firmware::Uefi,
  status: Status::Blank,
  verification: Ok(Grant(7)),
  mount: Ok(Grant(8)),
  desktop: None,
};

fn check<T: Eq>(actual: T, expected: T) -> Result<(), Fault> {
  (actual == expected)
    .then_some(())
    .ok_or(Fault::InvalidReply)
}

impl Computer {
  fn validate_destination(&self, destination: Destination) -> Result<(), Fault> {
    let expected = match destination {
      Destination::Provision { .. } => {
        (destination == DISK).then_some(()).ok_or(Fault::Denied)?;
        Status::Blank
      }
      Destination::Update { volume, installed } => Status::Installed(Root {
        volume,
        generation: installed,
      }),
    };

    (self.status == expected)
      .then_some(())
      .ok_or(Fault::DiskChanged)
  }
}

impl Bootstrap for Computer {
  fn firmware(&mut self) -> Result<Inventory, Fault> {
    Ok(Inventory {
      firmware: self.firmware,
      hardware: Grant(1),
      memory: Grant(2),
    })
  }

  fn source(&mut self, _: Inventory, index: u32) -> Result<Option<Source>, Fault> {
    Ok((index == 0).then_some(MEDIA))
  }

  fn load(&mut self, source: Source) -> Result<Image, Fault> {
    check(source, MEDIA)?;
    Ok(IMAGE)
  }

  fn drive(&mut self, _: Inventory, index: u32) -> Result<Option<Drive>, Fault> {
    Ok((index == 0).then_some(DRIVE))
  }

  fn approve(&mut self, drive: Drive, image: Image) -> Result<Grant, Fault> {
    check(drive, DRIVE)?;
    check(image, IMAGE)?;
    Ok(Grant(6))
  }
}

fn image(computer: &mut Computer, inventory: Inventory) -> Result<Image, Fault> {
  let source = startup::source(inventory, 0).run(computer)?;
  let media = source.ok_or(Fault::Unavailable)?;
  startup::load(media).run(computer)
}

pub fn setup(computer: &mut Computer) -> Result<Target, Fault> {
  let inventory = startup::firmware().run(computer)?;
  let candidate = image(computer, inventory)?;
  let selected = startup::drive(inventory, 0).run(computer)?;
  let drive = selected.ok_or(Fault::Unavailable)?;
  startup::provision(drive, candidate).run(computer)
}

impl Discovery for Computer {
  fn discover(&mut self, _: Operation, _: Target) -> Result<Inventory, Fault> {
    self.firmware()
  }
}

impl Installer for Computer {
  fn verify(&mut self, _: Operation, plan: Installation) -> Result<Grant, Fault> {
    check(plan.image, IMAGE)?;
    check(plan.inventory.firmware, self.firmware)?;
    self.verification
  }

  fn prepare(
    &mut self,
    _: Operation,
    plan: Installation,
    verified: Grant,
  ) -> Result<Volume, Fault> {
    check(self.verification, Ok(verified))?;
    self.validate_destination(plan.destination)?;
    self.status = Status::Prepared;
    Ok(ROOT.volume)
  }

  fn stage(
    &mut self,
    _: Operation,
    plan: Installation,
    verified: Grant,
    volume: Volume,
  ) -> Result<(), Fault> {
    check(self.status, Status::Prepared)?;
    check(self.verification, Ok(verified))?;
    check(
      Root {
        volume,
        generation: plan.image.generation,
      },
      ROOT,
    )?;
    self.status = Status::Staged;
    Ok(())
  }

  fn activate(
    &mut self,
    _: Operation,
    root: Root,
    destination: Destination,
  ) -> Result<Selection, Fault> {
    check(self.status, Status::Staged)?;
    self.status = Status::Trial;
    let fallback = match destination {
      Destination::Provision { .. } => Fallback::RecoveryMedia,
      Destination::Update { volume, installed } => Fallback::Previous(Root {
        volume,
        generation: installed,
      }),
    };

    Ok(Selection { root, fallback })
  }
}

impl Loader for Computer {
  fn select(&mut self, _: Operation, inventory: Inventory) -> Result<Selection, Fault> {
    check(inventory.firmware, self.firmware)?;
    check(self.status, Status::Installed(ROOT))?;
    Ok(Selection {
      root: ROOT,
      fallback: Fallback::Host,
    })
  }

  fn enter(&mut self, _: Operation, selection: Selection) -> Result<Grant, Fault> {
    check(selection.root, ROOT)?;
    Ok(Grant(9))
  }

  fn mount(&mut self, _: Operation, root: Root, kernel: Grant) -> Result<Grant, Fault> {
    check(root, ROOT)?;
    check(kernel, Grant(9))?;
    self.mount
  }

  fn start_services(&mut self, _: Operation, root: Root, store: Grant) -> Result<Grant, Fault> {
    check(root, ROOT)?;
    check(self.mount, Ok(store))?;
    Ok(Grant(10))
  }

  fn confirm(&mut self, _: Operation, system: System) -> Result<(), Fault> {
    check(system.services, Grant(10))?;
    self.status = Status::Installed(system.root);
    Ok(())
  }

  fn recover(&mut self, _: Operation, fallback: Fallback) -> Result<(), Fault> {
    self.status = match fallback {
      Fallback::Previous(root) => Status::Installed(root),
      Fallback::RecoveryMedia | Fallback::Host => Status::Recovery,
    };
    Ok(())
  }
}

impl Desktop for Computer {
  fn authenticate(&mut self, _: Operation, system: System) -> Result<Login, Fault> {
    check(self.status, Status::Installed(system.root))?;
    Ok(LOGIN)
  }

  fn start_desktop(&mut self, _: Operation, login: Login) -> Result<(), Fault> {
    self.desktop = Some(login);
    Ok(())
  }
}
