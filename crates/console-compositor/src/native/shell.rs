//! One observation of the desktop, including the mapping used by window previews.

use super::*;
use crate::{Filling, Floating, Pinned, Window, setup::WorkspaceLocation};
use console_core_arithmetic::{SignedValue, WithinLimitsAdd};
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
          hash
            .within_limits_absolute_value()
            .max(1)
            .within_limits_reverse_sign(),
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
          named: format!("code:{}", shortcut.code.within_limits_add(8)),
          about: shortcut.about.to_string(),
        })
        .collect(),
    )
  }

  pub(crate) fn special(&self) -> Result<Option<String>, Never> {
    let selected = self
      .outputs
      .iter()
      .find_map(|output| match output.focused {
        Some(Selection::Active) => Some(output),
        Some(Selection::Inactive) | None => None,
      })
      .and_then(|output| output.identifier);
    let output = match selected {
      Some(id) => id,
      None => return Ok(None),
    };
    Ok(self.workspaces.iter().find_map(|entry| {
      match &entry.id {
        WorkspaceKey::Label(name) => ((entry.display, name.starts_with("special:"))
          == (Some(output), true))
          .then(|| name.clone()),
        WorkspaceKey::Number(_) => None,
      }
    }))
  }

  pub(crate) fn active_workspace(&self) -> Result<Option<Workspace>, Error> {
    Ok(self.workspaces.iter().find_map(|entry| match entry.active {
      Selection::Active => {
        let Ok(workspace) = entry.workspace();
        Some(workspace)
      }
      Selection::Inactive => None,
    }))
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
      .flat_map(|entry| entry.identifier.map(|id| (id, &entry.name)))
      .collect();
    Ok(
      self
        .workspaces
        .iter()
        .flat_map(|entry| {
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
      .flat_map(|entry| {
        let Ok(workspace) = entry.workspace();
        let output = entry.display?;
        let id = i64::from(output);
        (workspace.named.split(':').next() != Some("special")).then_some((id, workspace))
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
      .flat_map(|entry| entry.filled)
      .collect();
    Ok(
      self
        .windows
        .iter()
        .map(|entry| {
          let Ok(window) = client_window(entry, &fullscreen);

          window
        })
        .collect(),
    )
  }
}

fn client_window(
  entry: &ClientWindow,
  fullscreen: &std::collections::HashSet<u64>,
) -> Result<Window, Never> {
  let Ok((workspace, workspace_named)) = entry.workspace.identity();
  let Ok(first_class) = client_class(entry);
  let Ok(floating) = client_floating(entry.floating);
  let Ok(pinned) = client_pinned(entry.pinned);
  let Ok(filling) = client_filling(fullscreen, entry.id);
  let Ok(pid) = client_pid(entry.pid);

  Ok(Window {
    address: entry.identifier.clone(),
    title: entry.title.clone(),
    first_title: entry.first_title.clone(),
    first_class,
    workspace,
    workspace_named,
    monitor: Some(i64::from(entry.output)),
    pid,
    floating,
    pinned,
    filling,
    at: (i64::from(entry.x), i64::from(entry.y)),
    size: (i64::from(entry.width), i64::from(entry.height)),
  })
}

fn client_class(entry: &ClientWindow) -> Result<String, Never> {
  Ok(match entry.first_app_id.as_str() {
    "" => entry.app_id.clone(),
    name => name.to_owned(),
  })
}

fn client_floating(floating: Selection) -> Result<Floating, Never> {
  Ok(match floating {
    Selection::Active => Floating::Yes,
    Selection::Inactive => Floating::No,
  })
}

fn client_pinned(pinned: Option<Selection>) -> Result<Pinned, Never> {
  Ok(match pinned {
    Some(Selection::Active) => Pinned::Yes,
    Some(Selection::Inactive) | None => Pinned::No,
  })
}

fn client_filling(
  fullscreen: &std::collections::HashSet<u64>,
  id: u64,
) -> Result<Filling, Never> {
  Ok(match Equality::from(fullscreen.contains(&id)) {
    Equality::Equal => Filling::Screen,
    Equality::Unequal => Filling::None,
  })
}

fn client_pid(pid: Option<i32>) -> Result<i64, Never> {
  Ok(match pid {
    Some(pid_2) => i64::from(pid_2),
    None => 0,
  })
}

impl Shell {
  pub(crate) fn overview(&self) -> Result<crate::workspace_snapshot::Snapshot, Error> {
    let front = self.active_workspace()?;
    let workspaces = self.workspaces()?;
    let clients = self.clients()?;
    let monitors = self.outputs()?;
    let focused = self
      .windows
      .iter()
      .find(|window| Some(window.id) == self.focused)
      .map(|window| window.identifier.clone());
    Ok(crate::workspace_snapshot::Snapshot {
      layers: self.layers()?,
      focused,
      front,
      workspaces,
      clients,
      monitors,
    })
  }
}

impl Shell {
  /// Only legacy listeners need Hyprland spellings. Both inputs are accepted captures.
  pub fn compatibility(&self, previous: Option<&Self>) -> Result<Vec<String>, Error> {
    match previous {
      None => Ok(vec![
        "workspacev2>>".to_owned(),
        "activewindowv2>>".to_owned(),
      ]),
      Some(previous) => previous.changes(self),
    }
  }

  fn changes(&self, next: &Self) -> Result<Vec<String>, Error> {
    let mut changes = Vec::new();
    window_list_changes(self, next, &mut changes)?;
    session_changes(self, next, &mut changes)?;

    Ok(changes)
  }
}

fn window_list_changes(
  shell: &Shell,
  next: &Shell,
  changes: &mut Vec<String>,
) -> Result<(), Error> {
  let clients = shell.clients()?;
  let mut previous: HashMap<_, _> = clients
    .into_iter()
    .map(|window| (window.address.clone(), window))
    .collect();
  let current = next.clients()?;

  for window in current {
    let Ok(()) = listed_window(changes, &mut previous, window);
  }

  changes.extend(
    previous
      .keys()
      .map(|address| format!("closewindow>>{address}")),
  );

  Ok(())
}

fn listed_window(
  changes: &mut Vec<String>,
  previous: &mut HashMap<String, Window>,
  window: Window,
) -> Result<(), Never> {
  let address = &window.address;

  match previous.remove(address) {
    None => changes.push(format!("openwindow>>{address}")),
    Some(old) => {
      let Ok(()) = changed_window(changes, &old, &window);
    }
  }

  Ok(())
}

fn changed_window(changes: &mut Vec<String>, old: &Window, window: &Window) -> Result<(), Never> {
  let address = &window.address;
  let Ok(titled) = title_changed(old, window);
  let Ok(moved) = place_changed(old, window);

  match titled {
    Equality::Unequal => changes.push(format!("windowtitlev2>>{address}")),
    Equality::Equal => {}
  }

  match moved {
    Equality::Unequal => changes.push(format!("movewindowv2>>{address}")),
    Equality::Equal => {}
  }

  changes
    .extend((old.floating != window.floating).then(|| format!("changefloatingmode>>{address}")));
  changes.extend((old.pinned != window.pinned).then(|| format!("pin>>{address}")));
  changes.extend((old.filling != window.filling).then(|| "fullscreen>>".to_owned()));

  Ok(())
}

fn title_changed(old: &Window, window: &Window) -> Result<Equality, Never> {
  Ok(Equality::from(
    (&old.title, &old.first_class) == (&window.title, &window.first_class),
  ))
}

fn place_changed(old: &Window, window: &Window) -> Result<Equality, Never> {
  Ok(Equality::from(
    (&old.workspace, &old.at, &old.size) == (&window.workspace, &window.at, &window.size),
  ))
}

fn session_changes(shell: &Shell, next: &Shell, changes: &mut Vec<String>) -> Result<(), Error> {
  changes.extend((shell.focused != next.focused).then(|| "activewindowv2>>".to_owned()));
  workspace_changes(shell, next, changes)?;
  let Ok(()) = layer_changes(shell, next, changes);
  display_changes(shell, next, changes)
}

fn workspace_changes(
  shell: &Shell,
  next: &Shell,
  changes: &mut Vec<String>,
) -> Result<(), Error> {
  let former = shell.active_workspace()?;
  let now = next.active_workspace()?;
  changes.extend((former != now).then(|| "workspacev2>>".to_owned()));

  Ok(())
}

fn layer_changes(shell: &Shell, next: &Shell, changes: &mut Vec<String>) -> Result<(), Never> {
  let old: std::collections::HashSet<_> = shell.layers.iter().collect();
  let new: std::collections::HashSet<_> = next.layers.iter().collect();
  changes.extend(old.difference(&new).map(|_| "closelayer>>".to_owned()));
  changes.extend(new.difference(&old).map(|_| "openlayer>>".to_owned()));

  Ok(())
}

fn display_changes(shell: &Shell, next: &Shell, changes: &mut Vec<String>) -> Result<(), Error> {
  let before = shell.displays()?;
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

  Ok(())
}
