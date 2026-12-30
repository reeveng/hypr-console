//! One fixed-size publication per local seat. Only placement and focus cross
//! this boundary. In particular no document bytes, grants or buffers do.
use crate::{
  layout::Desk,
  seat::{Seat, User},
};
use console_core_never::Never;
use console_program_contract::{
  configuration::Error,
  services::desktop::observation::{Cursor, Desktop, Observation, Progress, Version},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
  Launcher,
  Editor,
  Reader,
  Browser,
  Calculator,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Windows {
  pub editor: Desk,
  pub reader: Desk,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outputs {
  Internal,
  PairedInternalActive,
  PairedExternalActive,
}

pub type State = Desktop<Windows, [Desk; 2], Outputs, Focus>;

pub struct Subscription {
  owner: User,
  generation: u64,
  cursor: Cursor,
}

#[derive(Default)]
pub(crate) struct Publication {
  generation: u64,
  latest: Option<Observation<State>>,
}

impl Publication {
  pub(crate) fn revoke(&mut self) -> Result<(), Never> {
    self.latest = None;
    Ok(())
  }

  fn commit(&mut self, state: State) -> Result<(), Error> {
    let version = match self.latest {
      Some(current) if current.state == state => return Ok(()),
      Some(current) => Version {
        generation: current.version.generation,
        revision: current.version.revision.checked_add(1).ok_or(Error::Full)?,
      },
      None => Version {
        generation: self.generation.checked_add(1).ok_or(Error::Full)?,
        revision: 1,
      },
    };
    self.generation = version.generation;
    self.latest = Some(Observation { version, state });
    Ok(())
  }
}

impl Seat {
  pub fn publish_desktop(
    &mut self,
    windows: Windows,
    outputs: Outputs,
    focus: Focus,
  ) -> Result<(), Error> {
    let _owner = self.home()?;
    let result = self.desktop.commit(Desktop {
      windows,
      workspaces: [Desk::First, Desk::Second],
      layers: (),
      outputs,
      focus,
    });
    if result.is_err() {
      let Ok(()) = self.desktop.revoke();
    }
    result
  }

  pub fn subscribe_desktop(&self) -> Result<Subscription, Error> {
    let owner = self.home()?;
    let current = self.desktop.latest.ok_or(Error::Unavailable)?;
    Ok(Subscription {
      owner,
      generation: current.version.generation,
      cursor: Cursor::default(),
    })
  }

  pub fn observe_desktop(
    &self,
    reader: &mut Subscription,
  ) -> Result<Option<Observation<State>>, Error> {
    let owner = self.home()?;
    let current = self.desktop.latest.ok_or(Error::Unavailable)?;
    if (owner, current.version.generation) != (reader.owner, reader.generation) {
      return Err(Error::Unavailable);
    }
    let Ok(progress) = reader.cursor.accept(current.version);
    Ok(match progress {
      Progress::Advanced => Some(current),
      Progress::Obsolete => None,
    })
  }
}
