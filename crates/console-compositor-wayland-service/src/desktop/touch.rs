//! Map touch coordinates and route each contact to its original surface.

use super::{Desktop, Presence, session_lock::LockStatus};
use crate::seat::{Cancel, EventStamp, PointerTarget};
use console_compositor_core::input::{Touch, TouchId};
use console_compositor_layout::workspaces::{Request, Visibility, Visit};
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::backend::ObjectId;
use std::collections::BTreeMap;

#[derive(PartialEq, Eq)]
pub enum TouchscreenRoute {
  Output(String),
  Disabled,
}

enum TouchOrigin {
  Visible(Point<i32>),
  Unavailable,
}

impl Desktop {
  pub fn configure_touchscreens(
    &mut self,
    routes: BTreeMap<String, TouchscreenRoute>,
  ) -> Result<(), Never> {
    match Equality::from(self.touchscreens == routes) {
      Equality::Equal => Ok(()),
      Equality::Unequal => {
        self.touchscreens = routes;
        self.cancel_touch(Cancel::All)
      }
    }
  }

  pub fn touchscreen_at(
    &self,
    device: Option<&str>,
    share: Point<f64>,
  ) -> Result<Option<Point<f64>>, Never> {
    let Ok(mut outputs) = self.displays();
    let output = match device.and_then(|name| self.touchscreens.get(name)) {
      Some(TouchscreenRoute::Disabled) => None,
      Some(TouchscreenRoute::Output(name)) => outputs.find(|output| {
        let Ok(found) = output.name();
        found == *name
      }),
      None => outputs.next(),
    };

    Ok(output.map(|output_2| {
      let Ok(picture) = output_2.transform.onto_picture(share);
      let width = f64::from(output_2.geometry.logical.width);
      let height = f64::from(output_2.geometry.logical.height);
      const FIXED_UNIT: f64 = 1.0 / 256.0;
      Point {
        x: f64::from(output_2.origin.x)
          + (picture.x * width).clamp(0.0, (width - FIXED_UNIT).max(0.0)),
        y: f64::from(output_2.origin.y)
          + (picture.y * height).clamp(0.0, (height - FIXED_UNIT).max(0.0)),
      }
    }))
  }

  pub(super) fn touch(&mut self, touch: Touch, time: u32) -> Result<(), Never> {
    match touch {
      Touch::Down { id, at } => self.touch_down(id, at, time),
      Touch::Motion { id, at } => self.touch_motion(id, at, time),
      Touch::Up(id) => self.touch_up(id, time),
      Touch::Frame => self.touch_for_frame(),
      Touch::Cancel { device } => self.cancel_touch(Cancel::Device(device)),
    }
  }

  fn touch_for_frame(&mut self) -> Result<(), Never> {
    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.touch_frame();
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub(super) fn cancel_touch(&mut self, scope: Cancel<'_>) -> Result<(), Never> {
    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.cancel_touch(scope);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn touch_down(&mut self, id: TouchId, at: Point<f64>, time: u32) -> Result<(), Never> {
    let Ok(x) = toward_zero_i32(at.x.floor());
    let Ok(y) = toward_zero_i32(at.y.floor());
    let position = Point { x, y };
    let Ok(grab) = self.grabbed_popup();
    let popup_client = grab.map(|popup| popup.surface.id());
    let Ok(hit) = self.pointer_target(position, None, popup_client);
    let Ok(existing) = self.touch_target(id);
    let target = match (existing, hit) {
      (Some(_), _) => return Ok(()),
      (None, target) => target,
    };
    let dismiss = Presence::from(grab.is_some_and(|popup| {
      target.as_ref().is_none_or(|destination| {
        let Ok(containment) = self.popup_containment(&popup.root, destination.surface.id());

        containment == crate::popup::PopupContainment::Outside
      })
    }));

    match dismiss {
      Presence::Present => {
        let Ok(()) = self.dismiss_grabs();
        return self.refresh_focus(time);
      }
      Presence::Absent => {}
    }

    let destination = match target {
      Some(matched_target) => matched_target,
      None => return Ok(()),
    };

    match (self.lock_status(), grab) {
      (Ok(LockStatus::Unlocked), None) => {
        let Ok(()) = self.focus_touch(position, &destination);
      }
      (Ok(LockStatus::Locked), _) | (_, Some(_)) => {}
    }

    let local = Point {
      x: f64::from(destination.local.x) + at.x - f64::from(x),
      y: f64::from(destination.local.y) + at.y - f64::from(y),
    };
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.touch_down(id, destination, local, EventStamp { time, serial });
      }
      ::core::option::Option::None => {}
    }

    self.refresh_focus(time)
  }

  fn focus_touch(&mut self, position: Point<i32>, target: &PointerTarget) -> Result<(), Never> {
    let Ok(found) = self.display_at(position);
    let output = match found {
      Some(output) => output,
      None => return Ok(()),
    };
    let _selected = self.workspace_request(Request::SelectOutput(output.id));
    let Ok(exclusive) = self.exclusive_layer();

    match (self.keyboard, exclusive) {
      (Presence::Present, None) => {}
      (Presence::Absent, _) | (Presence::Present, Some(_)) => return Ok(()),
    }

    let Ok(layer) = self.on_demand_layer(&target.root.id());

    self.focus_touch_with_layer(target, layer)
  }

  fn focus_touch_with_layer(
    &mut self,
    target: &PointerTarget,
    layer: Option<ObjectId>,
  ) -> Result<(), Never> {
    match Equality::from(self.layer_focus == layer) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.layer_focus = layer;
        self.arrangement = super::Arrangement::Pending;
      }
    }

    match self
      .windows
      .iter()
      .find(|window| window.surface == target.root)
    {
      Some(window) => {
        let _focused = self.workspace_request(Request::Focus {
          window: window.managed.id,
          visit: Visit::Stay,
        });
      }
      None => {}
    }

    Ok(())
  }

  fn touch_motion(&mut self, id: TouchId, at: Point<f64>, time: u32) -> Result<(), Never> {
    let Ok(target) = self.touch_target(id);

    let surface = match target {
      Some(matched_surface) => matched_surface,
      ::core::option::Option::None => return Ok(()),
    };

    let Ok(origin) = self.touch_origin(&surface);

    let location = match origin {
      TouchOrigin::Visible(at_origin) => at_origin,
      TouchOrigin::Unavailable => return self.cancel_touch(Cancel::Surface(&surface)),
    };

    self.touch_motion_with_location(id, at, time, location)
  }

  fn touch_motion_with_location(
    &mut self,
    id: TouchId,
    at: Point<f64>,
    time: u32,
    location: Point<i32>,
  ) -> Result<(), Never> {
    match self.seat.as_mut() {
      Some(seat) => {
        let local = Point {
          x: at.x - f64::from(location.x),
          y: at.y - f64::from(location.y),
        };
        let Ok(()) = seat.touch_motion(id, local, time);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn touch_up(&mut self, id: TouchId, time: u32) -> Result<(), Never> {
    let Ok(target) = self.touch_target(id);

    let surface = match target {
      Some(matched_surface) => matched_surface,
      ::core::option::Option::None => return Ok(()),
    };

    let Ok(origin) = self.touch_origin(&surface);

    match origin {
      TouchOrigin::Visible(_) => {}
      TouchOrigin::Unavailable => return self.cancel_touch(Cancel::Surface(&surface)),
    }

    self.touch_up_next_serial(id, time)
  }

  fn touch_up_next_serial(&mut self, id: TouchId, time: u32) -> Result<(), Never> {
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.touch_up(id, EventStamp { time, serial });
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn touch_target(&self, id: TouchId) -> Result<Option<ObjectId>, Never> {
    Ok(self.seat.as_ref().and_then(|seat| {
      let Ok(target) = seat.touch_target(id);
      target.cloned()
    }))
  }

  fn touch_origin(&self, surface: &ObjectId) -> Result<TouchOrigin, Never> {
    let Ok(pictures) = self.pictures();
    let touched = pictures
      .iter()
      .reject(|picture| !picture.surface.is_alive())
      .find(|picture| picture.surface.id() == *surface);
    let picture = match touched {
      Some(picture) => picture,
      None => return Ok(TouchOrigin::Unavailable),
    };
    let Ok(visibility) = picture.root.visibility(self);

    Ok(match visibility {
      Visibility::Interactive => TouchOrigin::Visible(picture.area.origin),
      Visibility::Hidden | Visibility::BehindSpecial => TouchOrigin::Unavailable,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::desktop::{
    OUTPUT,
    output::{OutputPreference, OutputSettings},
  };
  use console_core_geometry::Size;
  use console_core_screen_orientation::Transform;
  use std::io;

  #[test]
  fn touchscreen_routes_use_the_named_panels_rotation_and_scale() -> io::Result<()> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(specs) = desktop.virtual_specs(&[Size {
      width: 320,
      height: 200,
    }]);
    desktop.set_outputs(&specs)?;
    let scale = console_compositor_core::output::DisplayScale::from_percent(125)
      .map_err(|fault| io::Error::other(format!("{fault:?}")))?;
    let Ok(()) = desktop.request_output_settings(OutputSettings {
      per_output: BTreeMap::from([(
        "CONSOLE-2".to_owned(),
        OutputPreference {
          scale: Some(scale),
          transform: Transform::Degrees90,
          ..OutputPreference::default()
        },
      )]),
      ..OutputSettings::default()
    });
    let Ok(()) = desktop.configure_touchscreens(BTreeMap::from([
      (
        "screen".to_owned(),
        TouchscreenRoute::Output("CONSOLE-2".to_owned()),
      ),
      ("pad".to_owned(), TouchscreenRoute::Disabled),
      (
        "missing".to_owned(),
        TouchscreenRoute::Output("absent-output".to_owned()),
      ),
    ]));
    let share = Point { x: 0.25, y: 0.75 };
    assert_eq!(
      desktop.touchscreen_at(Some("screen"), share),
      Ok(Some(Point { x: 840.0, y: 64.0 }))
    );
    assert_eq!(
      desktop.touchscreen_at(None, share),
      Ok(Some(Point { x: 200.0, y: 360.0 }))
    );
    assert_eq!(desktop.touchscreen_at(Some("pad"), share), Ok(None));
    assert_eq!(desktop.touchscreen_at(Some("missing"), share), Ok(None));

    Ok(())
  }
}
