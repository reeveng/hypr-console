//! Reads sizes for the selected package with one worker and one current selection.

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
    Source::Nix(installable) => {
      let estimate = user::LocalNix::run(installable.estimate())?;
      Ok(match estimate {
        user::Estimate::Present => Some(String::from("Estimated extra disk space  0 B")),
        user::Estimate::Fetch { download, unpacked } => Some(format!(
          "Estimated extra disk space  {unpacked}   ·   Download  {download}"
        )),
        user::Estimate::RequiresBuild => Some(String::from(
          "Install size estimate unavailable · Requires a build",
        )),
        user::Estimate::Unavailable => None,
      })
    }
    Source::Pacman(package) => {
      let sizes = system::LocalPacman::run(system::applications::estimate(package))?;
      let Ok(text) = package_estimate(&sizes.installed, sizes.download.as_deref());
      Ok(Some(text))
    }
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
    Some(size) => format!("Estimated package size  {installed}   ·   Download  {size}"),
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
  let whole = bytes.saturating_div(scale);
  let remainder = bytes.saturating_sub(whole.saturating_mul(scale));
  let tenth = remainder.saturating_mul(10).saturating_div(scale);
  Ok(format!("{whole}.{tenth} {unit}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);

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
  estimate: Option<Read>,
  installed: Option<Read>,
  serial: u64,
}

#[derive(Clone, Copy)]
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
    let current = match &self.display {
      Display::Closed => None,
      Display::Looking(query) | Display::Ready(query, _) => Some(query),
    };

    match (current == selection.as_ref()).then_some(()) {
      Some(()) => {}
      None => {
        self.display = match selection {
          Some(query) => Display::Looking(query),
          None => Display::Closed,
        }
      }
    }

    Ok(())
  }

  fn next(&mut self) -> Result<Option<Read>, Never> {
    let query = match &self.display {
      Display::Looking(query) => query,
      Display::Closed | Display::Ready(_, _) => return Ok(None),
    };
    let Ok(kind) = query.kind();
    let worker = match kind {
      Lookup::Estimate => &mut self.estimate,
      Lookup::Installed => &mut self.installed,
    };

    match worker {
      Some(_) => return Ok(None),
      None => {}
    }

    self.serial = self.serial.wrapping_add(1);
    let read = Read {
      ticket: Ticket(self.serial),
      query: query.clone(),
    };
    *worker = Some(read.clone());
    Ok(Some(read))
  }

  fn finished(&mut self, ticket: Ticket, outcome: Option<String>) -> Result<(), Never> {
    let estimate = self.estimate.as_ref().map(|read| read.ticket);
    let installed = self.installed.as_ref().map(|read| read.ticket);
    let finished = match (estimate == Some(ticket), installed == Some(ticket)) {
      (true, _) => self.estimate.take(),
      (false, true) => self.installed.take(),
      (false, false) => None,
    };
    let active = match finished {
      Some(read) => read,
      None => return Ok(()),
    };

    match &self.display {
      Display::Looking(wanted) => match (*wanted == active.query).then_some(()) {
        Some(()) => {
          let text = match outcome {
            Some(text) => text,
            None => {
              let Ok(unavailable) = active.query.unavailable();
              unavailable.to_owned()
            }
          };
          self.display = Display::Ready(active.query, text);
        }
        None => {}
      },
      Display::Closed | Display::Ready(_, _) => {}
    }

    Ok(())
  }
}

#[derive(Clone)]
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
