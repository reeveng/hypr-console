//! Workspace membership, focus history, and per-workspace fullscreen state.
//! Window IDs and the output rectangle are supplied by the compositor.
//! Moving a visible workspace to another output exchanges the two views.

use crate::workspace::Beside;
use crate::{BranchChange, LayoutError, Tile, Workspace};
use alloc::{
  collections::{BTreeMap, btree_map::Entry},
  vec::Vec,
};
use console_compositor_core::WindowMode;
use console_compositor_core::output::OutputId;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use core::cmp::Ordering;

mod identity;
mod pinning;
pub use identity::{
  InvalidWorkspaceName, SpecialWorkspace, WorkspaceId, WorkspaceName, WorkspaceOffsetError,
};
pub use pinning::{PinError, Pinning};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Visit {
  Stay,
  Switch,
}

#[derive(Clone, Copy)]
pub enum Direction {
  Left,
  Right,
  Up,
  Down,
}

#[derive(Clone, Copy)]
pub enum Neighbors {
  Adjacent,
  Directional,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Preference {
  Aligned,
  Offset,
}

#[derive(Clone, Copy)]
pub enum WindowPlacement {
  Tiled,
  Floating(Rectangle<i32>),
}

pub enum Request {
  ToOutput {
    workspace: WorkspaceId,
    output: OutputId,
  },
  ToRoot(u64),
  Beside {
    window: u64,
    anchor: u64,
    side: Direction,
  },
  SelectOutput(OutputId),
  Add {
    window: u64,
    mode: WindowMode,
  },
  AddFloating {
    window: u64,
    mode: WindowMode,
    workspace: WorkspaceId,
    area: Rectangle<i32>,
  },
  Remove {
    window: u64,
  },
  Switch {
    workspace: WorkspaceId,
  },
  Previous,
  ToggleSpecial(SpecialWorkspace),
  Move {
    window: u64,
    workspace: WorkspaceId,
    visit: Visit,
  },
  Focus {
    window: u64,
    visit: Visit,
  },
  SetMode {
    window: u64,
    mode: WindowMode,
  },
  SetPlacement {
    window: u64,
    placement: WindowPlacement,
  },
  Swap {
    first: u64,
    second: u64,
  },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
  Unchanged,
  Focus,
  Arrange,
  Visibility { moved: Option<u64> },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejected {
  UnknownOutput,
  UnknownWindow,
  HiddenWindow,
  FloatingWindow,
}

#[derive(Debug, Eq, PartialEq)]
pub enum AttachError {
  OutputExists,
  WorkspaceVisible,
  SpecialWorkspace,
  NoWorkspace,
}

#[derive(Clone, Copy)]
pub struct OutputAreas {
  pub work: Rectangle<f64>,
  pub full: Rectangle<f64>,
}

pub struct Placement {
  pub window: u64,
  pub area: Rectangle<f64>,
  pub mode: WindowMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
  Hidden,
  BehindSpecial,
  Interactive,
}

struct Group {
  tree: Workspace,
  floating: Vec<FloatingWindow>,
  focus_history: Vec<u64>,
  fullscreen: Option<u64>,
}

struct FloatingWindow {
  pinning: Pinning,
  window: u64,
  area: Rectangle<i32>,
}

#[derive(Clone, Copy)]
enum Coverage {
  Visible,
  Covered,
}

enum WorkspaceOccupancy {
  Empty,
  Occupied,
}

impl From<bool> for WorkspaceOccupancy {
  fn from(occupied: bool) -> Self {
    match occupied {
      true => Self::Occupied,
      false => Self::Empty,
    }
  }
}

impl Group {
  fn empty() -> Result<Self, Never> {
    let Ok(tree) = Workspace::empty();

    Ok(Self {
      tree,
      floating: Vec::new(),
      focus_history: Vec::new(),
      fullscreen: None,
    })
  }

  fn insert(&mut self, window: u64, placement: WindowPlacement) -> Result<(), Never> {
    match placement {
      WindowPlacement::Tiled => self.tree.insert(window, self.focus_history.last().copied()),
      WindowPlacement::Floating(area) => {
        self.floating.push(FloatingWindow {
          window,
          area,
          pinning: Pinning::Free,
        });
        Ok(())
      }
    }
  }

  fn take_placement(&mut self, window: u64) -> Result<WindowPlacement, Never> {
    let floating = self
      .floating
      .extract_if(.., |entry| entry.window == window)
      .next();
    Ok(match floating {
      Some(entry) => WindowPlacement::Floating(entry.area),
      None => {
        let Ok(()) = self.tree.remove(window);
        WindowPlacement::Tiled
      }
    })
  }

  fn set_placement(&mut self, window: u64, placement: WindowPlacement) -> Result<(), Never> {
    match placement {
      WindowPlacement::Tiled => self.set_tiled(window),
      WindowPlacement::Floating(area) => {
        match self
          .floating
          .iter_mut()
          .find(|entry| entry.window == window)
        {
          Some(entry) => entry.area = area,
          None => {
            let Ok(()) = self.tree.remove(window);
            self.floating.push(FloatingWindow {
              window,
              area,
              pinning: Pinning::Free,
            });
          }
        }

        Ok(())
      }
    }
  }

  fn set_tiled(&mut self, window: u64) -> Result<(), Never> {
    let floating = self
      .floating
      .extract_if(.., |entry| entry.window == window)
      .next();

    match floating {
      Some(entry) => self.insert(entry.window, WindowPlacement::Tiled),
      None => Ok(()),
    }
  }

  fn remove(&mut self, window: u64) -> Result<(WindowMode, WindowPlacement), Never> {
    let Ok(placement) = self.take_placement(window);
    let Ok(mode) = self.forget_focus(window);

    Ok((mode, placement))
  }

  fn forget_focus(&mut self, window: u64) -> Result<WindowMode, Never> {
    self.focus_history.retain(|id| *id != window);

    let mode = match self.fullscreen {
      Some(id) => match id.cmp(&window) {
        Ordering::Equal => {
          self.fullscreen = None;
          WindowMode::Fullscreen
        }
        Ordering::Less | Ordering::Greater => WindowMode::Tiled,
      },
      None => WindowMode::Tiled,
    };

    Ok(mode)
  }

  fn remember(&mut self, window: u64) -> Result<(), Never> {
    let order = self.focus_history.last().cmp(&Some(&window));

    match order {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        self.focus_history.retain(|id| *id != window);
        self.focus_history.push(window);
      }
    };

    self.raise_floating(window)
  }

  fn raise_floating(&mut self, window: u64) -> Result<(), Never> {
    let order = match self.floating.last() {
      Some(top) => top.window.cmp(&window),
      None => return Ok(()),
    };

    match order {
      Ordering::Equal => return Ok(()),
      Ordering::Less | Ordering::Greater => {}
    }

    let entry = self
      .floating
      .extract_if(.., |entry| entry.window == window)
      .next();
    self.floating.extend(entry);
    Ok(())
  }

  fn coverage(&self, window: u64) -> Result<Coverage, Never> {
    Ok(match self.fullscreen {
      Some(id) => match id.cmp(&window) {
        Ordering::Equal => Coverage::Visible,
        Ordering::Less | Ordering::Greater => Coverage::Covered,
      },
      None => Coverage::Visible,
    })
  }
}

pub struct OutputView {
  active: WorkspaceId,
  previous: Option<WorkspaceId>,
  special: Option<WorkspaceId>,
}

impl OutputView {
  pub const fn active(&self) -> Result<&WorkspaceId, Never> {
    Ok(&self.active)
  }

  pub const fn special(&self) -> Result<Option<&WorkspaceId>, Never> {
    Ok(self.special.as_ref())
  }

  fn foreground(&self) -> Result<&WorkspaceId, Never> {
    Ok(match &self.special {
      Some(special) => special,
      None => &self.active,
    })
  }
}

#[derive(Clone, Copy)]
enum OutputSelection {
  Connected(OutputId),
  Parked(OutputId),
}

pub struct Workspaces {
  current: OutputView,
  selection: OutputSelection,
  other_outputs: BTreeMap<OutputId, OutputView>,
  disconnected: BTreeMap<OutputId, OutputView>,
  groups: BTreeMap<WorkspaceId, Group>,
  membership: BTreeMap<u64, WorkspaceId>,
}

impl Workspaces {
  pub fn new() -> Result<Self, Never> {
    let Ok(group) = Group::empty();

    Ok(Self {
      current: OutputView {
        active: WorkspaceId::FIRST,
        previous: None,
        special: None,
      },
      selection: OutputSelection::Connected(OutputId::PRIMARY),
      other_outputs: BTreeMap::new(),
      disconnected: BTreeMap::new(),
      groups: BTreeMap::from([(WorkspaceId::FIRST, group)]),
      membership: BTreeMap::new(),
    })
  }

  pub const fn active(&self) -> Result<&WorkspaceId, Never> {
    Ok(&self.current.active)
  }

  pub const fn selected_output(&self) -> Result<Option<OutputId>, Never> {
    Ok(match self.selection {
      OutputSelection::Connected(id) => Some(id),
      OutputSelection::Parked(_) => None,
    })
  }

  pub fn output_view(&self, id: OutputId) -> Result<Option<&OutputView>, Never> {
    let Ok(selected) = self.selected_output();
    Ok(match Some(id).cmp(&selected) {
      Ordering::Equal => Some(&self.current),
      Ordering::Less | Ordering::Greater => self.other_outputs.get(&id),
    })
  }

  pub fn workspace_output(&self, workspace: &WorkspaceId) -> Result<Option<OutputId>, Never> {
    let Ok(selected) = self.selected_output();
    let current = selected.into_iter().map(|id| (id, &self.current));
    let others = self.other_outputs.iter().map(|(&id, view)| (id, view));

    Ok(current.chain(others).find_map(|(id, view)| {
      ([Some(&view.active), view.special.as_ref()].contains(&Some(workspace))).then_some(id)
    }))
  }

  pub fn attach_output(
    &mut self,
    id: OutputId,
    workspace: WorkspaceId,
  ) -> Result<(), AttachError> {
    let Ok(bound) = self.output_view(id);
    let Ok(visible) = self.workspace_output(&workspace);

    match (bound, visible, &workspace) {
      (Some(_), _, _) => return Err(AttachError::OutputExists),
      (None, Some(_), _) => return Err(AttachError::WorkspaceVisible),
      (None, None, WorkspaceId::Special(_)) => return Err(AttachError::SpecialWorkspace),
      (None, None, WorkspaceId::Named(_) | WorkspaceId::Number(_)) => {}
    }

    let Ok(_group) = open_group(&mut self.groups, workspace.clone());
    let view = OutputView {
      active: workspace,
      previous: None,
      special: None,
    };
    let _saved = self.disconnected.remove(&id);

    self.attach_output_with_view(id, view)
  }

  fn attach_output_with_view(
    &mut self,
    id: OutputId,
    view: OutputView,
  ) -> Result<(), AttachError> {
    match self.selection {
      OutputSelection::Connected(_) => {
        let _previous = self.other_outputs.insert(id, view);
      }
      OutputSelection::Parked(_) => {
        self.selection = OutputSelection::Connected(id);
        self.current = view;
      }
    }

    Ok(())
  }

  pub fn connect_output(&mut self, id: OutputId) -> Result<(), AttachError> {
    let Ok(bound) = self.output_view(id);
    bound
      .is_none()
      .then_some(())
      .ok_or(AttachError::OutputExists)?;

    let previous = self.disconnected.remove(&id);

    match self.selection {
      OutputSelection::Parked(parked) => {
        let restore = previous.reject(|view| view.active == self.current.active);

        match restore {
          Some(view) => {
            let old = core::mem::replace(&mut self.current, view);
            let _stored = self.disconnected.insert(parked, old);
            let Ok(_group) = open_group(&mut self.groups, self.current.active.clone());
            self.current.special = self
              .current
              .special
              .take()
              .reject(|workspace| !self.groups.contains_key(workspace));
          }
          None => {}
        }

        self.selection = OutputSelection::Connected(id);
        return Ok(());
      }
      OutputSelection::Connected(_) => {}
    }

    let restore = previous.reject(|view| {
      let Ok(owner) = self.workspace_output(&view.active);
      owner.is_some()
    });

    self.connect_output_with_restore(id, restore)
  }

  fn connect_output_with_restore(
    &mut self,
    id: OutputId,
    restore: Option<OutputView>,
  ) -> Result<(), AttachError> {
    match restore {
      Some(mut view) => {
        let Ok(_group) = open_group(&mut self.groups, view.active.clone());
        view.special = view.special.reject(|workspace| {
          let Ok(owner) = self.workspace_output(workspace);

          match owner {
            Some(_output) => true,
            None => !self.groups.contains_key(workspace),
          }
        });
        let _stored = self.other_outputs.insert(id, view);
        return Ok(());
      }
      None => {}
    }

    let available = (1..=u32::MAX).find_map(|number| {
      let Ok(workspace) = WorkspaceId::numbered(number);
      workspace.reject(|candidate| self.groups.contains_key(candidate))
    });
    let workspace = available.ok_or(AttachError::NoWorkspace)?;

    self.attach_output(id, workspace)
  }

  pub fn disconnect_output(&mut self, id: OutputId) -> Result<(), Rejected> {
    let Ok(selected) = self.selected_output();
    let removed = match selected.cmp(&Some(id)) {
      Ordering::Equal => match self.other_outputs.pop_first() {
        Some((next_output, next)) => {
          self.selection = OutputSelection::Connected(next_output);
          core::mem::replace(&mut self.current, next)
        }
        None => {
          self.selection = OutputSelection::Parked(id);
          return Ok(());
        }
      },
      Ordering::Less | Ordering::Greater => self
        .other_outputs
        .remove(&id)
        .ok_or(Rejected::UnknownOutput)?,
    };
    let _previous = self.disconnected.insert(id, removed);

    Ok(())
  }

  pub fn visible_special(&self) -> Result<Option<&WorkspaceId>, Never> {
    Ok(self.current.special.as_ref())
  }

  pub fn foreground(&self) -> Result<&WorkspaceId, Never> {
    self.current.foreground()
  }

  pub fn workspace_of(&self, window: u64) -> Result<Option<&WorkspaceId>, Never> {
    Ok(self.membership.get(&window))
  }

  pub fn workspace_visibility(&self, window: u64) -> Result<Visibility, Never> {
    let Ok(workspace) = self.workspace_of(window);
    let view = workspace.and_then(|id| {
      let Ok(owner) = self.workspace_output(id);
      let output = owner?;
      let Ok(view) = self.output_view(output);

      view
    });

    Ok(match view {
      Some(output) => match (
        output.special.as_ref(),
        workspace.cmp(&Some(&output.active)),
      ) {
        (Some(_), Ordering::Equal) => Visibility::BehindSpecial,
        _ => Visibility::Interactive,
      },
      None => Visibility::Hidden,
    })
  }

  pub fn fullscreen(&self, workspace: &WorkspaceId) -> Result<Option<u64>, Never> {
    Ok(
      self
        .groups
        .get(workspace)
        .and_then(|group| group.fullscreen),
    )
  }

  pub fn floating(&self, window: u64) -> Result<Option<Rectangle<i32>>, Never> {
    let Ok(workspace) = self.workspace_of(window);
    let group = workspace.and_then(|id| self.groups.get(id));

    Ok(group.and_then(|group_2| {
      group_2
        .floating
        .iter()
        .find(|entry| entry.window == window)
        .map(|entry| entry.area)
    }))
  }

  pub fn floating_stack(
    &self,
    workspace: &WorkspaceId,
  ) -> Result<impl Iterator<Item = u64> + '_, Never> {
    Ok(
      self
        .groups
        .get(workspace)
        .into_iter()
        .flat_map(|group| group.floating.iter().map(|entry| entry.window)),
    )
  }

  pub fn focused(
    &self,
    workspace: &WorkspaceId,
  ) -> Result<impl Iterator<Item = u64> + '_, Never> {
    Ok(
      self
        .groups
        .get(workspace)
        .into_iter()
        .flat_map(|group| group.focus_history.iter().rev().copied()),
    )
  }

  pub fn ids(&self) -> Result<impl Iterator<Item = &WorkspaceId> + '_, Never> {
    Ok(self.groups.keys())
  }

  pub fn preselect(&mut self, direction: Option<Direction>) -> Result<(), Never> {
    let Ok(foreground) = self.foreground();
    let workspace = foreground.clone();
    let Ok(group) = open_group(&mut self.groups, workspace);

    group.tree.preselect(direction)
  }

  pub fn request(&mut self, request: Request) -> Result<Effect, Rejected> {
    match request {
      Request::ToOutput { workspace, output } => self.move_to_output(workspace, output),
      Request::ToRoot(window) => self.request_for_to_root(window),
      Request::Beside {
        window,
        anchor,
        side,
      } => {
        let workspace = self
          .membership
          .get(&anchor)
          .cloned()
          .ok_or(Rejected::UnknownWindow)?;

        match window.cmp(&anchor) {
          Ordering::Equal => return Ok(Effect::Unchanged),
          Ordering::Less | Ordering::Greater => {}
        }

        let Ok(floating) = self.floating(anchor);
        let placement = floating.map_or(WindowPlacement::Tiled, WindowPlacement::Floating);

        self.request_for_beside(window, &workspace, placement)?;
        let group = self
          .groups
          .get_mut(&workspace)
          .ok_or(Rejected::UnknownWindow)?;
        let Ok(()) = group.set_placement(window, WindowPlacement::Tiled);
        let Ok(()) = group.tree.beside(Beside {
          window,
          anchor,
          side,
        });
        let Ok(()) = group.remember(window);
        Ok(Effect::Visibility {
          moved: Some(window),
        })
      }
      Request::SelectOutput(id) => self.select_output(id),
      Request::Add { window, mode } => {
        let Ok(current) = self.foreground();
        self.request_for_add(window, mode, current.clone(), WindowPlacement::Tiled)
      }
      Request::AddFloating {
        window,
        mode,
        workspace,
        area,
      } => self.request_for_add(window, mode, workspace, WindowPlacement::Floating(area)),
      Request::Remove { window } => self.request_for_remove(window),
      Request::Switch { workspace } => {
        let Ok(effect) = self.show(workspace);
        Ok(effect)
      }
      Request::Previous => self.request_effect(),
      Request::ToggleSpecial(special) => {
        let Ok(effect) = self.toggle_special(special);
        Ok(effect)
      }
      Request::Move {
        window,
        workspace,
        visit,
      } => self.move_window(window, workspace, visit),
      Request::Focus { window, visit } => self.focus_window(window, visit),
      Request::SetMode { window, mode } => self.set_mode(window, mode),
      Request::SetPlacement { window, placement } => {
        self.request_for_set_placement(window, placement)
      }
      Request::Swap { first, second } => self.swap([first, second]),
    }
  }

  fn request_effect(&mut self) -> Result<Effect, Rejected> {
    match self.current.previous.clone() {
      Some(workspace) => {
        let Ok(effect) = self.switch(workspace);
        Ok(effect)
      }
      None => Ok(Effect::Unchanged),
    }
  }

  fn request_for_to_root(&mut self, window: u64) -> Result<Effect, Rejected> {
    let workspace = self
      .membership
      .get(&window)
      .ok_or(Rejected::UnknownWindow)?;
    let group = self
      .groups
      .get_mut(workspace)
      .ok_or(Rejected::UnknownWindow)?;
    let Ok(()) = group.set_placement(window, WindowPlacement::Tiled);
    let Ok(()) = group.tree.raise_to_root(window);
    Ok(Effect::Arrange)
  }

  fn request_for_beside(
    &mut self,
    window: u64,
    workspace: &WorkspaceId,
    placement: WindowPlacement,
  ) -> Result<(), Rejected> {
    match placement {
      WindowPlacement::Floating(_) => return Err(Rejected::FloatingWindow),
      WindowPlacement::Tiled => {}
    }

    let _moved = self.move_window(window, workspace.clone(), Visit::Stay)?;
    Ok(())
  }

  fn request_for_add(
    &mut self,
    window: u64,
    mode: WindowMode,
    workspace: WorkspaceId,
    placement: WindowPlacement,
  ) -> Result<Effect, Rejected> {
    let entry = match self.membership.entry(window) {
      Entry::Occupied(_existing) => return Ok(Effect::Unchanged),
      Entry::Vacant(entry) => entry,
    };
    let Ok(group) = open_group(&mut self.groups, workspace.clone());
    let Ok(()) = group.insert(window, placement);
    let _inserted = entry.insert(workspace);

    match mode {
      WindowMode::Fullscreen => group.fullscreen = Some(window),
      WindowMode::Tiled => {}
    };

    Ok(Effect::Arrange)
  }

  fn request_for_remove(&mut self, window: u64) -> Result<Effect, Rejected> {
    let workspace = match self.membership.remove(&window) {
      Some(workspace) => workspace,
      None => return Ok(Effect::Unchanged),
    };

    match self.groups.get_mut(&workspace) {
      Some(group) => {
        let Ok(_mode) = group.remove(window);
      }
      None => {}
    };

    let Ok(()) = self.prune(&workspace);
    Ok(Effect::Arrange)
  }

  fn request_for_set_placement(
    &mut self,
    window: u64,
    placement: WindowPlacement,
  ) -> Result<Effect, Rejected> {
    let workspace = self
      .membership
      .get(&window)
      .ok_or(Rejected::UnknownWindow)?;
    let group = self
      .groups
      .get_mut(workspace)
      .ok_or(Rejected::UnknownWindow)?;
    let Ok(()) = group.set_placement(window, placement);

    Ok(Effect::Arrange)
  }

  fn set_mode(&mut self, window: u64, mode: WindowMode) -> Result<Effect, Rejected> {
    let workspace_id = self
      .membership
      .get(&window)
      .ok_or(Rejected::UnknownWindow)?;
    let group = self
      .groups
      .get_mut(workspace_id)
      .ok_or(Rejected::UnknownWindow)?;
    let next = match mode {
      WindowMode::Fullscreen => Some(window),
      WindowMode::Tiled => group.fullscreen.reject(|id| *id == window),
    };

    Self::set_group(window, mode, group, next)
  }

  fn set_group(
    window: u64,
    mode: WindowMode,
    group: &mut Group,
    next: Option<u64>,
  ) -> Result<Effect, Rejected> {
    match group.fullscreen.cmp(&next) {
      Ordering::Equal => return Ok(Effect::Unchanged),
      Ordering::Less | Ordering::Greater => group.fullscreen = next,
    };

    match mode {
      WindowMode::Fullscreen => {
        let Ok(()) = group.remember(window);
      }
      WindowMode::Tiled => {}
    };

    Ok(Effect::Arrange)
  }

  fn swap(&mut self, windows: [u64; 2]) -> Result<Effect, Rejected> {
    let workspace_id = self.swap_workspace_id(windows)?;

    let group = self
      .groups
      .get_mut(&workspace_id)
      .ok_or(Rejected::UnknownWindow)?;
    let Ok(()) = group.tree.swap(windows);

    Ok(Effect::Arrange)
  }

  fn swap_workspace_id(&mut self, windows: [u64; 2]) -> Result<WorkspaceId, Rejected> {
    let Ok(foreground) = self.foreground();
    let workspace_id = foreground.clone();

    for window in windows {
      let Ok(workspace) = self.workspace_of(window);

      match workspace.cmp(&Some(&workspace_id)) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => return Err(Rejected::HiddenWindow),
      };

      let Ok(floating) = self.floating(window);

      match floating.map_or(WindowPlacement::Tiled, WindowPlacement::Floating) {
        WindowPlacement::Floating(_) => return Err(Rejected::FloatingWindow),
        WindowPlacement::Tiled => {}
      }
    }

    Ok(workspace_id)
  }

  fn show(&mut self, workspace: WorkspaceId) -> Result<Effect, Never> {
    match workspace {
      WorkspaceId::Number(_) | WorkspaceId::Named(_) => self.switch(workspace),
      WorkspaceId::Special(_) => self.show_special(workspace),
    }
  }

  fn switch(&mut self, workspace: WorkspaceId) -> Result<Effect, Never> {
    let Ok(selected) = self.select_for(&workspace);

    match self.current.active.cmp(&workspace) {
      Ordering::Equal => return Ok(selected),
      Ordering::Less | Ordering::Greater => {}
    };

    let Ok(_active) = open_group(&mut self.groups, workspace.clone());
    let Ok(pins) = Self::take_pins(&mut self.groups, &self.current.active);
    let previous = core::mem::replace(&mut self.current.active, workspace);
    let Ok(()) = Self::place_pins(
      &mut self.groups,
      &mut self.membership,
      &self.current.active,
      pins,
    );
    let Ok(()) = self.prune(&previous);
    self.current.previous = Some(previous);

    Ok(Effect::Visibility { moved: None })
  }

  fn toggle_special(&mut self, special: SpecialWorkspace) -> Result<Effect, Never> {
    let workspace = WorkspaceId::Special(special);

    match self.current.special.as_ref().cmp(&Some(&workspace)) {
      Ordering::Equal => {
        self.current.special = None;
        let Ok(()) = self.prune(&workspace);
        Ok(Effect::Visibility { moved: None })
      }
      Ordering::Less | Ordering::Greater => self.show_special(workspace),
    }
  }

  fn show_special(&mut self, workspace: WorkspaceId) -> Result<Effect, Never> {
    let Ok(selected) = self.select_for(&workspace);

    match self.current.special.as_ref().cmp(&Some(&workspace)) {
      Ordering::Equal => return Ok(selected),
      Ordering::Less | Ordering::Greater => {}
    }

    let Ok(_active) = open_group(&mut self.groups, workspace.clone());
    let previous = self.current.special.replace(workspace);
    let Ok(()) = self.prune_special(previous);

    Ok(Effect::Visibility { moved: None })
  }

  fn prune_special(&mut self, previous: Option<WorkspaceId>) -> Result<(), Never> {
    match previous {
      Some(workspace) => self.prune(&workspace),
      None => Ok(()),
    }
  }

  fn activate(&mut self, workspace: WorkspaceId) -> Result<Effect, Never> {
    match workspace {
      WorkspaceId::Special(_) => self.show_special(workspace),
      WorkspaceId::Number(_) | WorkspaceId::Named(_) => self.activate_select_for(workspace),
    }
  }

  fn activate_select_for(&mut self, workspace: WorkspaceId) -> Result<Effect, Never> {
    let Ok(selected) = self.select_for(&workspace);
    let overlay = self.current.special.take();
    let Ok(effect) = self.switch(workspace);
    Ok(match overlay {
      Some(special) => {
        let Ok(()) = self.prune(&special);

        Effect::Visibility { moved: None }
      }
      None => match effect {
        Effect::Unchanged => selected,
        changed @ (Effect::Focus | Effect::Arrange | Effect::Visibility { .. }) => changed,
      },
    })
  }

  fn prune(&mut self, workspace: &WorkspaceId) -> Result<(), Never> {
    match (
      self.current.active.cmp(workspace),
      self
        .other_outputs
        .values()
        .any(|view| view.active == *workspace),
    ) {
      (Ordering::Equal, _) | (_, true) => return Ok(()),
      (Ordering::Less | Ordering::Greater, false) => {}
    }

    match WorkspaceOccupancy::from(self.membership.values().any(|id| id == workspace)) {
      WorkspaceOccupancy::Empty => {
        let _empty = self.groups.remove(workspace);
        self.current.special = self.current.special.take().reject(|id| id == workspace);

        for view in self
          .other_outputs
          .values_mut()
          .reject(|view| view.special.as_ref() != Some(workspace))
        {
          view.special = None;
        }
      }
      WorkspaceOccupancy::Occupied => {}
    };

    Ok(())
  }

  fn focus_window(&mut self, window: u64, visit: Visit) -> Result<Effect, Rejected> {
    let Ok(location) = self.workspace_of(window);
    let workspace = location.cloned().ok_or(Rejected::UnknownWindow)?;
    let Ok(visibility) = self.workspace_visibility(window);

    match (visit, visibility) {
      (Visit::Stay, Visibility::Hidden | Visibility::BehindSpecial) => {
        return Err(Rejected::HiddenWindow);
      }
      (Visit::Stay, Visibility::Interactive) | (Visit::Switch, _) => {}
    };

    let group = self
      .groups
      .get_mut(&workspace)
      .ok_or(Rejected::UnknownWindow)?;
    let coverage = Self::focus_window_coverage(window, visit, group)?;

    let Ok(()) = group.remember(window);
    self.focus_window_with_coverage(visit, workspace, coverage)
  }

  fn focus_window_coverage(
    window: u64,
    visit: Visit,
    group: &mut Group,
  ) -> Result<Coverage, Rejected> {
    let Ok(coverage) = group.coverage(window);

    match (coverage, visit) {
      (Coverage::Covered, Visit::Stay) => return Err(Rejected::HiddenWindow),
      (Coverage::Covered, Visit::Switch) => group.fullscreen = None,
      (Coverage::Visible, _) => {}
    };

    Ok(coverage)
  }

  fn focus_window_with_coverage(
    &mut self,
    visit: Visit,
    workspace: WorkspaceId,
    coverage: Coverage,
  ) -> Result<Effect, Rejected> {
    let Ok(switched) = match visit {
      Visit::Stay => self.select_for(&workspace),
      Visit::Switch => self.activate(workspace),
    };

    Ok(match (coverage, switched) {
      (_, effect @ Effect::Visibility { .. }) => effect,
      (Coverage::Covered, Effect::Unchanged | Effect::Focus | Effect::Arrange) => Effect::Arrange,
      (Coverage::Visible, Effect::Unchanged | Effect::Focus | Effect::Arrange) => Effect::Focus,
    })
  }

  fn move_window(
    &mut self,
    window: u64,
    workspace: WorkspaceId,
    visit: Visit,
  ) -> Result<Effect, Rejected> {
    let Ok(location) = self.workspace_of(window);
    let source = location.cloned().ok_or(Rejected::UnknownWindow)?;

    match source.cmp(&workspace) {
      Ordering::Equal => {
        return self.move_window_unchanged(window, visit);
      }
      Ordering::Less | Ordering::Greater => {}
    };

    let group = self
      .groups
      .get_mut(&source)
      .ok_or(Rejected::UnknownWindow)?;
    let Ok((mode, placement)) = group.remove(window);
    let Ok(destination) = open_group(&mut self.groups, workspace.clone());
    let Ok(()) = destination.insert(window, placement);
    let _previous = self.membership.insert(window, workspace.clone());

    let Ok(()) = Self::move_window_for_visit(window, visit, mode, destination);

    let Ok(()) = self.prune(&source);

    self.move_window_visit(window, workspace, visit)
  }

  fn move_window_unchanged(&mut self, window: u64, visit: Visit) -> Result<Effect, Rejected> {
    match visit {
      Visit::Stay => Ok(Effect::Unchanged),
      Visit::Switch => self.focus_window(window, visit),
    }
  }

  fn move_window_for_visit(
    window: u64,
    visit: Visit,
    mode: WindowMode,
    destination: &mut Group,
  ) -> Result<(), Never> {
    match (mode, visit) {
      (WindowMode::Fullscreen, _) => {
        destination.fullscreen = Some(window);
        let Ok(()) = destination.remember(window);
      }
      (WindowMode::Tiled, Visit::Switch) => {
        destination.fullscreen = None;
        let Ok(()) = destination.remember(window);
      }
      (WindowMode::Tiled, Visit::Stay) => {}
    };

    Ok(())
  }

  fn move_window_visit(
    &mut self,
    window: u64,
    workspace: WorkspaceId,
    visit: Visit,
  ) -> Result<Effect, Rejected> {
    match visit {
      Visit::Switch => {
        let Ok(_switched) = self.activate(workspace);
      }
      Visit::Stay => {}
    };

    Ok(Effect::Visibility {
      moved: Some(window),
    })
  }

  pub fn arrange(&self, area: Rectangle<f64>) -> Result<Vec<Placement>, LayoutError> {
    self.arrange_outputs(|_| OutputAreas {
      work: area,
      full: area,
    })
  }

  pub fn arrange_outputs(
    &self,
    mut areas: impl FnMut(&WorkspaceId) -> OutputAreas,
  ) -> Result<Vec<Placement>, LayoutError> {
    let mut positions = Vec::new();

    for (workspace, group) in &self.groups {
      let output = areas(workspace);
      let Ok(work_area) = layout_area(workspace, output.work);
      let tiles = group.tree.arrange(work_area)?;
      let floating = group.floating.iter().map(|entry| Tile {
        window: entry.window,
        area: Rectangle {
          origin: Point {
            x: f64::from(entry.area.origin.x),
            y: f64::from(entry.area.origin.y),
          },
          size: Size {
            width: f64::from(entry.area.size.width),
            height: f64::from(entry.area.size.height),
          },
        },
      });
      positions.extend(tiles.into_iter().chain(floating).map(|tile| {
        match group.fullscreen.cmp(&Some(tile.window)) {
          Ordering::Equal => Placement {
            window: tile.window,
            area: output.full,
            mode: WindowMode::Fullscreen,
          },
          Ordering::Less | Ordering::Greater => Placement {
            window: tile.window,
            area: tile.area,
            mode: WindowMode::Tiled,
          },
        }
      }));
    }

    Ok(positions)
  }

  fn move_to_output(
    &mut self,
    workspace: WorkspaceId,
    output: OutputId,
  ) -> Result<Effect, Rejected> {
    let Ok(previous) = self.selected_output();
    let Ok(owner) = self.workspace_output(&workspace);
    let _selected = self.select_output(output)?;

    match (owner, owner.cmp(&Some(output))) {
      (Some(id), Ordering::Less | Ordering::Greater) => {
        self.exchange_views(workspace, id)?;
      }
      (Some(_), Ordering::Equal) => {}
      (None, _) => {
        let Ok(_changed) = self.show(workspace);
      }
    }

    self.move_to_output_visibility(previous)
  }

  fn exchange_views(&mut self, workspace: WorkspaceId, id: OutputId) -> Result<(), Rejected> {
    let other = self
      .other_outputs
      .get_mut(&id)
      .ok_or(Rejected::UnknownOutput)?;

    match workspace {
      WorkspaceId::Special(_) => core::mem::swap(&mut other.special, &mut self.current.special),
      WorkspaceId::Number(_) | WorkspaceId::Named(_) => {
        let Ok(here) = Self::take_pins(&mut self.groups, &self.current.active);
        let Ok(there) = Self::take_pins(&mut self.groups, &other.active);
        core::mem::swap(&mut other.active, &mut self.current.active);
        let Ok(()) = Self::place_pins(
          &mut self.groups,
          &mut self.membership,
          &self.current.active,
          here,
        );
        let Ok(()) =
          Self::place_pins(&mut self.groups, &mut self.membership, &other.active, there);
      }
    }

    Ok(())
  }

  fn move_to_output_visibility(
    &mut self,
    previous: Option<OutputId>,
  ) -> Result<Effect, Rejected> {
    match previous {
      Some(id) => {
        let _restored = self.select_output(id)?;
      }
      None => {}
    }

    Ok(Effect::Visibility { moved: None })
  }

  fn select_output(&mut self, id: OutputId) -> Result<Effect, Rejected> {
    let Ok(changed) = self.change_selected_output(id);
    changed.ok_or(Rejected::UnknownOutput)
  }

  fn change_selected_output(&mut self, id: OutputId) -> Result<Option<Effect>, Never> {
    let Ok(selected) = self.selected_output();

    match selected.cmp(&Some(id)) {
      Ordering::Equal => return Ok(Some(Effect::Unchanged)),
      Ordering::Less | Ordering::Greater => {}
    }

    let next = match self.other_outputs.remove(&id) {
      Some(view) => view,
      None => return Ok(None),
    };
    let previous = core::mem::replace(&mut self.current, next);
    self.selection = OutputSelection::Connected(id);

    self.change_visibility(selected, previous)
  }

  fn change_visibility(
    &mut self,
    selected: Option<OutputId>,
    previous: OutputView,
  ) -> Result<Option<Effect>, Never> {
    match selected {
      Some(previous_output) => {
        let _old = self.other_outputs.insert(previous_output, previous);
      }
      None => {}
    }

    Ok(Some(Effect::Visibility { moved: None }))
  }

  fn select_for(&mut self, workspace: &WorkspaceId) -> Result<Effect, Never> {
    let Ok(owner) = self.workspace_output(workspace);
    let effect = match owner {
      Some(id) => {
        let Ok(changed) = self.change_selected_output(id);
        changed
      }
      None => None,
    };

    Ok(match effect {
      Some(selected) => selected,
      None => Effect::Unchanged,
    })
  }

  pub fn adjust(
    &mut self,
    window: Option<u64>,
    change: BranchChange,
    area: Rectangle<f64>,
  ) -> Result<(), LayoutError> {
    let owner = match window {
      Some(selected) => {
        let Ok(floating) = self.floating(selected);
        self
          .membership
          .get(&selected)
          .reject(|_| floating.is_some())
      }
      None => {
        let Ok(foreground) = self.current.foreground();
        Some(foreground)
      }
    };

    let workspace = match owner {
      Some(id) => id,
      None => return Ok(()),
    };
    let Ok(work_area) = layout_area(workspace, area);

    self
      .groups
      .get_mut(workspace)
      .map_or(Ok(()), |group| group.tree.adjust(window, change, work_area))
  }
}

fn layout_area(workspace: &WorkspaceId, area: Rectangle<f64>) -> Result<Rectangle<f64>, Never> {
  const SPECIAL_MARGIN: f64 = 24.0;

  Ok(match workspace {
    WorkspaceId::Number(_) | WorkspaceId::Named(_) => area,
    WorkspaceId::Special(_) => {
      let horizontal = SPECIAL_MARGIN.min(((area.size.width - 1.0) / 2.0).max(0.0));
      let vertical = SPECIAL_MARGIN.min(((area.size.height - 1.0) / 2.0).max(0.0));

      Rectangle {
        origin: Point {
          x: area.origin.x + horizontal,
          y: area.origin.y + vertical,
        },
        size: Size {
          width: area.size.width - 2.0 * horizontal,
          height: area.size.height - 2.0 * vertical,
        },
      }
    }
  })
}

fn open_group(
  groups: &mut BTreeMap<WorkspaceId, Group>,
  workspace: WorkspaceId,
) -> Result<&mut Group, Never> {
  Ok(match groups.entry(workspace) {
    Entry::Occupied(group) => group.into_mut(),
    Entry::Vacant(entry) => {
      let Ok(group) = Group::empty();
      entry.insert(group)
    }
  })
}

impl Direction {
  fn center(self, area: Rectangle<f64>) -> Result<(f64, f64), Never> {
    let x = area.origin.x + area.size.width / 2.0;
    let y = area.origin.y + area.size.height / 2.0;
    Ok(match self {
      Self::Left | Self::Right => (x, y),
      Self::Up | Self::Down => (y, x),
    })
  }

  fn near_edge(self, tile: Tile) -> Result<(f64, f64, f64), Never> {
    let Ok(tile_end) = tile.area.end();
    Ok(match self {
      Direction::Left => (tile_end.x, tile.area.origin.y, tile_end.y),
      Direction::Right => (tile.area.origin.x, tile.area.origin.y, tile_end.y),
      Direction::Up => (tile_end.y, tile.area.origin.x, tile_end.x),
      Direction::Down => (tile.area.origin.y, tile.area.origin.x, tile_end.x),
    })
  }

  fn offset_distance(self, from: (f64, f64), tile: Tile) -> Result<Option<f64>, Never> {
    let Ok(to) = self.center(tile.area);
    let along = to.0 - from.0;
    let across = to.1 - from.1;
    let ahead = match self {
      Direction::Left | Direction::Up => along < 0.0,
      Direction::Right | Direction::Down => along > 0.0,
    };
    Ok(ahead.then_some(along * along + across * across))
  }

  fn alignment(self, basis: (f64, f64, f64), tile: Tile) -> Result<Option<(f64, f64)>, Never> {
    let Ok((near, start, stop)) = self.near_edge(tile);
    let distance = match self {
      Direction::Left | Direction::Up => basis.0 - near,
      Direction::Right | Direction::Down => near - basis.0,
    };
    let overlap = basis.2.min(stop) - basis.1.max(start);

    Ok(
      match (distance.partial_cmp(&0.0), overlap.partial_cmp(&0.0)) {
        (Some(Ordering::Equal | Ordering::Greater), Some(Ordering::Greater)) => {
          Some((distance, overlap))
        }
        _offset => None,
      },
    )
  }
}

pub fn neighbor(
  tiles: impl Iterator<Item = Tile>,
  origin: Tile,
  direction: Direction,
  search: Neighbors,
) -> Result<Option<u64>, Never> {
  let Ok(end) = origin.area.end();
  let Ok(from) = direction.center(origin.area);
  let Ok(basis) = neighbor_basis(origin, direction, end);
  let rank = |tile: Tile| {
    let Ok(alignment) = direction.alignment(basis, tile);

    match (alignment, search) {
      (Some((distance, overlap)), _) => {
        Some((tile.window, Preference::Aligned, distance, overlap))
      }
      (None, Neighbors::Adjacent) => None,
      (None, Neighbors::Directional) => {
        let Ok(distance) = direction.offset_distance(from, tile);
        distance.map(|squared| (tile.window, Preference::Offset, squared, 0.0))
      }
    }
  };
  let candidate = tiles
    .reject(|tile| tile.window == origin.window)
    .flat_map(rank)
    .min_by(|left, right| {
      left
        .1
        .cmp(&right.1)
        .then_with(|| left.2.total_cmp(&right.2))
        .then_with(|| right.3.total_cmp(&left.3))
    });

  Ok(candidate.map(|(window, _, _, _)| window))
}

fn neighbor_basis(
  origin: Tile,
  direction: Direction,
  end: Point<f64>,
) -> Result<(f64, f64, f64), Never> {
  Ok(match direction {
    Direction::Left => (origin.area.origin.x, origin.area.origin.y, end.y),
    Direction::Right => (end.x, origin.area.origin.y, end.y),
    Direction::Up => (origin.area.origin.y, origin.area.origin.x, end.x),
    Direction::Down => (end.y, origin.area.origin.x, end.x),
  })
}

#[cfg(any(test, kani))]
#[path = "../proofs/workspace_membership.rs"]
mod membership_laws;
