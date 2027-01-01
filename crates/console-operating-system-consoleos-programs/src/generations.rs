//! The boot root, a possible rollback root and the next staged candidate.
//! Staging is independent of a trial. Activation waits for that trial to
//! finish. Only successful store effects change which roots the session owns.

use super::{Digest, Fault, Generation, Known, Never, Store, StorePath};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};

pub(super) struct Held {
  pub(super) generation: Generation,
  pub(super) root: StorePath,
}

#[derive(Default)]
#[expect(
  clippy::large_enum_variant,
  reason = "a session owns one boot record and keeps its three root slots inline to avoid allocating on installation"
)]
pub(super) enum Generations {
  #[default]
  Empty,
  Installed(Installed),
}

pub(super) struct Installed {
  current: Held,
  trial: Trial,
  staged: Option<Held>,
}

enum Trial {
  Confirmed,
  Open { previous: Held },
}

pub(super) enum Request {
  Install(Held),
  Stage(Held),
  Activate,
  Confirm,
  Rollback,
}

impl Generations {
  pub(super) fn current(&self) -> Result<&Held, Fault> {
    match self {
      Self::Empty => Err(Fault::NotInstalled),
      Self::Installed(roots) => Ok(&roots.current),
    }
  }

  pub(super) fn root(&self, generation: Generation) -> Result<&StorePath, Fault> {
    match self {
      Self::Empty => Err(Fault::UnknownGeneration),
      Self::Installed(roots) => {
        let Ok(found) = roots.find(generation);
        found.ok_or(Fault::UnknownGeneration)
      }
    }
  }

  pub(super) fn change<D: Digest + Clone>(
    &mut self,
    request: Request,
  ) -> impl Effect<(), Fault, Store<D>> {
    move |store: &mut Store<D>| {
      let Ok(work) = Self::apply_to(self, request);

      match work {
        None => Ok(()),
        Some(Work::Refused(fault)) => Err(fault),
        Some(Work::CheckDuplicate(root)) => {
          store.read(&root)?;
          Err(Fault::DuplicateGeneration)
        }
        Some(Work::Retain(held)) => {
          store.retain(&held.root)?;
          let Ok(()) = self.retained(held);
          Ok(())
        }
        Some(Work::Release(which)) => self.release(which, store),
      }
    }
  }

  fn retained(&mut self, held: Held) -> Result<(), Never> {
    match self {
      Self::Empty => {
        *self = Self::Installed(Installed {
          current: held,
          trial: Trial::Confirmed,
          staged: None,
        });
      }
      Self::Installed(roots) => roots.staged = Some(held),
    }

    Ok(())
  }

  fn release<D: Digest + Clone>(
    &mut self,
    which: Release,
    store: &mut Store<D>,
  ) -> Result<(), Fault> {
    let roots = match self {
      Self::Installed(roots) => roots,
      Self::Empty => return Err(Fault::NotInstalled),
    };
    let previous = match &mut roots.trial {
      Trial::Open { previous } => previous,
      Trial::Confirmed => return Err(Fault::NothingToRollBack),
    };

    match which {
      Release::Previous => store.release(&previous.root)?,
      Release::Current => {
        store.release(&roots.current.root)?;
        core::mem::swap(&mut roots.current, previous);
      }
    }

    roots.trial = Trial::Confirmed;
    Ok(())
  }
}

pub(super) enum Release {
  Previous,
  Current,
}

pub(super) enum Work {
  Retain(Held),
  #[doc = "A missing root takes precedence over a duplicate generation."]
  CheckDuplicate(StorePath),
  Release(Release),
  Refused(Fault),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Retain(_) | Self::CheckDuplicate(_) | Self::Release(_) => &[Service::Software],
      Self::Refused(_) => &[],
    })
  }
}

#[doc = "Owner = The installation owns the retained program roots in its store."]
#[doc = "Lifetime = 1 installation with at most one open trial"]
#[doc = "Cost = 3 generation slots for current, staged and rollback roots"]
#[doc = "Failure = Refused changes retain the existing roots and duplicate checks grant no new slot."]
#[doc = "Recovery = Confirmation releases the previous root and rollback releases the trial root."]
#[doc = "Late events = Only a staged generation can activate and only an open trial can roll back."]
#[doc = "Authorize Initialize by program store -> none"]
#[doc = "Authorize Install by installer -> Retain, Refused"]
#[doc = "Authorize Stage by installer -> Retain, CheckDuplicate, Refused"]
#[doc = "Authorize Activate by installation owner -> Refused"]
#[doc = "Authorize Confirm by installation owner -> Release"]
#[doc = "Authorize Rollback by installation owner -> Release, Refused"]
impl SingleEffectMachine for Generations {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), previous: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Empty,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let effect = match (&mut state, request) {
      (Self::Empty, Request::Install(held)) => Some(Work::Retain(held)),
      (Self::Empty, Request::Stage(_)) => Some(Work::Refused(Fault::NotInstalled)),
      (Self::Empty, Request::Activate) => Some(Work::Refused(Fault::NothingStaged)),
      (Self::Empty, Request::Confirm) => None,
      (Self::Empty, Request::Rollback) => Some(Work::Refused(Fault::NothingToRollBack)),
      (Self::Installed(_), Request::Install(_)) => Some(Work::Refused(Fault::AlreadyInstalled)),
      (Self::Installed(roots), Request::Stage(held)) => {
        let Ok(work) = roots.stage(held);
        Some(work)
      }
      (Self::Installed(roots), Request::Activate) => {
        let Ok(work) = roots.activate();
        work
      }
      (Self::Installed(roots), Request::Confirm) => match roots.trial {
        Trial::Confirmed => None,
        Trial::Open { .. } => Some(Work::Release(Release::Previous)),
      },
      (Self::Installed(roots), Request::Rollback) => Some(match roots.trial {
        Trial::Confirmed => Work::Refused(Fault::NothingToRollBack),
        Trial::Open { .. } => Work::Release(Release::Current),
      }),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Installed {
  fn find(&self, generation: Generation) -> Result<Option<&StorePath>, Never> {
    let previous = match &self.trial {
      Trial::Confirmed => None,
      Trial::Open { previous } => Some(previous),
    };
    Ok(
      [Some(&self.current), self.staged.as_ref(), previous]
        .into_iter()
        .flatten()
        .find(|held| held.generation == generation)
        .map(|held| &held.root),
    )
  }

  fn stage(&self, held: Held) -> Result<Work, Never> {
    match Known::from(self.staged.is_some()) {
      Known::Held => return Ok(Work::Refused(Fault::AlreadyStaged)),
      Known::New => {}
    }

    let Ok(found) = self.find(held.generation);
    Ok(match Known::from(found.is_some()) {
      Known::Held => Work::CheckDuplicate(held.root),
      Known::New => Work::Retain(held),
    })
  }

  fn activate(&mut self) -> Result<Option<Work>, Never> {
    Ok(match (self.staged.take(), &self.trial) {
      (None, _) => Some(Work::Refused(Fault::NothingStaged)),
      (Some(next), Trial::Open { .. }) => {
        self.staged = Some(next);
        Some(Work::Refused(Fault::TrialOpen))
      }
      (Some(next), Trial::Confirmed) => {
        let previous = core::mem::replace(&mut self.current, next);
        self.trial = Trial::Open { previous };
        None
      }
    })
  }
}
