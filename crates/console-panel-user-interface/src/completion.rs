//! Observable milestones for one panel request.
//!
//! Accepted means the host recognized the request and owns its execution.
//! Drawn means the compositor confirmed presentation of that request's frame.
//! A failed or discarded drawing never produces Drawn. Each request has its own
//! socket; an optional file belongs to its requester and records the same
//! milestones, so a check can wait without guessing from timing measurements.
//! `handoff::request` delivers them directly to a callback registered before
//! sending the request. Stand-ins can instead set CONSOLE_PANEL_COMPLETION
//! to a fresh path for this request and observe one milestone per line there.

use console_core_iteration::reject::*;
use std::io;
use std::path::{Path, PathBuf};

pub use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::{Effect, Writer, filesystem, publish};
use console_core_never::Never;
use console_core_places::Locations;

pub const ENVIRONMENT: &str = "CONSOLE_PANEL_COMPLETION";

pub const ACCEPTED: &str = "accepted";

pub const DRAWN: &str = "drawn";

pub const FAILED: &str = "failed";

pub const GONE: &str = "gone";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
  Accepted,
  Visible,
  Failed,
  Gone,
}

impl Progress {
  #[must_use]
  pub fn word(self) -> Result<&'static str, Never> {
    Ok(match self {
      Progress::Accepted => ACCEPTED,
      Progress::Visible => DRAWN,
      Progress::Failed => FAILED,
      Progress::Gone => GONE,
    })
  }

  #[must_use]
  pub fn read(word: &str) -> Result<Option<Self>, Never> {
    Ok(match word {
      ACCEPTED => Some(Progress::Accepted),
      DRAWN => Some(Progress::Visible),
      FAILED => Some(Progress::Failed),
      GONE => Some(Progress::Gone),
      _unknown => None,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_to<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let configured = places.variable(ENVIRONMENT)?;

    Ok(
      configured
        .reject(|value| value.is_empty())
        .map(PathBuf::from),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn record<Dependency: filesystem::FileSystem + Writer>(
  at: Option<&Path>,
  progress: Progress,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| {
    let destination = match at {
      Some(path) => path,
      None => return Ok(()),
    };
    let Ok(word) = progress.word();

    let mut milestones = match filesystem::read_text(destination).run(files) {
      Ok(text) => text,
      Err(fault) => match ::core::cmp::Ord::cmp(
        &::core::convert::identity(fault.kind()),
        &::core::convert::identity(io::ErrorKind::NotFound),
      ) {
        ::core::cmp::Ordering::Equal => String::new(),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    };
    milestones.push_str(word);
    milestones.push('\n');

    publish(destination, milestones.as_bytes())
      .run(files)
      .map_err(io::Error::other)
  }
}
