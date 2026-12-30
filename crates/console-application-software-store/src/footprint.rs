//! Reads sizes for one selection with separate workers for estimates and installed sizes.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_operation_slots::{InsertError, ReplyStatus, SerialOperation};
use console_core_schema::{Equivalence, Identity, Schema};
use std::io;
use std::path::PathBuf;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_package_manager::{system, tools, user};

use crate::catalogue::Source;

#[derive(Clone, PartialEq, Eq)]
pub enum Query {
  Estimate(Source),
  Installed(Source),
  NixOutputs(Vec<PathBuf>),
}

impl Query {
  fn description(&self, outcome: Option<String>) -> Result<String, Never> {
    Ok(match outcome {
      Some(text) => text,
      None => {
        let Ok(message) = self.unavailable();
        message.to_owned()
      }
    })
  }

  fn kind(&self) -> Result<Lookup, Never> {
    Ok(match self {
      Self::Estimate(_) => Lookup::Estimate,
      Self::Installed(_) | Self::NixOutputs(_) => Lookup::Installed,
    })
  }

  pub fn measure(&self) -> io::Result<Option<String>> {
    match self {
      Self::Estimate(source) => estimate(source),
      Self::Installed(source) => installed(source),
      Self::NixOutputs(outputs) => {
        let count = user::LocalNix::run(user::installed_size(outputs))?;
        let Ok(size) = formatted(count);
        Ok(Some(format!("Installed package size  {size}")))
      }
    }
  }

  fn unavailable(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Estimate(_) => "Install size estimate unavailable",
      Self::Installed(_) | Self::NixOutputs(_) => "Installed size unavailable",
    })
  }
}

fn estimate(source: &Source) -> io::Result<Option<String>> {
  match source {
    Source::Nix(installable) => estimate_for_nix(installable),
    Source::Pacman(package) => estimate_for_pacman(package),
    Source::Flatpak(reference) => {
      let sizes = console_package_manager::flatpak::LocalPrograms::run(reference.estimate())?;
      Ok(sizes.map(|estimate| {
        let Ok(text) = package_estimate(&estimate.installed, estimate.download.as_deref());
        text
      }))
    }
    Source::Aur(_) | Source::Mise { .. } => Ok(None),
  }
}

fn estimate_for_nix(
  installable: &console_package_manager::user::Installable,
) -> io::Result<Option<String>> {
  let estimate = user::LocalNix::run(installable.estimate())?;
  Ok(match estimate {
    user::Estimate::Present => Some(String::from("Estimated extra disk space  0 B")),
    user::Estimate::Fetch { download, unpacked } => Some(format!(
      "Estimated extra disk space  {unpacked}, download  {download}"
    )),
    user::Estimate::RequiresBuild => Some(String::from(
      "Install size estimate unavailable. A build is required.",
    )),
    user::Estimate::Unavailable => None,
  })
}

fn estimate_for_pacman(package: &str) -> io::Result<Option<String>> {
  let sizes = system::LocalPacman::run(system::applications::estimate(package))?;
  let Ok(text) = package_estimate(&sizes.installed, sizes.download.as_deref());
  Ok(Some(text))
}

fn installed(source: &Source) -> io::Result<Option<String>> {
  let size = match source {
    Source::Pacman(package) | Source::Aur(package) => {
      system::LocalPacman::run(system::applications::installed_size(package))
    }
    Source::Flatpak(reference) => {
      console_package_manager::flatpak::LocalPrograms::run(reference.installed_size())
    }
    Source::Mise {
      tool,
      version: Some(version),
    } => installed_tool(tool, tools::applications::Version(version)),
    Source::Nix(_) | Source::Mise { version: None, .. } => return Ok(None),
  };
  size.map(|formatted| Some(format!("Installed package size  {formatted}")))
}

fn installed_tool(tool: &str, version: tools::applications::Version<'_>) -> io::Result<String> {
  let count = tools::LocalTools::run(tools::applications::installed_size(tool, version))?;
  let Ok(size) = formatted(count);
  Ok(size)
}

fn package_estimate(installed: &str, download: Option<&str>) -> Result<String, Never> {
  Ok(match download {
    Some(size) => format!("Estimated package size  {installed}, download  {size}"),
    None => format!("Estimated package size  {installed}"),
  })
}

fn formatted(bytes: u64) -> Result<String, Never> {
  const KIB: u64 = 1024;
  const MIB: u64 = KIB * KIB;
  const GIB: u64 = KIB * MIB;

  let (scale, unit) = match bytes {
    0..KIB => return Ok(format!("{bytes} B")),
    KIB..MIB => (KIB, "KiB"),
    MIB..GIB => (MIB, "MiB"),
    GIB.. => (GIB, "GiB"),
  };
  let whole = bytes.within_limits_divide(scale);
  let remainder = bytes.within_limits_subtract(whole.within_limits_multiply(scale));
  let tenth = remainder
    .within_limits_multiply(10)
    .within_limits_divide(scale);
  Ok(format!("{whole}.{tenth} {unit}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
  lookup: Lookup,
  generation: u64,
}

#[derive(Default)]
enum Display {
  #[default]
  Closed,
  Looking(Query),
  Ready(Query, String),
}

#[derive(Default)]
pub struct State {
  display: Display,
  workers: Workers,
}

#[derive(Default)]
struct Workers {
  estimate: SerialOperation,
  installed: SerialOperation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lookup {
  Estimate,
  Installed,
}

impl Workers {
  fn slot(&mut self, lookup: Lookup) -> Result<&mut SerialOperation, Never> {
    Ok(match lookup {
      Lookup::Estimate => &mut self.estimate,
      Lookup::Installed => &mut self.installed,
    })
  }
}

impl Display {
  fn finish(&mut self, outcome: Option<String>) -> Result<(), Never> {
    *self = match std::mem::take(self) {
      Self::Looking(query) => {
        let Ok(text) = query.description(outcome);
        Self::Ready(query, text)
      }
      settled @ (Self::Closed | Self::Ready(_, _)) => settled,
    };

    Ok(())
  }
}

impl State {
  pub fn text(&self) -> Result<&str, Never> {
    Ok(match &self.display {
      Display::Closed => "",
      Display::Looking(_) => "Checking package size…",
      Display::Ready(_, said) => said,
    })
  }

  fn select(&mut self, selection: Option<Query>) -> Result<(), Never> {
    let Ok(current) = self.select_display();

    let Ok(same) = Identity::SCHEMA.equivalent(&current, &selection.as_ref());

    match same {
      Equivalence::Equal => {}
      Equivalence::Different => {
        let Ok(()) = self.workers.estimate.supersede();
        let Ok(()) = self.workers.installed.supersede();
        self.display = match selection {
          Some(query) => Display::Looking(query),
          None => Display::Closed,
        }
      }
    }

    Ok(())
  }

  fn select_display(&mut self) -> Result<Option<&Query>, Never> {
    Ok(match &self.display {
      Display::Closed => None,
      Display::Looking(query) | Display::Ready(query, _) => Some(query),
    })
  }

  fn next(&mut self) -> Result<Option<Read>, Never> {
    let query = match &self.display {
      Display::Looking(query) => query,
      Display::Closed | Display::Ready(_, _) => return Ok(None),
    };
    let Ok(lookup) = query.kind();
    let Ok(worker) = self.workers.slot(lookup);
    let generation = match worker.begin() {
      Ok(generation) => generation,
      Err(InsertError::Occupied) => return Ok(None),
      Err(InsertError::Exhausted) => {
        let Ok(()) = self.display.finish(None);

        return Ok(None);
      }
    };

    Ok(Some(Read {
      ticket: Ticket { lookup, generation },
      query: query.clone(),
    }))
  }

  fn finished(&mut self, ticket: Ticket, outcome: Option<String>) -> Result<(), Never> {
    let Ok(worker) = self.workers.slot(ticket.lookup);
    let Ok(finished) = worker.complete(ticket.generation);

    match finished {
      Some(ReplyStatus::Current) => self.display.finish(outcome),
      Some(ReplyStatus::Stale) | None => Ok(()),
    }
  }
}

pub struct Read {
  pub ticket: Ticket,
  pub query: Query,
}

impl EffectDependencies for Read {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}

pub enum Request {
  Select(Option<Query>),
  Finished(Ticket, Option<String>),
}

pub struct Footprint;

#[doc = "Owner = Store detail panel"]
#[doc = "Lifetime = 1 package size tracking session"]
#[doc = "Cost = 1 read per transition at most, with one outstanding read per lookup kind."]
#[doc = "Failure = Missing size data leaves the value unavailable."]
#[doc = "Recovery = A selection or completion can start the next required read."]
#[doc = "Late events = Changing or closing the selection revokes publication. Only the matching reply releases its worker."]
#[doc = "Authorize Initialize by detail panel -> none"]
#[doc = "Authorize Select by package selection -> Read"]
#[doc = "Authorize Finished by size worker -> Read"]
impl SingleEffectMachine for Footprint {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Read;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Read>, Never> {
    Ok(SingleTransition {
      state: State::default(),
      effect: None,
    })
  }

  fn handle(mut state: State, request: Request) -> Result<SingleTransition<State, Read>, Never> {
    let Ok(()) = match request {
      Request::Select(selection) => state.select(selection),
      Request::Finished(ticket, outcome) => state.finished(ticket, outcome),
    };
    let Ok(effect) = state.next();
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reopening_the_same_package_waits_for_a_fresh_size() -> io::Result<()> {
    let query = Query::Estimate(Source::Pacman(String::from("obs-studio")));
    let mut state = State::default();
    let select = || Request::Select(Some(query.clone()));
    let Ok(started) = Footprint::apply_to(&mut state, select());
    let old = started.ok_or_else(|| io::Error::other("Estimate did not start"))?;
    let Ok(closed) = Footprint::apply_to(&mut state, Request::Select(None));
    assert!(closed.is_none());
    assert_eq!(state.text(), Ok(""));
    let Ok(reopened) = Footprint::apply_to(&mut state, select());
    assert!(reopened.is_none());

    let late = Request::Finished(old.ticket, Some(String::from("Old size")));
    let Ok(replacement) = Footprint::apply_to(&mut state, late);
    assert_eq!(state.text(), Ok("Checking package size…"));
    let current = replacement.ok_or_else(|| io::Error::other("Missing fresh estimate"))?;
    assert!(current.ticket != old.ticket);
    let Ok(duplicate) = Footprint::apply_to(&mut state, Request::Finished(old.ticket, None));
    assert!(duplicate.is_none());
    assert_eq!(state.text(), Ok("Checking package size…"));

    let Ok(repeated) = Footprint::apply_to(&mut state, select());
    assert!(repeated.is_none());
    let answer = Request::Finished(current.ticket, Some(String::from("Fresh size")));
    let Ok(done) = Footprint::apply_to(&mut state, answer);
    assert!(done.is_none());
    assert_eq!(state.text(), Ok("Fresh size"));
    Ok(())
  }

  #[test]
  fn switching_packages_checks_only_the_latest_selection() -> io::Result<()> {
    let first = Query::Estimate(Source::Pacman(String::from("obs-studio")));
    let last = Query::Estimate(Source::Pacman(String::from("audacity")));
    let Ok(started) = Footprint::handle(State::default(), Request::Select(Some(first)));
    let old = started
      .effect
      .ok_or_else(|| io::Error::other("Storage check did not start"))?;
    let Ok(selected) = Footprint::handle(started.state, Request::Select(Some(last)));
    assert!(selected.effect.is_none());
    let Ok(replaced) = Footprint::handle(
      selected.state,
      Request::Finished(old.ticket, Some(String::from("Outdated package size"))),
    );
    assert_eq!(replaced.state.text(), Ok("Checking package size…"));
    let current = replaced
      .effect
      .ok_or_else(|| io::Error::other("The replacement check did not start"))?;
    let Ok(finished) = Footprint::handle(
      replaced.state,
      Request::Finished(
        current.ticket,
        Some(String::from("Installed package size 25 MiB")),
      ),
    );
    assert_eq!(finished.state.text(), Ok("Installed package size 25 MiB"));
    assert!(finished.effect.is_none());
    Ok(())
  }

  #[test]
  fn installed_sizes_do_not_wait_for_an_existing_estimate() -> io::Result<()> {
    let source = Source::Pacman(String::from("audacity"));
    let request = Request::Select(Some(Query::Estimate(source.clone())));
    let Ok(estimating) = Footprint::handle(State::default(), request);
    let estimate = estimating
      .effect
      .ok_or_else(|| io::Error::other("Estimate did not start"))?;
    let Ok(measuring) = Footprint::handle(
      estimating.state,
      Request::Select(Some(Query::Installed(source))),
    );
    let installed = measuring
      .effect
      .ok_or_else(|| io::Error::other("Installed size lookup was blocked"))?;
    let Ok(finished) = Footprint::handle(
      measuring.state,
      Request::Finished(
        installed.ticket,
        Some(String::from("Installed package size 25 MiB")),
      ),
    );
    let Ok(late) = Footprint::handle(finished.state, Request::Finished(estimate.ticket, None));
    assert_eq!(late.state.text(), Ok("Installed package size 25 MiB"));
    Ok(())
  }
}
