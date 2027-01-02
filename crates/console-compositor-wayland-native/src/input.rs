//! Decode evdev reports and apply their completed changes to the Wayland seat.

use console_compositor_core::input::{Input, Press, Scroll};
use console_compositor_wayland_desktop::desktop::Desktop;
use console_compositor_wayland_seat::evdev_key;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract, checked_in};
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic, ElapsedTime};
use console_device_preferences::input::CapsLock;
use console_input_event_devices::codes::{EventType, RelativeAxisCode, SynchronizationCode};
use console_input_event_devices::event::{InputEvent, TimedEvent};
use console_input_event_devices::keys::KeyCode;
use console_operating_system::input::Device;
use console_operating_system::input::Effect;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;

mod motion;
mod touch;
mod touchpad;

pub struct EventNode {
  device: Device,
  clock: EventClock,
  reports: Option<Reports>,
  touch: Option<touch::TouchInput>,
  #[cfg(feature = "kms")]
  lease: Option<console_operating_system::kms::DeviceLease>,
}

#[doc = "Preserve kernel sample spacing while bounding timestamps by the monotonic session clock."]
#[derive(Default)]
struct EventClock {
  previous: Option<Duration>,
  delivered: Duration,
}

impl EventClock {
  fn observe(
    &mut self,
    timestamp: Duration,
    newest: Duration,
    now: Duration,
  ) -> Result<Duration, Never> {
    let age = newest.time_since_or_zero(timestamp);
    let anchor = now.time_since_or_zero(age);
    let last = self.previous.replace(timestamp);
    let span = last.and_then(|before| timestamp.checked_sub(before));
    let estimate = match span {
      Some(interval) => {
        let predicted = self.delivered.within_limits_add(interval);
        let lag = anchor.time_since_or_zero(predicted);

        match checked_in(lag, ..=Duration::from_millis(80)) {
          Ok(_) => predicted.min(anchor),
          Err(_clock_jump) => anchor,
        }
      }
      None => anchor,
    };
    self.delivered = self.delivered.max(estimate);
    Ok(self.delivered)
  }
}

pub enum TouchSupport {
  Available,
  Unavailable,
}

impl EventNode {
  pub fn from_device(device: Device, id: u64) -> io::Result<Option<Self>> {
    let Ok(capabilities) = Capabilities::from_device(&device);
    let touch = match touch::TouchInput::open(id, &device) {
      Ok(touch) => touch,
      Err(fault) => {
        console_core_logging::debug!(
          "could not initialize touch axes on {}: {fault}",
          device.path.display()
        );
        None
      }
    };

    match (&capabilities, &touch) {
      (None, None) => return Ok(None),
      (Some(_), _) | (_, Some(_)) => {}
    }

    Device::nonblocking().run(&mut &device)?;
    let reports = capabilities.map(|supported| {
      let Ok(mut reader) = Reports::new(supported);

      match &mut reader.pad {
        Some(pad) => {
          let Ok(()) = pad.calibrate(&device);
        }
        None => {}
      }

      reader
    });

    Ok(Some(Self {
      device,
      clock: EventClock::default(),
      reports,
      touch,
      #[cfg(feature = "kms")]
      lease: None,
    }))
  }

  #[cfg(feature = "kms")]
  pub fn from_session(
    device: Device,
    grant: console_operating_system::kms::DeviceLease,
    id: u64,
  ) -> io::Result<Option<Self>> {
    let node = Self::from_device(device, id)?;

    Ok(node.map(|mut node_2| {
      node_2.lease = Some(grant);
      node_2
    }))
  }

  #[must_use]
  pub fn path(&self) -> core::result::Result<&Path, console_core_never::Never> {
    Ok(&self.device.path)
  }

  #[must_use]
  pub fn capabilities(
    &self,
  ) -> core::result::Result<Option<Capabilities>, console_core_never::Never> {
    Ok(self.reports.as_ref().map(|reports| reports.capabilities))
  }

  pub fn touch_support(&self) -> Result<TouchSupport, Never> {
    Ok(
      self
        .touch
        .as_ref()
        .map_or(TouchSupport::Unavailable, |_| TouchSupport::Available),
    )
  }

  pub fn read(
    &mut self,
    elapsed: Duration,
    seat: &mut PhysicalSeat,
    desktop: &mut Desktop,
  ) -> io::Result<()> {
    let events = match Device::read_timed_events().run(&mut self.device) {
      Ok(events) => events,
      Err(fault) => {
        return match fault.kind() {
          io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(()),
          _ => Err(fault),
        };
      }
    };

    let newest = match events.last() {
      Some(last) => last.timestamp,
      None => return Ok(()),
    };

    for TimedEvent { timestamp, event } in events {
      let Ok(sample) = self.clock.observe(timestamp, newest, elapsed);
      let Ok(time) = crate::time(sample);
      let Ok(()) = self.read_on_events(desktop, time, event);

      match &mut self.reports {
        Some(reports) => {
          let Ok(()) = reports.process(event, sample, seat, desktop);
        }
        None => {}
      }
    }

    Ok(())
  }

  fn read_on_events(
    &mut self,
    desktop: &mut Desktop,
    time: u32,
    event: InputEvent,
  ) -> core::result::Result<(), Never> {
    match self.touch.as_mut() {
      Some(touch) => {
        let Ok(()) = touch.advance(&self.device, event, time, desktop);
      }
      None => {}
    }

    Ok(())
  }

  pub fn release(
    &mut self,
    elapsed: Duration,
    seat: &mut PhysicalSeat,
    desktop: &mut Desktop,
  ) -> Result<(), Never> {
    match self.touch.as_ref() {
      Some(touch) => {
        let Ok(time) = crate::time(elapsed);
        let Ok(()) = touch.cancel(time, desktop);
      }
      None => {}
    }

    match self.reports.as_mut() {
      Some(reports) => {
        let Ok(release) = reports.release();
        let Ok(()) = reports.deliver(release, elapsed, seat, desktop);
      }
      None => {}
    }

    Ok(())
  }
}

impl AsFd for EventNode {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.device.as_fd()
  }
}

#[derive(Clone, Copy)]
pub enum Capabilities {
  Keyboard,
  Hotkeys,
  Pointer,
  Touchpad,
  KeyboardAndPointer,
}

impl Capabilities {
  #[must_use]
  fn from_device(device: &Device) -> Result<Option<Self>, Never> {
    let keyboard = [&KeyCode::KEY_A, &KeyCode::KEY_ENTER]
      .into_iter()
      .all(|needle| device.keys.contains(needle));
    let relative = [&RelativeAxisCode::REL_X, &RelativeAxisCode::REL_Y]
      .into_iter()
      .all(|needle| device.relative_axes.contains(needle));
    let pointer = (relative, device.keys.contains(&KeyCode::BTN_LEFT)) == (true, true);

    Ok(match (keyboard, pointer) {
      (true, false) => Some(Self::Keyboard),
      (false, true) => Some(Self::Pointer),
      (true, true) => Some(Self::KeyboardAndPointer),
      (false, false) => {
        let Ok(pad) =
          touchpad::recognize(&device.properties, &device.keys, &device.absolute_axes);
        match pad {
          Some(pad) => Some(pad),
          None => return Self::hotkeys(&device.keys),
        }
      }
    })
  }

  /// ACPI Video Bus and laptop extra buttons have no typing keys. Retain
  /// only devices with a supported control and admit only those keys.
  fn hotkeys(keys: &[KeyCode]) -> Result<Option<Self>, Never> {
    Ok(keys.iter().find_map(|&key| {
      let Ok(control) = Control::hotkey(key);
      control.map(|_| Self::Hotkeys)
    }))
  }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Control {
  Key(u16),
  Button(u16),
}

impl Control {
  fn hotkey(key: KeyCode) -> Result<Option<Self>, Never> {
    Ok(match key {
      KeyCode::KEY_BRIGHTNESSUP
      | KeyCode::KEY_BRIGHTNESSDOWN
      | KeyCode::KEY_VOLUMEUP
      | KeyCode::KEY_VOLUMEDOWN
      | KeyCode::KEY_MUTE
      | KeyCode::KEY_MICMUTE
      | KeyCode::KEY_NEXTSONG
      | KeyCode::KEY_PREVIOUSSONG
      | KeyCode::KEY_PLAYPAUSE
      | KeyCode::KEY_STOPCD
      | KeyCode::KEY_TOUCHPAD_TOGGLE
      | KeyCode::KEY_SWITCHVIDEOMODE
      | KeyCode::KEY_CALC
      | KeyCode::KEY_SELECTIVE_SCREENSHOT
      | KeyCode::KEY_PERFORMANCE => Some(Self::Key(key.0)),
      _ => None,
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
  control: Control,
  press: Press,
}

#[derive(Default)]
pub struct Report {
  motion: Point<i32>,
  scroll: Point<i32>,
  finger: Option<Scroll>,
  changes: Vec<Change>,
}

enum Phase {
  Reading(Report),
  Discarding,
}

pub struct Reports {
  capabilities: Capabilities,
  pad: Option<touchpad::Touchpad>,
  motion: motion::Motion,
  phase: Phase,
  held: BTreeSet<Control>,
  caps_lock: CapsLock,
}

impl Reports {
  #[must_use]
  pub fn new(
    capabilities: Capabilities,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let pad = match capabilities {
      Capabilities::Touchpad => Some(touchpad::Touchpad::default()),
      Capabilities::Keyboard
      | Capabilities::Hotkeys
      | Capabilities::Pointer
      | Capabilities::KeyboardAndPointer => None,
    };
    Ok(Self {
      capabilities,
      pad,
      motion: motion::Motion::default(),
      phase: Phase::Reading(Report::default()),
      held: BTreeSet::new(),
      caps_lock: CapsLock::Default,
    })
  }

  pub fn advance(
    &mut self,
    event: InputEvent,
    elapsed: Duration,
  ) -> core::result::Result<Option<Report>, console_core_never::Never> {
    match (event.kind, SynchronizationCode(event.code)) {
      (EventType::SYNCHRONIZATION, SynchronizationCode::SYN_DROPPED) => {
        self.phase = Phase::Discarding;

        let Ok(release) = self.release();
        Ok(Some(release))
      }
      (EventType::SYNCHRONIZATION, SynchronizationCode::SYN_REPORT) => self.finish(elapsed),
      _ => {
        let Ok(()) = self.sample(event);
        Ok(None)
      }
    }
  }

  fn finish(&mut self, elapsed: Duration) -> Result<Option<Report>, Never> {
    let mut report = match std::mem::replace(&mut self.phase, Phase::Reading(Report::default())) {
      Phase::Reading(report) => report,
      Phase::Discarding => return Ok(None),
    };

    match self.pad.as_mut() {
      Some(pad) => {
        let Ok(()) = pad.finish(elapsed, &self.held, &mut report);
        let Ok(()) = pad.reset_motion_if_inactive(&mut self.motion);
      }
      None => {}
    }

    let Ok(()) = Self::track_changes(&mut self.held, &mut report);
    Ok(Some(report))
  }

  /// Keep the raw keys distinct on each device. The seat counts the mapped
  /// keys across devices so releasing Caps cannot release a held Super key.
  fn map_caps_lock(&mut self, report: &mut Report, preference: CapsLock) -> Result<(), Never> {
    for change in &mut report.changes {
      const CAPS: Control = Control::Key(KeyCode::KEY_CAPSLOCK.0);
      match change.control {
        CAPS => {}
        Control::Button(_) | Control::Key(_) => continue,
      }

      match change.press {
        Press::Down => self.caps_lock = preference,
        Press::Up => {}
      }

      match self.caps_lock {
        CapsLock::Super => change.control = Control::Key(KeyCode::KEY_LEFTMETA.0),
        CapsLock::Default => {}
      }
    }

    Ok(())
  }

  fn track_changes(held: &mut BTreeSet<Control>, report: &mut Report) -> Result<(), Never> {
    report.changes.retain(move |change| match change.press {
      Press::Down => held.insert(change.control),
      Press::Up => held.remove(&change.control),
    });

    Ok(())
  }

  fn sample(&mut self, event: InputEvent) -> Result<(), Never> {
    let report = match &mut self.phase {
      Phase::Reading(matched_report) => matched_report,
      Phase::Discarding => return Ok(()),
    };

    match self.pad.as_mut() {
      Some(pad) => {
        let Ok(()) = pad.observe(event);
      }
      None => {}
    }

    Self::decode(event, report, self.capabilities)
  }

  fn decode(
    event: InputEvent,
    report: &mut Report,
    capabilities: Capabilities,
  ) -> Result<(), Never> {
    match (event.kind, capabilities) {
      (EventType::RELATIVE, Capabilities::Pointer | Capabilities::KeyboardAndPointer) => {
        let Ok(()) = Self::advance_for_relative(event, report);
      }
      (EventType::KEY, _) => {
        let Ok(()) = Self::advance_for_capabilities(event, report, capabilities);
      }
      _ => {}
    }

    Ok(())
  }

  fn advance_for_relative(
    event: InputEvent,
    report: &mut Report,
  ) -> core::result::Result<(), Never> {
    match RelativeAxisCode(event.code) {
      RelativeAxisCode::REL_X => report.motion.x = report.motion.x.within_limits_add(event.value),
      RelativeAxisCode::REL_Y => report.motion.y = report.motion.y.within_limits_add(event.value),
      RelativeAxisCode::REL_HWHEEL => {
        report.scroll.x = report.scroll.x.within_limits_add(event.value)
      }
      RelativeAxisCode::REL_WHEEL => {
        report.scroll.y = report.scroll.y.within_limits_subtract(event.value)
      }
      _ => {}
    }

    Ok(())
  }

  fn advance_for_capabilities(
    event: InputEvent,
    report: &mut Report,
    capabilities: Capabilities,
  ) -> core::result::Result<(), Never> {
    let control = match (KeyCode(event.code), capabilities) {
      (
        KeyCode::BTN_LEFT
        | KeyCode::BTN_RIGHT
        | KeyCode::BTN_MIDDLE
        | KeyCode::BTN_SIDE
        | KeyCode::BTN_EXTRA
        | KeyCode::BTN_FORWARD
        | KeyCode::BTN_BACK
        | KeyCode::BTN_TASK,
        Capabilities::Pointer | Capabilities::Touchpad | Capabilities::KeyboardAndPointer,
      ) => Some(Control::Button(event.code)),
      (
        KeyCode(0..=0xff | 0x160..=0x1ff),
        Capabilities::Keyboard | Capabilities::KeyboardAndPointer,
      ) => Some(Control::Key(event.code)),
      (
        key,
        Capabilities::Hotkeys | Capabilities::Keyboard | Capabilities::KeyboardAndPointer,
      ) => {
        let Ok(control) = Control::hotkey(key);
        control
      }
      _ => None,
    };

    match (control, event.value) {
      (Some(control_2), value @ (0 | 1)) => report.changes.push(Change {
        control: control_2,
        press: Press::from(value == 1),
      }),
      _ => {}
    }

    Ok(())
  }

  pub fn release(&mut self) -> core::result::Result<Report, console_core_never::Never> {
    self.motion = motion::Motion::default();
    let finger = match self.pad.as_mut() {
      Some(pad) => {
        let Ok(stop) = pad.release();
        stop
      }
      None => None,
    };

    Ok(Report {
      finger,
      changes: std::mem::take(&mut self.held)
        .into_iter()
        .map(|control| Change {
          control,
          press: Press::Up,
        })
        .collect(),
      ..Report::default()
    })
  }
}

#[derive(Default)]
pub struct PhysicalSeat {
  held: BTreeMap<Control, u64>,
}

impl Reports {
  fn process(
    &mut self,
    event: InputEvent,
    sample: Duration,
    seat: &mut PhysicalSeat,
    desktop: &mut Desktop,
  ) -> Result<(), Never> {
    let Ok(advance) = self.advance(event, sample);

    match advance {
      Some(report) => self.deliver(report, sample, seat, desktop),
      None => Ok(()),
    }
  }

  #[doc = "Motion already hit-tests. Keys and button releases can change grabs before the next report."]
  fn deliver(
    &mut self,
    mut report: Report,
    elapsed: Duration,
    seat: &mut PhysicalSeat,
    desktop: &mut Desktop,
  ) -> Result<(), Never> {
    let Ok(time) = crate::time(elapsed);
    let Ok(preference) = desktop.input_preferences();
    let Ok(()) = self.map_caps_lock(&mut report, preference.caps_lock);
    match report.motion {
      Point { x: 0, y: 0 } => {}
      raw => {
        let units = match &self.pad {
          Some(pad) => pad.units.0,
          None => Point { x: 1.0, y: 1.0 },
        };
        let Ok((movement, relative)) =
          self
            .motion
            .translate(raw, units, elapsed, preference.pointer);
        match movement {
          Point { x: 0, y: 0 } => {}
          delta => {
            let Ok(()) = desktop.input(Input::PointerBy(delta), time);
          }
        }
        let Ok(()) = desktop.input(Input::RelativeMotion(relative), time);
      }
    }

    if let Some(scroll) = report.finger {
      let Ok(()) = desktop.input(Input::Scroll(scroll), time);
    }

    let Ok(()) = seat.buttons_and_keys(&report.changes, time, desktop);

    match report.scroll {
      Point { x: 0, y: 0 } => {}
      scroll => {
        let Ok(()) = desktop.input(Input::Scroll(Scroll::Steps(scroll)), time);
      }
    }

    match report.changes.as_slice() {
      [] => Ok(()),
      [_, ..] => desktop.refresh_focus(time),
    }
  }
}

impl PhysicalSeat {
  fn buttons_and_keys(
    &mut self,
    changes: &[Change],
    time: u32,
    desktop: &mut Desktop,
  ) -> Result<(), Never> {
    for change in changes {
      let total = self.held.entry(change.control).or_default();
      let previous = *total;
      *total = match change.press {
        Press::Down => total.within_limits_add(1),
        Press::Up => total.within_limits_subtract(1),
      };

      match (previous, *total) {
        (0, 0) | (1.., 1..) => continue,
        (0, 1..) => {}
        (1.., 0) => {
          let _removed = self.held.remove(&change.control);
        }
      }

      let press = change.press;
      let input = match change.control {
        Control::Key(code) => {
          let Ok(input) = evdev_key(code, press);
          input
        }
        Control::Button(code) => Input::Button { code, press },
      };
      let Ok(()) = desktop.input(input, time);
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn event_spacing_survives_batching_delayed_reads_and_clock_changes() {
    let mut clock = EventClock::default();
    let ms = Duration::from_millis;

    for (timestamp, newest, now, expected) in [
      (1000, 1008, 20, 12),
      (1008, 1008, 20, 20),
      (1016, 1016, 39, 28),
      (1024, 1024, 40, 36),
      (10, 10, 45, 45),
      (5000, 5000, 50, 50),
      (5001, 5001, 200, 200),
    ] {
      assert_eq!(
        clock.observe(ms(timestamp), ms(newest), ms(now)),
        Ok(ms(expected))
      );
    }
  }

  #[test]
  fn native_motion_uses_the_current_settings_and_keeps_each_devices_fraction_separate()
  -> Result<(), console_device_preferences::input::InvalidSpeed> {
    use console_compositor_wayland_desktop::desktop::{InputPreferences, OUTPUT};
    use console_device_preferences::input::{Acceleration, Pointer, Speed};

    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(()) = desktop.use_host_seat();
    let Ok(display) = desktop.primary_display();
    let Ok(()) = desktop.input(Input::PointerAt(Point { x: 10, y: 20 }), 0);
    let mut seat = PhysicalSeat::default();
    let Ok(mut mouse) = Reports::new(Capabilities::Pointer);
    let Ok(mut other) = Reports::new(Capabilities::Pointer);
    let mut move_once = |device: &mut Reports,
                         speed,
                         expected|
     -> Result<(), console_device_preferences::input::InvalidSpeed> {
      let speed = Speed::new(speed)?;
      let Ok(()) = desktop.set_input_preferences(InputPreferences {
        pointer: Pointer {
          speed,
          acceleration: Acceleration::Flat,
        },
        ..InputPreferences::default()
      });
      let report = Report {
        motion: Point { x: 1, y: 0 },
        ..Report::default()
      };
      let Ok(()) = device.deliver(report, Duration::from_millis(8), &mut seat, &mut desktop);
      assert_eq!(
        desktop.cursor_on(display),
        Ok(Some(Point { x: expected, y: 20 }))
      );
      Ok(())
    };

    move_once(&mut mouse, -100, 10)?;
    move_once(&mut other, -100, 10)?;
    move_once(&mut mouse, -100, 11)?;
    move_once(&mut mouse, 100, 13)
  }

  #[test]
  fn laptop_hotkey_nodes_deliver_only_their_hardware_controls() -> Result<(), &'static str> {
    for key in [
      KeyCode::KEY_BRIGHTNESSDOWN,
      KeyCode::KEY_BRIGHTNESSUP,
      KeyCode::KEY_MICMUTE,
      KeyCode::KEY_SWITCHVIDEOMODE,
      KeyCode::KEY_TOUCHPAD_TOGGLE,
      KeyCode::KEY_SELECTIVE_SCREENSHOT,
      KeyCode::KEY_PERFORMANCE,
    ] {
      let Ok(supported) = Capabilities::hotkeys(&[key]);
      let Ok(mut node) = Reports::new(supported.ok_or("missing hotkey device")?);
      for (value, press) in [(1, Press::Down), (0, Press::Up)] {
        for sample in [
          KeyCode::KEY_A,
          KeyCode::KEY_LEFTCTRL,
          KeyCode::KEY_POWER,
          key,
        ] {
          let Ok(partial) = node.advance(
            InputEvent {
              kind: EventType::KEY,
              code: sample.0,
              value,
            },
            Duration::ZERO,
          );
          assert!(partial.is_none());
        }
        let Ok(report) = node.advance(InputEvent::REPORT, Duration::ZERO);
        assert_eq!(
          report.ok_or("missing report")?.changes,
          [Change {
            control: Control::Key(key.0),
            press
          }]
        );
      }
    }
    assert!(matches!(
      Capabilities::hotkeys(&[KeyCode::KEY_POWER, KeyCode::KEY_SLEEP]),
      Ok(None)
    ));
    Ok(())
  }

  #[test]
  fn caps_uses_the_preference_at_press_even_on_device_loss() {
    let Ok(mut reports) = Reports::new(Capabilities::Keyboard);

    for (setting, code) in [
      (CapsLock::Super, KeyCode::KEY_LEFTMETA),
      (CapsLock::Default, KeyCode::KEY_CAPSLOCK),
    ] {
      let mut down = Report::default();
      let Ok(()) = Reports::decode(
        InputEvent {
          kind: EventType::KEY,
          code: KeyCode::KEY_CAPSLOCK.0,
          value: 1,
        },
        &mut down,
        Capabilities::Keyboard,
      );
      let Ok(()) = Reports::track_changes(&mut reports.held, &mut down);
      let Ok(()) = reports.map_caps_lock(&mut down, setting);
      let Ok(mut up) = reports.release();
      let Ok(()) = reports.map_caps_lock(&mut up, CapsLock::Default);
      let control = Control::Key(code.0);
      assert_eq!(
        down.changes,
        [Change {
          control,
          press: Press::Down
        }]
      );
      assert_eq!(
        up.changes,
        [Change {
          control,
          press: Press::Up
        }]
      );
    }
  }

  #[test]
  fn a_lost_report_releases_held_keys_and_discards_partial_input() {
    let Ok(mut reports) = Reports::new(Capabilities::KeyboardAndPointer);
    let press = InputEvent {
      kind: EventType::KEY,
      code: KeyCode::KEY_A.0,
      value: 1,
    };
    let boundary = InputEvent {
      kind: EventType::SYNCHRONIZATION,
      code: SynchronizationCode::SYN_REPORT.0,
      value: 0,
    };
    let lost = InputEvent {
      code: SynchronizationCode::SYN_DROPPED.0,
      ..boundary
    };

    for (event, expected) in [
      (press, None),
      (boundary, Some(Press::Down)),
      (press, None),
      (lost, Some(Press::Up)),
      (press, None),
      (boundary, None),
      (press, None),
      (boundary, Some(Press::Down)),
    ] {
      let Ok(observed) = reports.advance(event, Duration::ZERO);
      let changes = expected.map(|state| {
        vec![Change {
          control: Control::Key(KeyCode::KEY_A.0),
          press: state,
        }]
      });
      assert_eq!(observed.map(|report| report.changes), changes);
    }
  }
}
