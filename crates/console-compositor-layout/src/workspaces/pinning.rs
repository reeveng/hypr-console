//! A pin belongs to a floating placement. Moving it explicitly, tiling it,
//! or removing it drops that placement. Switching regular workspaces keeps
//! pins on their output, including when two outputs exchange workspaces.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pinning {
  Free,
  Pinned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PinError {
  UnknownWindow,
  RequiresRegularFloatingWindow,
}

impl Workspaces {
  pub fn pinning(&self, window: u64) -> Result<Pinning, Never> {
    let entry = self
      .membership
      .get(&window)
      .and_then(|workspace| self.groups.get(workspace))
      .and_then(|group| group.floating.iter().find(|item| item.window == window));

    Ok(entry.map_or(Pinning::Free, |item| item.pinning))
  }

  pub fn toggle_pin(&mut self, window: u64) -> Result<(), PinError> {
    let workspace = self
      .membership
      .get(&window)
      .ok_or(PinError::UnknownWindow)?;

    match workspace {
      WorkspaceId::Special(_) => return Err(PinError::RequiresRegularFloatingWindow),
      WorkspaceId::Number(_) | WorkspaceId::Named(_) => {}
    }

    let group = self
      .groups
      .get_mut(workspace)
      .ok_or(PinError::UnknownWindow)?;
    let entry = group
      .floating
      .iter_mut()
      .find(|item| item.window == window)
      .ok_or(PinError::RequiresRegularFloatingWindow)?;
    Self::toggle_pin_pinning(entry)
  }

  fn toggle_pin_pinning(entry: &mut FloatingWindow) -> Result<(), PinError> {
    entry.pinning = match entry.pinning {
      Pinning::Free => Pinning::Pinned,
      Pinning::Pinned => Pinning::Free,
    };

    Ok(())
  }

  pub(super) fn take_pins(
    groups: &mut BTreeMap<WorkspaceId, Group>,
    source: &WorkspaceId,
  ) -> Result<Vec<FloatingWindow>, Never> {
    let group = match groups.get_mut(source) {
      Some(source_group) => source_group,
      None => return Ok(Vec::new()),
    };

    let pins: Vec<_> = group
      .floating
      .extract_if(.., |entry| entry.pinning == Pinning::Pinned)
      .collect();

    for entry in &pins {
      let Ok(_previous_mode) = group.forget_focus(entry.window);
    }

    Ok(pins)
  }

  pub(super) fn place_pins(
    groups: &mut BTreeMap<WorkspaceId, Group>,
    membership: &mut BTreeMap<u64, WorkspaceId>,
    destination: &WorkspaceId,
    pins: Vec<FloatingWindow>,
  ) -> Result<(), Never> {
    let Ok(group) = open_group(groups, destination.clone());

    for entry in pins {
      let _previous = membership.insert(entry.window, destination.clone());
      group.floating.push(entry);
    }

    Ok(())
  }
}
