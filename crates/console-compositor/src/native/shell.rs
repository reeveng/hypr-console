//! One observation of the desktop, including the mapping used by window previews.

use super::*;
use crate::{Filling, Floating, Pinned, Window, setup::WorkspaceLocation};
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Observation {
  Shell(Shell),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(unknown_lints, reason = "checked by the Explicit Rust audit")]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "transaction limits the entire reply to 256 KiB before decoding the shell snapshot"
)]
pub struct Shell {
  pub(crate) windows: Vec<ClientWindow>,
  pub(crate) focused: Option<u64>,
  workspaces: Vec<WorkspaceEntry>,
  outputs: Vec<OutputEntry>,
  layers: Vec<LayerEntry>,
  shortcuts: Vec<Shortcut>,
  keyboard: Option<(Vec<String>, u32)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(unknown_lints, reason = "checked by the Explicit Rust audit")]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "transaction limits the entire reply to 256 KiB before decoding the shell snapshot"
)]
pub(crate) struct ClientWindow {
  pub(crate) id: u64,
  pub(crate) identifier: String,
  pub(crate) app_id: String,
  pub(super) title: String,
  first_title: String,
  first_app_id: String,
  pub(super) workspace: WorkspaceKey,
  pub(super) floating: Selection,
  #[serde(default)]
  pinned: Option<Selection>,
  pub(super) output: u32,
  pub(super) pid: Option<i32>,
  pub(crate) tag: Option<String>,
  pub(super) x: i32,
  pub(super) y: i32,
  pub(super) width: i32,
  pub(super) height: i32,
}

pub(crate) fn snapshot(at: &Path) -> Result<(Shell, String), Error> {
  let (Observation::Shell(shell), text) =
    receive(&mut super::LocalDatagrams, at, Command::Shell)?;
  Ok((shell, text))
}

impl WorkspaceKey {
  fn identity(&self) -> Result<(i64, String), Never> {
    Ok(match self {
      Self::Number(number) => (i64::from(number.get()), number.to_string()),
      Self::Label(label) => {
        let hash = label.bytes().fold(0_i64, |value, byte| {
          value.wrapping_mul(257).wrapping_add(i64::from(byte))
        });
        let name = match label.strip_prefix("name:") {
          Some(stripped) => stripped,
          None => label,
        };
        (
          hash.saturating_abs().max(1).saturating_neg(),
          name.to_owned(),
        )
      }
    })
  }
}

impl WorkspaceEntry {
  fn workspace(&self) -> Result<Workspace, Never> {
    let Ok((id, named)) = self.id.identity();
    let Ok(windows) = fitted(self.windows);
    Ok(Workspace {
      id,
      named,
      windows: Some(windows),
    })
  }
}

impl Shell {
  pub(crate) fn devices(&self) -> Result<Vec<crate::Keyboard>, Error> {
    Ok(
      self
        .keyboard
        .iter()
        .map(|(layouts, index)| crate::Keyboard {
          name: "seat0".to_owned(),
          layouts: layouts.clone(),
          wearing: {
            let Ok(at) = console_core_number_conversion::index(u64::from(*index));
            layouts.get(at).cloned()
          },
          leading: crate::Leading::Yes,
        })
        .collect(),
    )
  }

  pub(crate) fn binds(&self) -> Result<Vec<crate::BoundKey>, Error> {
    Ok(
      self
        .shortcuts
        .iter()
        .map(|shortcut| crate::BoundKey {
          held: shortcut.held,
          named: format!("code:{}", shortcut.code.saturating_add(8)),
          about: shortcut.about.to_string(),
        })
        .collect(),
    )
  }

  pub(crate) fn special(&self) -> Result<Option<String>, Never> {
    let selected = self
      .outputs
      .iter()
      .find(|output| matches!(output.focused, Some(Selection::Active)))
      .and_then(|output| output.identifier);
    let output = match selected {
      Some(id) => id,
      None => return Ok(None),
    };
    Ok(self.workspaces.iter().find_map(|entry| match &entry.id {
      WorkspaceKey::Label(name) => {
        (entry.display == Some(output) && name.starts_with("special:")).then(|| name.clone())
      }
      WorkspaceKey::Number(_) => None,
    }))
  }

  pub(crate) fn active_workspace(&self) -> Result<Option<Workspace>, Error> {
    Ok(
      self
        .workspaces
        .iter()
        .find(|entry| matches!(entry.active, Selection::Active))
        .map(|entry| {
          let Ok(workspace) = entry.workspace();
          workspace
        }),
    )
  }

  pub(crate) fn workspaces(&self) -> Result<Vec<Workspace>, Error> {
    Ok(
      self
        .workspaces
        .iter()
        .map(|entry| {
          let Ok(workspace) = entry.workspace();
          workspace
        })
        .collect(),
    )
  }

  pub(crate) fn locations(&self) -> Result<Vec<WorkspaceLocation>, Error> {
    let names: HashMap<_, _> = self
      .outputs
      .iter()
      .filter_map(|entry| entry.identifier.map(|id| (id, &entry.name)))
      .collect();
    Ok(
      self
        .workspaces
        .iter()
        .filter_map(|entry| {
          let id = entry.display?;
          let name = names.get(&id)?;
          let Ok(workspace) = entry.workspace();
          Some(WorkspaceLocation {
            workspace,
            connector: name.to_string(),
            layout: Some("dwindle".to_owned()),
          })
        })
        .collect(),
    )
  }

  pub(crate) fn displays(&self) -> Result<Vec<Output>, Error> {
    let mut list = displays(&self.outputs)?;
    let mut active: HashMap<_, _> = self
      .workspaces
      .iter()
      .filter_map(|entry| {
        let Ok(workspace) = entry.workspace();
        let output = entry.display?;
        let id = i64::from(output);
        (!workspace.named.starts_with("special:") && workspace.named != "special")
          .then_some((id, workspace))
      })
      .collect();

    for output in &mut list {
      output.active = active.remove(&output.id);
    }

    Ok(list)
  }

  pub(crate) fn outputs(&self) -> Result<Vec<Monitor>, Error> {
    Ok(
      self
        .outputs
        .iter()
        .map(|output| Monitor {
          named: output.name.to_string(),
          size: Some((i64::from(output.mode_width), i64::from(output.mode_height))),
          scale: Some(f64::from(output.scale_percent) / 100.0),
          refresh: Some(f64::from(output.refresh_millihertz) / 1000.0),
          transform: Some(output.transform),
        })
        .collect(),
    )
  }

  pub(crate) fn layers(&self) -> Result<Vec<Layer>, Error> {
    Ok(
      self
        .layers
        .iter()
        .map(|layer| Layer {
          namespace: layer.namespace.to_string(),
          address: None,
          x: Some(i64::from(layer.x)),
          y: Some(i64::from(layer.y)),
          width: Some(i64::from(layer.width)),
          height: Some(i64::from(layer.height)),
        })
        .collect(),
    )
  }

  pub(crate) fn active_window(&self) -> Result<Option<Window>, Error> {
    let clients = self.clients()?;
    Ok(
      self
        .windows
        .iter()
        .zip(clients)
        .find_map(|(entry, window)| (Some(entry.id) == self.focused).then_some(window)),
    )
  }

  pub(crate) fn clients(&self) -> Result<Vec<Window>, Error> {
    let fullscreen: std::collections::HashSet<_> = self
      .workspaces
      .iter()
      .filter_map(|entry| entry.filled)
      .collect();
    Ok(
      self
        .windows
        .iter()
        .map(|entry| {
          let Ok((workspace, workspace_named)) = entry.workspace.identity();
          Window {
            address: entry.identifier.clone(),
            title: entry.title.clone(),
            first_title: entry.first_title.clone(),
            first_class: match entry.first_app_id.as_str() {
              "" => entry.app_id.clone(),
              name => name.to_owned(),
            },
            workspace,
            workspace_named,
            monitor: Some(i64::from(entry.output)),
            pid: entry.pid.map_or(0, i64::from),
            floating: match entry.floating {
              Selection::Active => Floating::Yes,
              Selection::Inactive => Floating::No,
            },
            pinned: match entry.pinned {
              Some(Selection::Active) => Pinned::Yes,
              Some(Selection::Inactive) | None => Pinned::No,
            },
            filling: match Equality::from(fullscreen.contains(&entry.id)) {
              Equality::Equal => Filling::Screen,
              Equality::Unequal => Filling::None,
            },
            at: (i64::from(entry.x), i64::from(entry.y)),
            size: (i64::from(entry.width), i64::from(entry.height)),
          }
        })
        .collect(),
    )
  }

  pub(crate) fn overview(&self) -> Result<crate::workspace_snapshot::Snapshot, Error> {
    let front = self.active_workspace()?;
    let workspaces = self.workspaces()?;
    let clients = self.clients()?;
    let monitors = self.outputs()?;
    Ok(crate::workspace_snapshot::Snapshot {
      front,
      workspaces,
      clients,
      monitors,
    })
  }
}

#[derive(Default)]
pub struct Changes {
  previous: Option<Shell>,
}

impl Changes {
  pub fn refresh(&mut self, at: &Path) -> Result<Vec<String>, Error> {
    let (fresh, _) = snapshot(at)?;
    let changes = match &self.previous {
      None => vec!["workspacev2>>".to_owned(), "activewindowv2>>".to_owned()],
      Some(previous) => previous.changes(&fresh)?,
    };
    self.previous = Some(fresh);
    Ok(changes)
  }
}

impl Shell {
  fn changes(&self, next: &Self) -> Result<Vec<String>, Error> {
    let mut changes = Vec::new();
    let clients = self.clients()?;
    let mut previous: HashMap<_, _> = clients
      .into_iter()
      .map(|window| (window.address.clone(), window))
      .collect();
    let current = next.clients()?;

    for window in current {
      let address = &window.address;

      match previous.remove(address) {
        None => changes.push(format!("openwindow>>{address}")),
        Some(old) => {
          changes.extend(
            (old.title != window.title || old.first_class != window.first_class)
              .then(|| format!("windowtitlev2>>{address}")),
          );
          changes.extend(
            (old.workspace != window.workspace || old.at != window.at || old.size != window.size)
              .then(|| format!("movewindowv2>>{address}")),
          );
          changes.extend(
            (old.floating != window.floating).then(|| format!("changefloatingmode>>{address}")),
          );
          changes.extend((old.pinned != window.pinned).then(|| format!("pin>>{address}")));
          changes.extend((old.filling != window.filling).then(|| "fullscreen>>".to_owned()));
        }
      }
    }

    changes.extend(
      previous
        .keys()
        .map(|address| format!("closewindow>>{address}")),
    );
    changes.extend((self.focused != next.focused).then(|| "activewindowv2>>".to_owned()));
    let former = self.active_workspace()?;
    let now = next.active_workspace()?;
    changes.extend((former != now).then(|| "workspacev2>>".to_owned()));
    let old: std::collections::HashSet<_> = self.layers.iter().collect();
    let new: std::collections::HashSet<_> = next.layers.iter().collect();
    changes.extend(old.difference(&new).map(|_| "closelayer>>".to_owned()));
    changes.extend(new.difference(&old).map(|_| "openlayer>>".to_owned()));
    let before = self.displays()?;
    let after = next.displays()?;
    changes.extend(
      (before
        .iter()
        .map(|display| display.focused)
        .ne(after.iter().map(|display| display.focused)))
      .then(|| "focusedmon>>".to_owned()),
    );
    let connected: std::collections::HashSet<_> =
      after.iter().map(|output| &output.connector).collect();
    let known: std::collections::HashSet<_> =
      before.iter().map(|output| &output.connector).collect();
    changes.extend(
      known
        .difference(&connected)
        .map(|_| "monitorremovedv2>>".to_owned()),
    );
    changes.extend(
      connected
        .difference(&known)
        .map(|_| "monitoraddedv2>>".to_owned()),
    );
    Ok(changes)
  }
}
