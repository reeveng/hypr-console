//! Translate the workspace wire record once for all desktop subscribers.
use super::{
  Client, ConnectionService, Duration, Effect, Error, Never, Reply, Request, Snapshot, Trace,
  Watch, Workspace,
};
use console_compositor::workspace_snapshot;
use console_program_contract::services::desktop::observation::{
  Cursor, Desktop, Observation, Progress, Version,
};

pub type DesktopState = Desktop<
  Vec<console_compositor::Window>,
  Vec<console_compositor::Workspace>,
  Vec<console_compositor::Monitor>,
  Focus,
  Vec<console_compositor::Layer>,
>;

pub struct Focus {
  pub window: Option<String>,
  pub workspace: Option<console_compositor::Workspace>,
}

fn desktop(snapshot: Snapshot) -> Result<DesktopState, Never> {
  Ok(DesktopState {
    windows: snapshot.clients,
    layers: snapshot.layers,
    workspaces: snapshot.workspaces,
    outputs: snapshot.monitors,
    focus: Focus {
      window: snapshot.focused,
      workspace: snapshot.front,
    },
  })
}

pub enum DesktopUpdate {
  Stale,
  Fresh(Observation<DesktopState>),
}

impl From<Workspace> for DesktopUpdate {
  fn from(update: Workspace) -> Self {
    match update {
      Workspace::Stale => Self::Stale,
      Workspace::Fresh {
        generation,
        revision,
        snapshot,
      } => {
        let Ok(state) = desktop(snapshot);
        Self::Fresh(Observation {
          version: Version {
            generation,
            revision,
          },
          state,
        })
      }
    }
  }
}

impl Workspace {
  pub(super) fn accepted(self, cursor: &mut Cursor) -> Result<Self, Error> {
    if let Self::Fresh {
      generation,
      revision,
      ..
    } = &self
    {
      let Ok(progress) = cursor.accept(Version {
        generation: *generation,
        revision: *revision,
      });
      if matches!(progress, Progress::Obsolete) {
        return Err(Error::InvalidReply);
      }
    }
    Ok(self)
  }
}

/// A short-lived reader gets the current revision even if the desktop has
/// been idle. Its handshake has the same validation as the long-lived feed.
#[must_use = "run on the session's event relay"]
pub fn current_desktop<C: ConnectionService>(
  timeout: Duration,
) -> impl Effect<DesktopUpdate, Error, C> {
  move |relay: &mut C| {
    let mut client = Client::session(Trace::Disabled).run(relay)?;
    match Client::call(Request::WatchWorkspace, timeout).run(&mut client)? {
      Reply::Workspace(update) => update
        .accepted(&mut Cursor::default())
        .map(DesktopUpdate::from),
      Reply::Failure(fault) => Err(Error::Remote(fault)),
      Reply::Pong => Err(Error::InvalidReply),
    }
  }
}

impl Watch {
  pub fn take_desktop(&self) -> Result<Option<DesktopUpdate>, Never> {
    let Ok(update) = self.take();
    Ok(update.map(DesktopUpdate::from))
  }
}

#[must_use = "run only when the relay has no usable observation"]
pub fn recover_desktop<C: console_compositor::socket::Connection>()
-> impl Effect<DesktopState, workspace_snapshot::Error, C> {
  |connection: &mut C| {
    let snapshot = workspace_snapshot::recover().run(connection)?;
    let Ok(state) = desktop(snapshot);
    Ok(state)
  }
}
