//! Translate saved session rules at the legacy file boundary.

use super::{Command, ControlWorkspace, Error, applied, exchange, result, spawn};
use crate::{DispatchResult, LaunchRules};
use console_compositor_commands::window::{Geometry, Placement};
use console_compositor_commands::workspace::AbsoluteWorkspace;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use std::path::Path;

pub(crate) fn start_with_rules(
  program: std::process::Command,
  socket: &Path,
  rules: &LaunchRules,
) -> Result<DispatchResult, Never> {
  let launched = spawn(program).and_then(|process| {
    let pid = i32::try_from(process).map_err(|_| Error::InvalidReply)?;
    let Ok(placement) = placement(rules);

    match Equality::from(placement == Placement::default()) {
      Equality::Equal => Ok(()),
      Equality::Unequal => {
        let (reply, _) = exchange(
          &mut super::LocalDatagrams,
          socket,
          Command::PlaceLaunch { pid, placement },
        )?;
        applied(reply)
      }
    }
  });

  result(launched)
}

fn pair(text: &str) -> Result<Option<(i32, i32)>, Never> {
  let (horizontal, vertical) = match text.split_once(' ') {
    Some(parts) => parts,
    None => {
      console_core_logging::warn!("ignoring window geometry with no second coordinate: {text}");

      return Ok(None);
    }
  };

  Ok(match (horizontal.parse(), vertical.parse()) {
    (Ok(x), Ok(y)) => Some((x, y)),
    (Err(fault), _) | (Ok(_), Err(fault)) => {
      console_core_logging::warn!("ignoring window geometry {text}: {fault}");

      None
    }
  })
}

fn placement(rules: &LaunchRules) -> Result<Placement, Never> {
  let mut policy = Placement::default();
  let mut position = None;
  let mut size = None;

  for (key, value) in &rules.0 {
    match (key.as_str(), value.as_deref()) {
      ("tag", Some(tag)) => policy.tag = Some(tag.trim_start_matches('+').to_owned()),
      ("workspace", Some(name)) => {
        let selector = match name.strip_suffix(" silent") {
          Some(workspace) => workspace,
          None => name,
        };
        policy.workspace = match selector.parse::<ControlWorkspace>() {
          Ok(ControlWorkspace::Absolute(id)) => Some(AbsoluteWorkspace(id)),
          Ok(ControlWorkspace::Relative(_)) => None,
          Err(fault) => {
            console_core_logging::warn!("ignoring invalid launch workspace {selector}: {fault}");

            None
          }
        };
      }
      ("monitor", Some(name)) => policy.monitor = Some(name.to_owned()),
      ("float", _) => policy.floating = Some(true),
      ("pin", _) => policy.pinned = Some(true),
      ("fullscreenstate", Some(state)) => policy.fullscreen = Some(state == "2"),
      ("fullscreen", _) => policy.fullscreen = Some(true),
      ("move", Some(at)) => {
        let Ok(parsed) = pair(at);
        position = parsed;
      }
      ("size", Some(extent)) => {
        let Ok(parsed) = pair(extent);
        size = parsed;
      }
      _ => {}
    }
  }

  policy.geometry = match (policy.floating, position, size) {
    (Some(true), Some((x, y)), Some((width @ 1.., height @ 1..))) => Some(Geometry {
      x,
      y,
      width,
      height,
    }),
    _ => None,
  };
  Ok(policy)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn saved_floating_window_retains_placement_and_tag() {
    let Ok(rules) = LaunchRules::from_legacy(
      "monitor DP-2;workspace 2 silent;float;move -10 12;size 300 200;pin",
    );
    let Ok(tagged) = rules.with_tag("second");
    let Ok(policy) = placement(&tagged);
    assert_eq!(policy.tag.as_deref(), Some("second"));
    assert_eq!(
      policy
        .workspace
        .map(|absolute| absolute.0.to_string())
        .as_deref(),
      Some("2")
    );
    assert_eq!(policy.geometry.map(|rect| rect.x), Some(-10));
    assert_eq!(policy.pinned, Some(true));
  }
}
