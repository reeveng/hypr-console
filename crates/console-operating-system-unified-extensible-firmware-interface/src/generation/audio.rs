//! QEMU Q35 with one Intel 82801AA AC'97 codec. Only PCM out is enabled.
//! Three immutable stereo loops share a single, permanently reserved arena.
//! Changing volume stops the channel before choosing another descriptor list.
use super::{KeyEdge, Machine, Never, Session, SessionFiles, input, line};
use crate::{
  amd_vi,
  display::FirmwareDisplay,
  pci::{self, Function, LocalConfiguration, Master, Scope},
  virtio::{Dma, LocalDeviceAccess, Ports, Register},
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use core::sync::atomic::{Ordering, fence};

const LISTS: u64 = 4096;
const BLOCK: u64 = 8192;
const SIZE: u64 = LISTS + 3 * BLOCK;

mod playback;

use console_core_state_machine::portable::Effect;
use playback::{Level, Output, Playback, Request, Route, Status};

impl Level {
  fn signal(self) -> Result<(u32, i16), Never> {
    Ok(match self {
      Self::Full => (0, 12000),
      Self::Quiet => (1, 3000),
      Self::Muted => (2, 0),
    })
  }
}

struct Unavailable;

struct Device {
  function: Function,
  mixer: Ports,
  engine: Ports,
  base: u32,
}

impl Device {
  fn discover(machine: Machine) -> Result<Self, Unavailable> {
    match machine {
      Machine::Physical => Err(Unavailable),
      Machine::Virtual => Self::virtual_codec(),
    }
  }

  fn locate() -> Result<Function, Unavailable> {
    let found = LocalConfiguration::run(pci::controllers(Scope::VirtualAudio))
      .map_err(|_too_many| Unavailable)?;
    let Ok(mut functions) = found.all();
    let function = match (functions.next(), functions.next()) {
      (Some(only), None) => only,
      (None, _) | (Some(_), Some(_)) => return Err(Unavailable),
    };
    let Ok(id) = function.requester();
    (id.0 == 0x58).then_some(()).ok_or(Unavailable)?;
    Ok(function)
  }

  fn virtual_codec() -> Result<Self, Unavailable> {
    let function = Self::locate()?;
    let (mixer, engine) = Self::ports(function)?;
    let address = amd_vi::reserve(SIZE).map_err(|_exhausted| Unavailable)?;
    let base = dma_base(address)?;
    let mut codec = Self {
      function,
      mixer,
      engine,
      base,
    };
    let Ok(()) = codec.stop();
    initialize(Dma(address), base)?;
    Ok(codec)
  }

  fn ports(function: Function) -> Result<(Ports, Ports), Unavailable> {
    let Ok(first) = LocalConfiguration::run(function.io_bar());
    let mixer = first.ok_or(Unavailable)?;
    let Ok(raw) = LocalConfiguration::run(function.read(0x14));
    let engine = match (raw & 1, u16::try_from(raw & !3)) {
      (1, Ok(base @ 1..)) => base,
      _ => return Err(Unavailable),
    };
    audio_ports((mixer, engine))
  }
}

#[doc = "Aligned 256- and 64-byte windows fit even at the last aligned base. The Q35 fixture requires at least 256 bytes between their bases."]
fn audio_ports((mixer, engine): (u16, u16)) -> Result<(Ports, Ports), Unavailable> {
  match (mixer & 255, engine & 63, mixer.abs_diff(engine)) {
    (0, 0, 256..) => Ok((Ports(mixer), Ports(engine))),
    _ => Err(Unavailable),
  }
}

impl Output for Device {
  fn stop(&mut self) -> Result<(), Never> {
    let Ok(()) = LocalDeviceAccess::run(self.mixer.write(Register::MIXER_MASTER, 0x8000));
    let Ok(()) = LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_CONTROL, 0));
    let Ok(()) = LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_CONTROL, 2));
    let Ok(()) = LocalConfiguration::run(self.function.io_master(Master::Disabled));
    fence(Ordering::SeqCst);
    Ok(())
  }

  fn start(&mut self, level: Level) -> Result<(), Never> {
    let Ok(()) = self.stop();
    let Ok((slot, _peak)) = level.signal();
    let address = self
      .base
      .within_limits_add(slot.within_limits_multiply(256));
    let Ok(()) = LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_LIST, address));
    let Ok(()) = LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_LAST, 31));
    let Ok(()) = LocalDeviceAccess::run(self.mixer.write(Register::MIXER_MASTER, 0));
    let Ok(()) = LocalDeviceAccess::run(self.mixer.write(Register::MIXER_PCM, 0x0808));
    fence(Ordering::SeqCst);
    let Ok(()) = LocalConfiguration::run(self.function.io_master(Master::Enabled));
    let Ok(()) = LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_CONTROL, 1));
    line(format_args!(
      "Calibration 500 Hz {level:?}. Idle sleep inhibited"
    ))
  }

  fn extend(&mut self) -> Result<(), Never> {
    let Ok(current) = LocalDeviceAccess::run(self.engine.read(Register::PLAYBACK_CURRENT));
    let last = current.wrapping_sub(1) & 31;
    LocalDeviceAccess::run(self.engine.write(Register::PLAYBACK_LAST, last))
  }

  fn show(&mut self, status: Status) -> Result<(), Never> {
    use console_application_native_launcher::{
      desktop::{Modal, Paint},
      output::{self, Output},
    };

    match status {
      Status::Deferred => return line(format_args!("Idle sleep deferred during playback")),
      Status::Paused => {}
    }

    let Ok(shown) = FirmwareDisplay.paint(Paint::Modal(Modal::Audio));
    let Ok(()) = output::notice(
      &mut FirmwareDisplay,
      shown,
      format_args!(
        "Space: Play or pause | Left/Right: Volume | M: Mute | S: Idle sleep | Esc: Close"
      ),
    );
    line(format_args!(
      "Calibration 500 Hz paused. Idle sleep allowed"
    ))
  }
}

impl Drop for Device {
  fn drop(&mut self) {
    let Ok(()) = self.stop();
  }
}

fn dma_base(address: u64) -> Result<u32, Unavailable> {
  let end = address.checked_add(SIZE).ok_or(Unavailable)?;
  u32::try_from(end).map_err(|_above_window| Unavailable)?;
  u32::try_from(address).map_err(|_above_window| Unavailable)
}

#[doc = "One 40 ms calibration signal at 500 Hz, sampled at 48 kHz stereo."]
fn initialize(mut memory: Dma, base: u32) -> Result<(), Unavailable> {
  for level in [Level::Full, Level::Quiet, Level::Muted] {
    let Ok((slot, peak)) = level.signal();
    let list = slot.checked_mul(256).ok_or(Unavailable)?;
    let offset = slot.checked_mul(8192).ok_or(Unavailable)?;
    let sample = 4096u32.checked_add(offset).ok_or(Unavailable)?;
    let address = base.checked_add(sample).ok_or(Unavailable)?;

    for descriptor in (0u64..256).step_by(8) {
      let at = u64::from(list).checked_add(descriptor).ok_or(Unavailable)?;
      let size = at.checked_add(4).ok_or(Unavailable)?;
      let Ok(()) = LocalDeviceAccess::run(memory.write(at, address));
      let Ok(()) = LocalDeviceAccess::run(memory.write(size, 3840u32));
    }

    let trough = peak.checked_neg().ok_or(Unavailable)?;

    for frame in 0u64..1920 {
      let value = match frame.rem_euclid(96) {
        0..48 => peak,
        _ => trough,
      };
      let [low, high] = value.to_le_bytes();
      let both = u32::from_le_bytes([low, high, low, high]);
      let position = frame.checked_mul(4).ok_or(Unavailable)?;
      let at = u64::from(sample).checked_add(position).ok_or(Unavailable)?;
      let Ok(()) = LocalDeviceAccess::run(memory.write(at, both));
    }
  }

  Ok(())
}

pub(super) struct Player(Option<(Playback, Device)>);

impl Player {
  pub(super) fn new(machine: Machine) -> Result<Self, Never> {
    let connected = match Device::discover(machine) {
      Ok(device) => Some((Playback::Closed, device)),
      Err(Unavailable) => None,
    };
    Ok(Self(connected))
  }

  fn dispatch(&mut self, request: Request) -> Result<Route, Never> {
    match &mut self.0 {
      Some((playback, device)) => playback.dispatch(request).run(device),
      None => Ok(Route::Forward),
    }
  }

  pub(super) fn close(&mut self) -> Result<(), Never> {
    let Ok(_) = self.dispatch(Request::Close);
    Ok(())
  }

  pub(super) fn open(&mut self) -> Result<(), Never> {
    match &mut self.0 {
      None => line(format_args!("PCM device unavailable")),
      Some((playback, device)) => {
        let Ok(_) = playback.dispatch(Request::Open).run(device);
        Ok(())
      }
    }
  }

  pub(super) fn tick(&mut self) -> Result<(), Never> {
    let Ok(_) = self.dispatch(Request::Tick);
    Ok(())
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn playback(&mut self, turn: &input::Turn) -> Result<Option<input::Action>, Never> {
    let Ok(request) = playback_request(turn);
    let Ok(route) = self.player.dispatch(request);

    match route {
      Route::Forward => Ok(None),
      Route::Consumed => Ok(Some(input::Action::Continue)),
      Route::Restore => {
        let Ok(()) = self.restore_workspace();
        Ok(Some(input::Action::Continue))
      }
      Route::Suspend => self.suspend(),
    }
  }
}

fn playback_request(turn: &input::Turn) -> Result<Request, Never> {
  Ok(match turn {
    input::Turn::Key {
      edge: KeyEdge::Press,
      code: super::ESCAPE,
      ..
    } => Request::Escape,
    input::Turn::Key {
      edge: KeyEdge::Press,
      code,
      ..
    } => Request::Press(*code),
    input::Turn::Key {
      edge: KeyEdge::Release,
      ..
    }
    | input::Turn::Tap(_)
    | input::Turn::Idle => Request::Other,
  })
}
