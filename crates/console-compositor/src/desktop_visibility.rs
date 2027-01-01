//! Layer stacks on unlocked, powered outputs with no foreground windows.
//! Keep output associations and opacity here. Other users of Layers need
//! mapped surfaces even when the compositor has faded them out.

use std::collections::{BTreeMap, BTreeSet};

use crate::native::{self, Protection};
use crate::{Effect, HyprctlError, Layer, Query, Question, Workspaces, batch, socket};
use batch::Error;

#[must_use = "query the compositor when this effect runs"]
pub fn desktops<C: socket::Connection>() -> impl Effect<Vec<Vec<Layer>>, Error, C> {
  |connection: &mut C| {
    let Ok(native) = connection.native_control();
    match native {
      Some(endpoint) => console(&endpoint),
      None => {
        let at = socket::socket(socket::Socket::Requests)
          .run(connection)
          .map_err(|why| Error::Socket(socket::SocketError::Unplaced(why)))?;
        let bytes = batch::read_at(
          &at,
          &[
            Query::Locked,
            Query::Monitors,
            Query::Workspaces,
            Query::Layers,
          ],
          connection,
        )?;
        decode(&bytes)
      }
    }
  }
}

fn console(endpoint: &std::path::Path) -> Result<Vec<Vec<Layer>>, Error> {
  let error = |why| Error::Question(HyprctlError::Console(Query::Layers, why));
  let protection = native::session_protection(endpoint)
    .run(&mut native::LocalDatagrams)
    .map_err(error)?;
  match protection {
    Protection::Locked | Protection::Securing => return Ok(Vec::new()),
    Protection::Unlocked => {}
  }
  let (shell, _) = native::snapshot(endpoint).map_err(error)?;
  console_desktops(&shell).map_err(error)
}

fn console_desktops(shell: &native::Shell) -> Result<Vec<Vec<Layer>>, native::Error> {
  let locations = shell.locations()?;
  // Console reports displayed workspaces by connector and a shared layer stack.
  let mut empty = BTreeMap::new();
  for location in locations {
    let clear = empty.entry(location.connector).or_insert(true);
    *clear &= location.workspace.windows == Some(0);
  }
  match empty.values().any(|clear| *clear) {
    true => Ok(vec![shell.layers()?]),
    false => Ok(Vec::new()),
  }
}

#[derive(Clone, Copy)]
struct Locked;

impl Question for Locked {
  const ASKED: Query = Query::Locked;
  type Reply = Protection;

  fn said(value: serde_json::Value) -> Result<Protection, HyprctlError> {
    match value.get("locked").and_then(serde_json::Value::as_bool) {
      Some(true) => Ok(Protection::Locked),
      Some(false) => Ok(Protection::Unlocked),
      None => Err(HyprctlError::MissingField(Self::ASKED, "locked")),
    }
  }
}

#[derive(Clone, Copy)]
struct Displays;

#[derive(serde::Deserialize)]
struct Display {
  name: String,
  #[serde(rename = "activeWorkspace")]
  active: WorkspaceId,
  #[serde(rename = "specialWorkspace")]
  special: WorkspaceId,
  #[serde(rename = "dpmsStatus")]
  powered: bool,
  disabled: bool,
}

#[derive(serde::Deserialize)]
struct WorkspaceId {
  id: i64,
}

impl Question for Displays {
  const ASKED: Query = Query::Monitors;
  type Reply = Vec<Display>;

  fn said(value: serde_json::Value) -> Result<Self::Reply, HyprctlError> {
    serde_json::from_value(value).map_err(HyprctlError::Json)
  }
}

#[derive(Clone, Copy)]
struct Stacks;

impl Question for Stacks {
  const ASKED: Query = Query::Layers;
  type Reply = BTreeMap<String, Vec<Layer>>;

  fn said(value: serde_json::Value) -> Result<Self::Reply, HyprctlError> {
    let screens = value
      .as_object()
      .ok_or(HyprctlError::MissingField(Self::ASKED, "a screen"))?;
    let mut stacks = BTreeMap::new();
    for (name, screen) in screens {
      let levels = screen
        .get("levels")
        .and_then(serde_json::Value::as_object)
        .ok_or(HyprctlError::MissingField(Self::ASKED, "levels"))?;
      let mut layers = Vec::new();
      for level in levels.values() {
        let entries = level
          .as_array()
          .ok_or(HyprctlError::MissingField(Self::ASKED, "layers"))?;
        for entry in entries {
          let Ok(layer) = crate::parse_layer(entry);
          match (
            entry.get("alpha").and_then(serde_json::Value::as_f64),
            layer,
          ) {
            (Some(0.0), _) => {}
            (_, Some(layer)) => layers.push(layer),
            (_, None) => return Err(HyprctlError::MissingField(Self::ASKED, "namespace")),
          }
        }
      }
      stacks.insert(name.clone(), layers);
    }
    Ok(stacks)
  }
}

fn decode(bytes: &[u8]) -> Result<Vec<Vec<Layer>>, Error> {
  batch::decode(bytes, |replies| {
    let protection = batch::next(replies, Locked)?;
    let screens = batch::next(replies, Displays)?;
    let workspaces = batch::next(replies, Workspaces)?;
    let mut stacks = batch::next(replies, Stacks)?;
    match protection {
      Protection::Securing | Protection::Locked => return Ok(Vec::new()),
      Protection::Unlocked => {}
    }
    let empty: BTreeSet<_> = workspaces
      .iter()
      .flat_map(|workspace| (workspace.windows == Some(0)).then_some(workspace.id))
      .collect();
    let mut visible = Vec::new();
    for screen in screens {
      match (
        screen.powered,
        screen.disabled,
        screen.special.id,
        empty.contains(&screen.active.id),
      ) {
        (true, false, 0, true) => visible.extend(stacks.remove(&screen.name)),
        _ => {}
      }
    }
    Ok(visible)
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn console_uses_displayed_workspaces_and_excludes_parked_ones() -> Result<(), Error> {
    for (count, expected) in [(0, 1), (2, 0)] {
      let wire = serde_json::json!({
        "windows": [], "shortcuts": [], "layers": [],
        "outputs": [{"id":1, "name":"main","mode_width":800,"mode_height":600,
          "refresh_millihertz":60000,"scale_percent":100,"transform":0}],
        "workspaces": [
          {"id":1,"active":true,"output":1,"windows":count},
          {"id":2,"active":false,"output":null,"windows":0}
        ]
      });
      let shell = serde_json::from_value(wire).map_err(Error::Json)?;
      let shown = console_desktops(&shell)
        .map_err(|why| Error::Question(HyprctlError::Console(Query::Layers, why)))?;
      assert_eq!(shown.len(), expected);
    }
    Ok(())
  }

  #[test]
  fn a_second_desktop_can_be_visible_behind_a_transparent_panel() -> Result<(), Error> {
    let bytes = br#"{"locked":false}
      [{"name":"a","activeWorkspace":{"id":1},"specialWorkspace":{"id":0},"dpmsStatus":true,"disabled":false},
       {"name":"b","activeWorkspace":{"id":2},"specialWorkspace":{"id":0},"dpmsStatus":true,"disabled":false}]
      [{"id":1,"windows":1},{"id":2,"windows":0}]
      {"a":{"levels":{}},"b":{"levels":{"3":[{"namespace":"panel","alpha":0},{"namespace":"console-paper-live","alpha":1}]}}}"#;
    let visible = decode(bytes)?;
    assert!(
      matches!(visible.as_slice(), [layers] if matches!(layers.as_slice(), [only] if only.namespace == "console-paper-live"))
    );
    Ok(())
  }

  #[test]
  fn a_desktop_requires_positive_evidence_of_visibility() -> Result<(), Error> {
    for (locked, power, special, count, expected) in [
      (false, true, 0, "0", 1),
      (true, true, 0, "0", 0),
      (false, false, 0, "0", 0),
      (false, true, -98, "0", 0),
      (false, true, 0, "null", 0),
    ] {
      let reply = format!(
        r#"{{"locked":{locked}}}
        [{{"name":"a","activeWorkspace":{{"id":1}},"specialWorkspace":{{"id":{special}}},"dpmsStatus":{power},"disabled":false}}]
        [{{"id":1,"windows":{count}}}] {{"a":{{"levels":{{}}}}}}"#
      );
      assert_eq!(decode(reply.as_bytes())?.len(), expected);
    }
    assert!(decode(b"{} [] [] {}").is_err());
    Ok(())
  }
}
