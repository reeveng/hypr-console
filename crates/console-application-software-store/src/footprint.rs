//! Reads sizes for the selected package with one worker and one current selection.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_operation_slots::{InsertError, OperationSlot};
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
      system::LocalPacman::run(system::applications::installed_size(package))?
    }
    Source::Flatpak(reference) => {
      console_package_manager::flatpak::LocalPrograms::run(reference.installed_size())?
    }
    Source::Mise {
      tool,
      version: Some(version),
    } => {
      let count = tools::LocalTools::run(tools::applications::installed_size(
        tool,
        tools::applications::Version(version),
      ))?;
      let Ok(size) = formatted(count);
      size
    }
    Source::Nix(_) | Source::Mise { version: None, .. } => return Ok(None),
  };
  Ok(Some(format!("Installed package size  {size}")))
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

pub struct State {
  display: Display,
  estimate: OperationSlot<Query>,
  installed: OperationSlot<Query>,
}

impl Default for State {
  fn default() -> Self {
    let Ok(estimate) = OperationSlot::vacant((), 0);
    let Ok(installed) = OperationSlot::vacant((), 0);

    Self {
      display: Display::Closed,
      estimate,
      installed,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lookup {
  Estimate,
  Installed,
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

    match Equality::from(current == selection.as_ref()) {
      Equality::Equal => {}
      Equality::Unequal => {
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
    let worker = match lookup {
      Lookup::Estimate => &mut self.estimate,
      Lookup::Installed => &mut self.installed,
    };
    let generation = match worker.insert_with(|_generation| query.clone()) {
      Ok(generation) => generation,
      Err(InsertError::Occupied) => return Ok(None),
      Err(InsertError::Exhausted) => {
        let Ok(unavailable) = query.unavailable();
        self.display = Display::Ready(query.clone(), unavailable.to_owned());

        return Ok(None);
      }
    };

    Ok(Some(Read {
      ticket: Ticket { lookup, generation },
      query: query.clone(),
    }))
  }

  fn finished(&mut self, ticket: Ticket, outcome: Option<String>) -> Result<(), Never> {
    let Ok(finished) = self.finished_worker(ticket);
    let completed = match finished {
      Some(query) => query,
      None => return Ok(()),
    };

    match &self.display {
      Display::Looking(wanted) => match Equality::from(*wanted == completed) {
        Equality::Equal => {
          let text = match outcome {
            Some(text) => text,
            None => {
              let Ok(unavailable) = completed.unavailable();
              unavailable.to_owned()
            }
          };
          self.display = Display::Ready(completed, text);
        }
        Equality::Unequal => {}
      },
      Display::Closed | Display::Ready(_, _) => {}
    }

    Ok(())
  }

  fn finished_worker(&mut self, ticket: Ticket) -> Result<Option<Query>, Never> {
    let worker = match ticket.lookup {
      Lookup::Estimate => &mut self.estimate,
      Lookup::Installed => &mut self.installed,
    };
    let Ok(finished) = worker.remove(ticket.generation, ());
    Ok(finished)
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
