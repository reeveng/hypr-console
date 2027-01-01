//! Suspend-to-idle for the emulated Q35 fixed power button. The only active
//! work is draining input and polling wake status on local timer interrupts.
//! RAM, controller queues and the monotonic timer stay powered throughout.
use super::{Action, Machine, Never, Root, Session, SessionFiles, input, line};
use crate::{
  display::{self, FirmwareDisplay},
  virtio::{LocalDeviceAccess, Ports, Register},
};
use console_core_state_machine::portable::Effect;
use console_program_contract::configuration::Error;

mod idle;

pub(super) use idle::Power;
use idle::{Event, Host, Route};

#[doc = "Q35 PM1 status and enable words. Only touch these after checking the FADT."]
const PM1: Ports = Ports(0x600);
const BUTTON: u32 = 1 << 8;

impl Power {
  pub(super) fn discover(root: Option<Root>, machine: Machine) -> Result<Self, Never> {
    let table = match (root, machine) {
      (Some(table), Machine::Virtual) => table,
      (None, _) | (Some(_), Machine::Physical) => return Ok(Self::Unavailable),
    };

    match crate::acpi::q35_power_button(table) {
      Ok(Some(())) => {
        let Ok(mask) = LocalDeviceAccess::run(PM1.read(Register::PM1_ENABLE));
        let Ok(()) = LocalDeviceAccess::run(PM1.write(Register::PM1_ENABLE, mask | BUTTON));
        Ok(Self::Awake)
      }
      Ok(None) => Ok(Self::Unavailable),
      Err(_bad_table) => Ok(Self::Unavailable),
    }
  }

  fn poll(self, turn: &input::Turn) -> Result<Event, Never> {
    let event = match turn {
      input::Turn::Idle => Event::Idle,
      input::Turn::Key { .. } | input::Turn::Tap(_) => Event::Input,
    };

    match self {
      Self::Unavailable => Ok(event),
      Self::Awake | Self::Suspended => poll_button(event),
    }
  }
}

#[doc = "PM1 status is write-one-to-clear. Acknowledge only the button, leaving other pending events to their owners."]
fn poll_button(otherwise: Event) -> Result<Event, Never> {
  let Ok(status) = LocalDeviceAccess::run(PM1.read(Register::PM1_STATUS));

  match status & BUTTON {
    0 => Ok(otherwise),
    _ => {
      let Ok(()) = LocalDeviceAccess::run(PM1.write(Register::PM1_STATUS, BUTTON));
      Ok(Event::Button)
    }
  }
}

impl<S: SessionFiles> Host for Session<'_, S> {
  type Failure = Error;

  fn lock_seat(&mut self) -> Result<(), Error> {
    self.runtime.configuration.seat().lock()
  }

  fn cover(&mut self) -> Result<(), Never> {
    let Ok(seat) = self.runtime.configuration.seat().state();
    let Ok(()) = self.link.accounting.suspend(seat);
    let Ok(()) = self.cover_session();
    line(format_args!("Suspended to idle. Power button to wake"))
  }

  fn denied(&mut self) -> Result<(), Never> {
    line(format_args!("Sleep unavailable"))
  }

  fn wait(&mut self) -> Result<(), Never> {
    self.wait_for_input()
  }

  fn wake(&mut self) -> Result<(), Never> {
    let Ok(()) = self.access.wake();
    let Ok(()) = FirmwareDisplay::run(display::reset());
    self.welcome()
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn suspend(&mut self) -> Result<Option<Action>, Never> {
    self.route_power(Event::Sleep)
  }

  pub(super) fn power_event(&mut self, turn: &input::Turn) -> Result<Option<Action>, Never> {
    let Ok(event) = self.power.poll(turn);
    self.route_power(event)
  }

  fn route_power(&mut self, event: Event) -> Result<Option<Action>, Never> {
    let Ok(seat) = self.runtime.configuration.seat().state();
    let Ok((power, route)) = self.power.dispatch(seat, event).run(self);
    self.power = power;
    Ok(match route {
      Route::Forward => None,
      Route::Consumed => Some(Action::Continue),
      Route::Exit => Some(Action::Exit),
    })
  }
}
