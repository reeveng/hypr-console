//! Interpret workspace effects at the compositor boundary. IPC and input
//! requests use the same commands and the same focus and visibility policy.

use super::*;
use console_compositor_layout::Tile;
use console_compositor_layout::workspaces::{SpecialWorkspace, Visibility};
use serde::ser::SerializeStruct;

#[derive(Clone, Copy)]
pub enum Target {
  Focused,
  Window(u64),
}

#[derive(Clone, Copy)]
pub enum Navigation {
  Focus,
  Swap,
}

#[derive(Clone)]
pub enum DesktopAction {
  FocusOutput(OutputId),
  Switch(WorkspaceId),
  Previous,
  ToggleSpecial(SpecialWorkspace),
  Move {
    target: Target,
    workspace: WorkspaceId,
    visit: Visit,
  },
  Focus(u64),
  Navigate {
    direction: workspaces::Direction,
    operation: Navigation,
  },
  Close(Target),
  ToggleFullscreen(Target),
  ToggleFloating(Target),
  PlaceFloating {
    target: Target,
    area: Rectangle<i32>,
  },
}

#[derive(Debug)]
pub enum ActionError {
  UnknownOutput,
  NoFocusedWindow,
  UnknownWindow,
  FloatingWindow,
  InvalidGeometry,
}

#[derive(PartialEq, Eq, Serialize)]
pub struct WorkspaceSnapshot {
  #[serde(serialize_with = "crate::workspace_spec::serialize_id")]
  id: WorkspaceId,
  #[serde(flatten)]
  presentation: WorkspacePresentation,
  focused: Option<u64>,
  fullscreen: Option<u64>,
  windows: u64,
}

#[derive(PartialEq, Eq)]
enum WorkspacePresentation {
  Selected(OutputId),
  Visible(OutputId),
  Parked,
  Hidden,
}

impl Serialize for WorkspacePresentation {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    let (active, visible, output) = match *self {
      Self::Selected(id) => (true, true, Some(id.0)),
      Self::Visible(id) => (false, true, Some(id.0)),
      Self::Parked => (true, false, None),
      Self::Hidden => (false, false, None),
    };
    let mut fields = serializer.serialize_struct("WorkspacePresentation", 3)?;
    fields.serialize_field("active", &active)?;
    fields.serialize_field("visible", &visible)?;
    fields.serialize_field("output", &output)?;
    fields.end()
  }
}

impl Desktop {
  pub fn active_workspace(&self) -> Result<&WorkspaceId, Never> {
    self.workspaces.active()
  }

  pub fn act(&mut self, action: DesktopAction) -> Result<(), ActionError> {
    let request = match action {
      DesktopAction::FocusOutput(id) => workspaces::Request::SelectOutput(id),
      DesktopAction::Switch(workspace) => workspaces::Request::Switch { workspace },
      DesktopAction::Previous => workspaces::Request::Previous,
      DesktopAction::ToggleSpecial(name) => workspaces::Request::ToggleSpecial(name),
      DesktopAction::Move {
        target,
        workspace,
        visit,
      } => {
        let window = self.target_window(target)?;
        workspaces::Request::Move {
          window,
          workspace,
          visit,
        }
      }
      DesktopAction::Focus(id) => {
        let window = self.target_window(Target::Window(id))?;
        workspaces::Request::Focus {
          window,
          visit: Visit::Switch,
        }
      }
      DesktopAction::Close(target) => {
        let id = self.target_window(target)?;
        let window = self
          .windows
          .iter_mut()
          .find(|candidate| candidate.id == id)
          .ok_or(ActionError::UnknownWindow)?;
        let Ok(()) = window.request_close();
        return Ok(());
      }
      DesktopAction::ToggleFullscreen(target) => {
        let window = self.target_window(target)?;
        let Ok(location) = self.workspaces.workspace_of(window);
        let workspace = location.ok_or(ActionError::UnknownWindow)?;
        let Ok(exclusive) = self.workspaces.fullscreen(workspace);
        let mode = match exclusive.cmp(&Some(window)) {
          core::cmp::Ordering::Equal => WindowMode::Tiled,
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => WindowMode::Fullscreen,
        };
        workspaces::Request::SetMode { window, mode }
      }
      DesktopAction::ToggleFloating(target) => {
        let window = self.target_window(target)?;
        let Ok(current) = self.workspaces.floating(window);
        let placement = match current.map_or(
          workspaces::WindowPlacement::Tiled,
          workspaces::WindowPlacement::Floating,
        ) {
          workspaces::WindowPlacement::Floating(_) => workspaces::WindowPlacement::Tiled,
          workspaces::WindowPlacement::Tiled => {
            let Ok(display) = self.window_display(window);
            let Ok(bounds) = display.area();
            let Size { width, height } = bounds.size;
            let size = Size {
              width: width.saturating_mul(2).div_euclid(3).max(1),
              height: height.saturating_mul(2).div_euclid(3).max(1),
            };
            let origin = Point {
              x: bounds
                .origin
                .x
                .saturating_add(width.saturating_sub(size.width).div_euclid(2)),
              y: bounds
                .origin
                .y
                .saturating_add(height.saturating_sub(size.height).div_euclid(2)),
            };
            workspaces::WindowPlacement::Floating(Rectangle { origin, size })
          }
        };
        workspaces::Request::SetPlacement { window, placement }
      }
      DesktopAction::PlaceFloating { target, area } => {
        let window = self.target_window(target)?;

        match (area.size.width, area.size.height) {
          (1.., 1..) => {}
          _ => return Err(ActionError::InvalidGeometry),
        }

        let Ok(display) = self.window_display(window);
        let Ok(fitted) = display.fit(area);
        let placement = workspaces::WindowPlacement::Floating(fitted);
        workspaces::Request::SetPlacement { window, placement }
      }
      DesktopAction::Navigate {
        direction,
        operation,
      } => {
        let Ok(()) = self.arranged();
        let window = self.target_window(Target::Focused)?;

        let selected = {
          let optional_selected = self.windows.iter().find(|candidate| candidate.id == window);

          match optional_selected {
            Some(matched_selected) => matched_selected,
            ::core::option::Option::None => return Err(ActionError::UnknownWindow),
          }
        };

        let Ok(origin) = tile(selected);
        let Ok(floating) = self.workspaces.floating(window);

        match (operation, floating) {
          (Navigation::Swap, Some(_)) => return Err(ActionError::FloatingWindow),
          (Navigation::Swap, None) | (Navigation::Focus, _) => {}
        }

        let tiles = self
          .windows
          .iter()
          .filter(|candidate| {
            let Ok(candidate_floating) = self.workspaces.floating(candidate.id);
            candidate.frame.is_some()
              && matches!(
                self.window_visibility(candidate.id),
                Ok(Visibility::Interactive)
              )
              && (matches!(operation, Navigation::Focus) || candidate_floating.is_none())
          })
          .map(|candidate| {
            let Ok(tile) = tile(candidate);
            tile
          });
        let search = match operation {
          Navigation::Focus => workspaces::Neighbors::Directional,
          Navigation::Swap => workspaces::Neighbors::Adjacent,
        };
        let Ok(neighbor) = workspaces::neighbor(tiles, origin, direction, search);

        let other = match neighbor {
          Some(matched_other) => matched_other,
          ::core::option::Option::None => return Ok(()),
        };

        match operation {
          Navigation::Focus => workspaces::Request::Focus {
            window: other,
            visit: Visit::Stay,
          },
          Navigation::Swap => workspaces::Request::Swap {
            first: window,
            second: other,
          },
        }
      }
    };
    self
      .workspace_request(request)
      .map_err(|error| match error {
        workspaces::Rejected::UnknownWindow | workspaces::Rejected::HiddenWindow => {
          ActionError::UnknownWindow
        }
        workspaces::Rejected::FloatingWindow => ActionError::FloatingWindow,
        workspaces::Rejected::UnknownOutput => ActionError::UnknownOutput,
      })?;
    let Ok(()) = self.arranged();

    Ok(())
  }

  fn target_window(&self, target: Target) -> Result<u64, ActionError> {
    match target {
      Target::Focused => {
        let Ok(focused) = self.focused_window();
        focused.ok_or(ActionError::NoFocusedWindow)
      }
      Target::Window(id) => self
        .windows
        .iter()
        .any(|window| window.id == id && window.frame.is_some())
        .then_some(id)
        .ok_or(ActionError::UnknownWindow),
    }
  }

  pub(super) fn workspace_request(
    &mut self,
    request: workspaces::Request,
  ) -> Result<(), workspaces::Rejected> {
    let floating_move = match &request {
      workspaces::Request::Move { window, .. } => {
        let Ok(floating) = self.workspaces.floating(*window);
        let Ok(display) = self.window_display(*window);
        floating.map(|area| (*window, display, area))
      }
      workspaces::Request::SelectOutput(_)
      | workspaces::Request::Add { .. }
      | workspaces::Request::Remove { .. }
      | workspaces::Request::Switch { .. }
      | workspaces::Request::Previous
      | workspaces::Request::ToggleSpecial(_)
      | workspaces::Request::Focus { .. }
      | workspaces::Request::SetMode { .. }
      | workspaces::Request::SetPlacement { .. }
      | workspaces::Request::Swap { .. } => None,
    };
    let effect = self.workspaces.request(request)?;

    match floating_move {
      Some((window, old, area)) => {
        let Ok(destination) = self.window_display(window);

        match old.id.cmp(&destination.id) {
          core::cmp::Ordering::Equal => {}
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
            let Ok(origin) = old.local(area.origin);
            let relocated = Rectangle {
              origin: Point {
                x: destination.origin.x.saturating_add(origin.x),
                y: destination.origin.y.saturating_add(origin.y),
              },
              size: area.size,
            };
            let Ok(fitted) = destination.fit(relocated);
            let _updated = self.workspaces.request(workspaces::Request::SetPlacement {
              window,
              placement: workspaces::WindowPlacement::Floating(fitted),
            });
          }
        }
      }
      None => {}
    }

    match effect {
      workspaces::Effect::Unchanged => {}
      workspaces::Effect::Focus | workspaces::Effect::Arrange => {
        self.arrangement = Arrangement::Pending;
        self.paint = Paint::Pending;
      }
      workspaces::Effect::Visibility { moved } => {
        let Ok(()) = self.change_visibility(moved);
        self.arrangement = Arrangement::Pending;
        self.paint = Paint::Pending;
      }
    }

    Ok(())
  }

  pub(super) fn change_visibility(&mut self, moved: Option<u64>) -> Result<(), Never> {
    let hidden: Vec<_> = self
      .windows
      .iter()
      .filter(|window| {
        moved == Some(window.id)
          || !matches!(
            self.window_visibility(window.id),
            Ok(Visibility::Interactive)
          )
      })
      .map(|window| window.surface.id())
      .collect();
    let hidden_grab = self.seat.as_mut().filter(|seat| {
      let Ok(root) = seat.pointer_root();
      root.is_some_and(|surface| hidden.contains(&surface.id()))
    });

    match hidden_grab {
      Some(seat) => {
        let Ok(cancel_pointer_grab) = seat.cancel_pointer_grab();
        self.dismissed_buttons.extend(cancel_pointer_grab);
      }
      None => {}
    }

    for window in hidden {
      let Ok(()) = self.cancel_touch(crate::seat::Cancel::Surface(&window));
      let Ok(()) = self.dismiss_popup_children(&window);
    }

    Ok(())
  }

  pub(super) fn window_visibility(&self, id: u64) -> Result<Visibility, Never> {
    let Ok(location) = self.workspaces.workspace_of(id);
    let fullscreen = location.and_then(|workspace| {
      let Ok(window) = self.workspace_fullscreen(workspace);
      window
    });
    let Ok(workspace) = self.workspaces.workspace_visibility(id);

    Ok(
      match (workspace, fullscreen.filter(|window| window.id != id)) {
        (Visibility::Interactive, Some(_)) => Visibility::Hidden,
        (visible, _) => visible,
      },
    )
  }

  pub(super) fn workspace_focus(
    &self,
    workspace: &WorkspaceId,
  ) -> Result<Option<&Window>, Never> {
    let mapped = |id| {
      self
        .windows
        .iter()
        .find(|window| window.id == id && window.frame.is_some())
    };
    let Ok(exclusive) = self.workspaces.fullscreen(workspace);
    let fullscreen = exclusive.and_then(mapped);
    let remembered = || {
      let Ok(mut history) = self.workspaces.focused(workspace);
      history.find_map(mapped)
    };
    let fallback = || {
      self.windows.iter().rev().find(|window| {
        let Ok(location) = self.workspaces.workspace_of(window.id);
        window.frame.is_some() && location == Some(workspace)
      })
    };

    Ok(fullscreen.or_else(remembered).or_else(fallback))
  }

  pub fn workspace_snapshots(&self) -> Result<Vec<WorkspaceSnapshot>, Never> {
    let Ok(active) = self.workspaces.active();
    let Ok(ids) = self.workspaces.ids();
    Ok(
      ids
        .map(|workspace| {
          let Ok(visible_focus) = self.workspace_focus(workspace);
          let windows = self.windows.iter().filter(|window| {
            let Ok(location) = self.workspaces.workspace_of(window.id);
            window.frame.is_some() && location == Some(workspace)
          });
          let Ok(count) = fixed_index(windows.count());
          let Ok(fullscreen) = self.workspaces.fullscreen(workspace);
          let Ok(output) = self.workspaces.workspace_output(workspace);
          let presentation = match (active.cmp(workspace), output) {
            (core::cmp::Ordering::Equal, Some(id)) => WorkspacePresentation::Selected(id),
            (core::cmp::Ordering::Equal, None) => WorkspacePresentation::Parked,
            (_, Some(id)) => WorkspacePresentation::Visible(id),
            (_, None) => WorkspacePresentation::Hidden,
          };
          WorkspaceSnapshot {
            id: workspace.clone(),
            presentation,
            focused: visible_focus.map(|window| window.id),
            fullscreen,
            windows: count,
          }
        })
        .collect(),
    )
  }
}

fn tile(window: &Window) -> Result<Tile, Never> {
  let area = window.area;
  Ok(Tile {
    window: window.id,
    area: Rectangle {
      origin: Point {
        x: f64::from(area.origin.x),
        y: f64::from(area.origin.y),
      },
      size: Size {
        width: f64::from(area.size.width),
        height: f64::from(area.size.height),
      },
    },
  })
}
