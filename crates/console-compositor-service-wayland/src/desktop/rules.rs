//! Apply configured rules at first map. A launch request belongs to one
//! process and one window, even when mapping races the control message.

use super::{ActionError, Desktop, DesktopAction, Target, Window, WindowMode};
use console_compositor_commands::window::{InvalidPlacement, Placement, Rule};
use console_compositor_layout::workspaces::{Pinning, Visit};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_wayland::server::Resource;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::collections::BTreeMap;
use std::fmt;
use std::os::fd::OwnedFd;

#[derive(Default)]
pub(super) struct Rules {
  configured: Vec<Rule>,
  launches: BTreeMap<i32, Launch>,
}

struct Launch {
  process: OwnedFd,
  placement: Placement,
}

#[derive(Debug)]
pub enum InvalidLaunch {
  Placement(InvalidPlacement),
  ProcessId,
  ProcessUnavailable(rustix::io::Errno),
  Window(ActionError),
  TooMany,
}

impl fmt::Display for InvalidLaunch {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Placement(fault) => fault.fmt(out),
      Self::ProcessId => out.write_str("invalid process id"),
      Self::ProcessUnavailable(fault) => write!(out, "launch process unavailable: {fault}"),
      Self::Window(fault) => write!(out, "invalid initial placement: {fault:?}"),
      Self::TooMany => out.write_str("too many pending launches"),
    }
  }
}

impl Launch {
  fn live(&self) -> Result<Equality, Never> {
    let mut watch = [PollFd::new(&self.process, PollFlags::IN)];

    Ok(Equality::from(matches!(
      poll(
        &mut watch,
        Some(&Timespec {
          tv_sec: 0,
          tv_nsec: 0
        })
      ),
      Ok(0)
    )))
  }
}

impl Window {
  #[doc = "X11 shares server credentials. A client-supplied PID cannot authorize placement."]
  pub(super) fn process(&self) -> Result<Option<i32>, Never> {
    Ok(match self.protocol {
      super::window::Protocol::X11 { .. } => None,
      super::window::Protocol::Xdg { .. } => self
        .surface
        .client()
        .and_then(|client| client.get_data::<crate::Peer>().map(|peer| peer.pid)),
    })
  }
}

impl Desktop {
  pub fn configure_rules(&mut self, rules: Vec<Rule>) -> Result<(), Never> {
    self.rules.configured = rules;
    Ok(())
  }

  pub fn launched(&mut self, pid: i32, placement: Placement) -> Result<(), InvalidLaunch> {
    placement.validate().map_err(InvalidLaunch::Placement)?;
    let process = Pid::from_raw(pid).ok_or(InvalidLaunch::ProcessId)?;
    let descriptor =
      pidfd_open(process, PidfdFlags::empty()).map_err(InvalidLaunch::ProcessUnavailable)?;
    let mapped = self
      .windows
      .iter()
      .find(|window| window.frame.is_some() && window.process() == Ok(Some(pid)))
      .map(|window| window.managed.id);

    match mapped {
      Some(id) => {
        return self
          .place_window(id, placement)
          .map_err(InvalidLaunch::Window);
      }
      None => {}
    }

    self
      .rules
      .launches
      .retain(|_, launch| launch.live() == Ok(Equality::Equal));

    match self.rules.launches.len() {
      128.. => Err(InvalidLaunch::TooMany),
      _ => {
        let _previous = self.rules.launches.insert(
          pid,
          Launch {
            process: descriptor,
            placement,
          },
        );
        Ok(())
      }
    }
  }

  pub(super) fn apply_rules(&mut self, id: u64) -> Result<(), Never> {
    let window = match self.windows.iter().find(|window| window.managed.id == id) {
      Some(window) => window,
      None => return Ok(()),
    };
    let configured = self
      .rules
      .configured
      .iter()
      .find_map(|rule| {
        let Ok(placement) = rule.matching(&window.managed.initial);

        placement
      })
      .cloned();
    let Ok(process) = window.process();
    let pending = match process {
      Some(pid) => self.rules.launches.remove(&pid),
      None => None,
    };
    let requested = pending
      .filter(|launch| launch.live() == Ok(Equality::Equal))
      .map(|launch| launch.placement);

    for placement in [configured, requested].into_iter().flatten() {
      match self.place_window(id, placement) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("initial placement for window {id} failed: {fault:?}")
        }
      }
    }

    Ok(())
  }

  fn place_window(&mut self, id: u64, placement: Placement) -> Result<(), ActionError> {
    let target = Target::Window(id);

    match placement.tag {
      Some(tag) => {
        let window = self
          .windows
          .iter_mut()
          .find(|window| window.managed.id == id)
          .ok_or(ActionError::UnknownWindow)?;
        window.managed.tag = Some(tag);
        self.property_revision = self.property_revision.wrapping_add(1);
      }
      None => {}
    }

    match placement.workspace {
      Some(destination) => self.act(DesktopAction::Move {
        target,
        workspace: destination.0,
        visit: Visit::Stay,
      })?,
      None => {}
    }

    match placement.monitor {
      Some(name) => {
        let output = self.outputs.iter().find(|output| {
          let Ok(label) = output.name();
          label == name || output.id.0.to_string() == name
        });
        let Ok(current) = self.workspaces.workspace_of(id);

        match (output, current) {
          (Some(display), Some(workspace)) => self.act(DesktopAction::ToOutput {
            workspace: workspace.clone(),
            output: display.id,
          })?,
          _ => {}
        }
      }
      None => {}
    }

    match placement.geometry {
      Some(rect) => self.act(DesktopAction::PlaceFloating {
        target,
        area: Rectangle {
          origin: Point {
            x: rect.x,
            y: rect.y,
          },
          size: Size {
            width: rect.width,
            height: rect.height,
          },
        },
      })?,
      None => {
        let Ok(current) = self.workspaces.floating(id);
        let floating = placement
          .floating
          .or(placement.pinned.filter(|pinned| *pinned));

        match (floating, current.is_some()) {
          (Some(true), false) | (Some(false), true) => {
            self.act(DesktopAction::ToggleFloating(target))?
          }
          _ => {}
        }
      }
    }

    let Ok(pin) = self.workspaces.pinning(id);

    match (placement.pinned, pin) {
      (Some(true), Pinning::Free) | (Some(false), Pinning::Pinned) => {
        self.act(DesktopAction::TogglePinned(target))?
      }
      _ => {}
    }

    match placement.fullscreen {
      Some(enabled) => {
        let mode = match Equality::from(enabled) {
          Equality::Equal => WindowMode::Fullscreen,
          Equality::Unequal => WindowMode::Tiled,
        };
        self
          .window_mode(id, mode)
          .map_err(|_| ActionError::UnknownWindow)?;
      }
      None => {}
    }

    Ok(())
  }
}
