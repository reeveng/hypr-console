//! Bootstrap publishes the routes of admitted applications. Only the trusted
//! desktop may follow a user gesture on behalf of the live source window.
//! Deliver the route to the returned context without copying source grants.

use super::{
  BTreeMap, Context, Digest, DocumentAccess, Fault, Generation, Known, Launch, Lifetime, Phase,
  Program, ProgramStorage, Session, Started,
};
use console_core_never::Never;
use console_core_schema::{Equivalence, Identity, Schema};
pub use console_program_contract::applications::links::{InvalidLink, Link, Route};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Window {
  Reuse,
  New,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Delivery {
  Running { context: Context, link: Link },
  Started { launch: Started, link: Link },
}

#[derive(Default)]
pub(super) struct Registry {
  generations: BTreeMap<u128, BTreeMap<Link, (Program, Window)>>,
}

impl<D: Digest + Clone> Session<D> {
  #[doc = "One owner per application name, up to 256 public routes per generation."]
  pub fn register_link(
    &mut self,
    generation: Generation,
    program: Program,
    link: Link,
    window: Window,
  ) -> Result<(), Fault> {
    let admission = self
      .admitted
      .get(&generation.0)
      .and_then(|apps| apps.get(&program.0))
      .ok_or(Fault::UnknownProgram)?;

    match admission.storage {
      ProgramStorage::ServiceRecord(_) => return Err(Fault::Denied),
      ProgramStorage::Ephemeral | ProgramStorage::PrivateSettings(_) => {}
    }

    let routes = self.links.generations.entry(generation.0).or_default();
    check_owner(routes, &link, program)?;

    match routes.len() {
      0..=255 => {
        let _previous = routes.insert(link, (program, window));
        Ok(())
      }
      _ => Err(Fault::Exhausted),
    }
  }
}

fn check_owner(
  routes: &BTreeMap<Link, (Program, Window)>,
  link: &Link,
  program: Program,
) -> Result<(), Fault> {
  match Known::from(routes.contains_key(link)) {
    Known::Held => return Err(Fault::ConflictingHandler),
    Known::New => {}
  }

  let Ok(application) = link.application();

  for (known, (owner, _)) in routes {
    let Ok(registered) = known.application();
    let Ok(name) = Identity::SCHEMA.equivalent(&registered, &application);
    let Ok(handler) = Identity::SCHEMA.equivalent(owner, &program);

    match (name, handler) {
      (Equivalence::Equal, Equivalence::Different) => return Err(Fault::ConflictingHandler),
      (Equivalence::Different, Equivalence::Different)
      | (Equivalence::Equal | Equivalence::Different, Equivalence::Equal) => {}
    }
  }

  Ok(())
}

impl<D: Digest + Clone, Role: DocumentAccess> Session<D, Role> {
  fn handler_for(&self, source: Context, link: &Link) -> Result<(Program, Window), Fault> {
    let generation = self.booted()?;
    let current = self.live(source)?;
    let Ok(active) = Identity::SCHEMA.equivalent(&current.generation, &generation);

    match active {
      Equivalence::Equal => {}
      Equivalence::Different => return Err(Fault::Denied),
    }

    self
      .links
      .generations
      .get(&generation.0)
      .and_then(|routes| routes.get(link))
      .copied()
      .ok_or(Fault::Denied)
  }

  #[doc = "Only registered links in the source's active generation may navigate."]
  pub fn open_link(&mut self, source: Context, link: Link) -> Result<Delivery, Fault> {
    let (program, window) = self.handler_for(source, &link)?;
    let launch = self.admitted_launch(program, Lifetime::Bound)?;
    let Ok(reuse) = self.destination(window, &launch);

    match reuse {
      Some(context) => Ok(Delivery::Running { context, link }),
      None => {
        let started = self.start(launch)?;
        Ok(Delivery::Started {
          launch: started,
          link,
        })
      }
    }
  }

  fn destination(&self, window: Window, launch: &Launch) -> Result<Option<Context>, Never> {
    match window {
      Window::New => return Ok(None),
      Window::Reuse => {}
    }

    let target = (launch.generation, launch.program, launch.storage);

    for (id, running) in &self.running {
      match running.phase {
        Phase::Stopped(..) => continue,
        Phase::Running(_) => {}
      }

      let candidate = (running.generation, running.program, running.storage);
      let Ok(relation) = Identity::SCHEMA.equivalent(&candidate, &target);

      match relation {
        Equivalence::Equal => return Ok(Some(Context(*id))),
        Equivalence::Different => {}
      }
    }

    Ok(None)
  }
}
