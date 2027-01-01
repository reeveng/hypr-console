//! Decode Linux touch reports and hand the compositor logical coordinates.

use console_compositor_core::input::{Input, Touch, TouchId};
use console_compositor_wayland_desktop::desktop::Desktop;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_input_event_devices::codes::{
  AbsoluteAxisCode, EventType, PropType, SynchronizationCode,
};
use console_input_event_devices::event::InputEvent;
use console_input_event_devices::keys::KeyCode;
use console_input_event_devices::touches::{
  ContactChange, MAX_TOUCH_SLOTS, Multitouch, ScreenTouch, Span, Touchscreen,
};
use console_operating_system::input::{AbsInfo, Device, Effect};
use std::cmp::Ordering;
use std::io;

enum Decoder {
  Single(Touchscreen),
  Multi(Multitouch),
}

struct TouchAxes {
  x: Span,
  y: Span,
}

enum State {
  Reading(Decoder),
  Discarding,
}

pub(super) struct TouchInput {
  device: u64,
  state: State,
}

impl TouchInput {
  pub fn open(id: u64, device: &Device) -> io::Result<Option<Self>> {
    let decoder = Decoder::open(device)?;

    Ok(decoder.map(|decoder_2| Self {
      device: id,
      state: State::Reading(decoder_2),
    }))
  }

  pub fn advance(
    &mut self,
    device: &Device,
    event: InputEvent,
    time: u32,
    desktop: &mut Desktop,
  ) -> Result<(), Never> {
    match (event.kind, SynchronizationCode(event.code), &mut self.state) {
      (EventType::SYNCHRONIZATION, SynchronizationCode::SYN_DROPPED, _) => {
        self.state = State::Discarding;
        self.cancel(time, desktop)
      }
      (EventType::SYNCHRONIZATION, SynchronizationCode::SYN_REPORT, State::Discarding) => {
        self.advance_for_discarding(device)
      }
      (_, _, State::Reading(decoder)) => {
        let Ok(changes) = decoder.advance(event);

        self.advance_for_reading(device, time, desktop, changes)
      }
      (_, _, State::Discarding) => Ok(()),
    }
  }

  fn advance_for_discarding(&mut self, device: &Device) -> Result<(), Never> {
    match Decoder::open(device) {
      Ok(Some(decoder)) => self.state = State::Reading(decoder),
      Ok(None) => {}
      Err(fault) => {
        console_core_logging::trace!(
          "could not resynchronize touchscreen {}: {fault}",
          self.device
        );
      }
    }

    Ok(())
  }

  fn advance_for_reading(
    &mut self,
    device: &Device,
    time: u32,
    desktop: &mut Desktop,
    changes: Vec<ContactChange>,
  ) -> Result<(), Never> {
    match changes.as_slice() {
      [] => Ok(()),
      [_, ..] => deliver(self.device, device.name.as_deref(), changes, time, desktop),
    }
  }

  pub fn cancel(&self, time: u32, desktop: &mut Desktop) -> Result<(), Never> {
    desktop.input(
      Input::Touch(Touch::Cancel {
        device: self.device,
      }),
      time,
    )
  }
}

impl Decoder {
  fn open(device: &Device) -> io::Result<Option<Self>> {
    let direct = device
      .properties
      .contains(&PropType::DIRECT)
      .then_some(device);
    let touchscreen = match direct {
      Some(attached) => attached,
      None => return Ok(None),
    };
    let mt = [
      AbsoluteAxisCode::ABS_MT_SLOT,
      AbsoluteAxisCode::ABS_MT_TRACKING_ID,
    ]
    .iter()
    .all(|axis| device.absolute_axes.contains(axis));
    let single = device.keys.contains(&KeyCode::BTN_TOUCH);
    let supported = match (mt, single) {
      (false, false) => return Ok(None),
      _ => touchscreen,
    };

    let axes = Device::absolute().run(&mut &*supported)?;
    let axis = |code| {
      axes
        .iter()
        .find(|(axis, _)| *axis == code)
        .map(|(_, info)| info)
    };
    let span = |code| {
      axis(code).and_then(|info| {
        (info.maximum > info.minimum).then_some((
          Span {
            least: info.minimum,
            most: info.maximum,
          },
          info.value,
        ))
      })
    };

    let multi = mt.then(|| {
      (
        span(AbsoluteAxisCode::ABS_MT_POSITION_X),
        span(AbsoluteAxisCode::ABS_MT_POSITION_Y),
        axis(AbsoluteAxisCode::ABS_MT_SLOT),
      )
    });

    match multi {
      Some((Some((across, _)), Some((down, _)), Some(slots))) => {
        let decoder = Self::multitouch(touchscreen, TouchAxes { x: across, y: down }, slots)?;

        match decoder {
          Some(ready) => return Ok(Some(ready)),
          None => {}
        }
      }
      Some(_) | None => {}
    }

    match single.then(|| (span(AbsoluteAxisCode::ABS_X), span(AbsoluteAxisCode::ABS_Y))) {
      Some((Some((across, x)), Some((down, y)))) => {
        let Ok(screen) = Touchscreen::at_position(across, down, Point { x, y });
        Ok(Some(Self::Single(screen)))
      }
      Some(_) | None => Ok(None),
    }
  }

  fn multitouch(device: &Device, axes: TouchAxes, slots: &AbsInfo) -> io::Result<Option<Self>> {
    let last = match (slots.minimum, u16::try_from(slots.maximum)) {
      (0, Ok(maximum)) => match maximum.cmp(&MAX_TOUCH_SLOTS) {
        Ordering::Less => maximum,
        Ordering::Equal | Ordering::Greater => return Ok(None),
      },
      (_, Ok(_slot)) => return Ok(None),
      (_, Err(_outside_slot_range)) => return Ok(None),
    };
    Self::multitouch_touch_slots(device, &axes, slots, last)
  }

  fn multitouch_touch_slots(
    device: &Device,
    axes: &TouchAxes,
    slots: &AbsInfo,
    last: u16,
  ) -> io::Result<Option<Self>> {
    let Ok(count) = index(last.within_limits_add(1));
    let horizontal =
      Device::touch_slots(AbsoluteAxisCode::ABS_MT_POSITION_X).run(&mut &*device)?;
    let vertical = Device::touch_slots(AbsoluteAxisCode::ABS_MT_POSITION_Y).run(&mut &*device)?;
    let positions = horizontal
      .into_iter()
      .zip(vertical)
      .take(count)
      .map(|(x, y)| Point { x, y });
    let Ok(screen) = Multitouch::new(axes.x, axes.y, slots.value, positions);

    Ok(Some(Self::Multi(screen)))
  }

  fn advance(&mut self, event: InputEvent) -> Result<Vec<ContactChange>, Never> {
    Ok(match self {
      Self::Multi(screen) => {
        let Ok(changes) = screen.advance(event);

        match changes {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => ::std::vec::Vec::new(),
        }
      }
      Self::Single(screen) => {
        let Ok(change) = screen.advance(event);

        {
          let Ok(selected_change) = Self::advance_change(change);
          selected_change
        }
      }
    })
  }

  fn advance_change(change: Option<ScreenTouch>) -> Result<Vec<ContactChange>, Never> {
    Ok(
      change
        .into_iter()
        .map(|change_2| match change_2 {
          ScreenTouch::Down(at) => ContactChange::Down { contact: 0, at },
          ScreenTouch::Moved(at) => ContactChange::Motion { contact: 0, at },
          ScreenTouch::Up => ContactChange::Up(0),
        })
        .collect(),
    )
  }
}

fn deliver(
  device: u64,
  name: Option<&str>,
  changes: Vec<ContactChange>,
  time: u32,
  desktop: &mut Desktop,
) -> Result<(), Never> {
  for change in changes {
    let touch = match change {
      ContactChange::Down { contact, at } => {
        let Ok(mapped) = desktop.touchscreen_at(name, at);
        let screen_position = match mapped {
          Some(position) => position,
          None => continue,
        };

        Touch::Down {
          id: TouchId { device, contact },
          at: screen_position,
        }
      }
      ContactChange::Motion { contact, at } => {
        let Ok(mapped) = desktop.touchscreen_at(name, at);
        let screen_position = match mapped {
          Some(position) => position,
          None => continue,
        };

        Touch::Motion {
          id: TouchId { device, contact },
          at: screen_position,
        }
      }
      ContactChange::Up(contact) => Touch::Up(TouchId { device, contact }),
    };
    let Ok(()) = desktop.input(Input::Touch(touch), time);
  }

  desktop.input(Input::Touch(Touch::Frame), time)
}
