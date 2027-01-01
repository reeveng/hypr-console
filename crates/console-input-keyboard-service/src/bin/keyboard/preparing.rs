//! Prepare the first keyboard frame while the resident service is hidden.
//! Only an opening with the same layout, input state, size, and scale can use
//! the worker's pixels. A slow worker or a changed display uses live drawing.

use console_core_arithmetic::WithinLimitsMultiply;
use std::io;
use std::sync::mpsc::{Receiver, TryRecvError, TrySendError, sync_channel};

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u32;
use console_core_concurrency::Workers;
use console_core_time::Effect;
use console_draw_painting::text::{FontCatalogue, FontEnvironment};
use console_input_keyboard_service::configuration::Configuration;
use console_operating_system::wayland::buffer::PreparedFrame;
use console_operating_system::wayland::scale::Scale;

use super::KeyboardState;

type KeyboardGeometry = ((u32, u32), Scale);

const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn geometry(
  screen: Option<console_device_screen::Screen>,
  height: u32,
) -> Result<Option<KeyboardGeometry>, Never> {
  let held = match screen {
    Some(output) => output,
    None => return Ok(None),
  };
  let Ok(logical) = held.logical();
  let Ok(steps) = toward_zero_u32((held.scale * f64::from(Scale::WHOLE)).round());
  let Ok(scale) = Scale::of(steps);

  Ok(Some(((logical.width, height), scale)))
}

pub(super) enum Opening {
  None,
  Preparing(Receiver<Ready>),
}

pub(super) struct Ready {
  view: KeyboardState,
  pub(super) pixels: PreparedFrame,
  pub(super) fonts: FontCatalogue,
}

pub(super) struct PaintOpening {
  configuration: Configuration,
  view: KeyboardState,
  device: Size<u32>,
}

impl Opening {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn start<Dependency: Workers>(
    configuration: &Configuration,
    view: KeyboardState,
    paint: impl FnOnce(PaintOpening) -> io::Result<Ready> + Send + 'static,
  ) -> impl Effect<Self, Never, Dependency> {
    move |workers: &mut Dependency| Self::start_with(configuration, view, paint, workers)
  }

  fn start_with(
    configuration: &Configuration,
    view: KeyboardState,
    paint: impl FnOnce(PaintOpening) -> io::Result<Ready> + Send + 'static,
    workers: &impl Workers,
  ) -> Result<Self, Never> {
    let Ok(device) = view.scale.device(Size {
      width: view.size.0,
      height: view.size.1,
    });
    let bytes = u64::from(device.width)
      .within_limits_multiply(u64::from(device.height))
      .within_limits_multiply(4);

    match bytes {
      1..=MAX_BYTES => {}
      _ => return Ok(Self::None),
    }

    let opening = PaintOpening {
      configuration: configuration.clone(),
      view,
      device,
    };
    let (returning, ready) = sync_channel(1);
    let started = workers.start("keyboard opening frame".to_owned(), move || {
      let Ok(()) = deliver_opening(paint, opening, returning);
    });

    started_opening(started, ready)
  }

  pub(super) fn take(&mut self, view: KeyboardState) -> Result<Option<Ready>, Never> {
    let receiver = match std::mem::replace(self, Self::None) {
      Self::None => return Ok(None),
      Self::Preparing(ready) => ready,
    };

    Ok(match receiver.try_recv() {
      Ok(prepared) => (prepared.view == view).then_some(prepared),
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
    })
  }
}

fn deliver_opening(
  paint: impl FnOnce(PaintOpening) -> io::Result<Ready>,
  opening: PaintOpening,
  returning: std::sync::mpsc::SyncSender<Ready>,
) -> Result<(), Never> {
  match paint(opening) {
    Ok(prepared) => send_prepared(returning, prepared),
    Err(fault) => {
      console_core_logging::debug!("preparing the keyboard opening: {fault}");

      Ok(())
    }
  }
}

fn send_prepared(
  returning: std::sync::mpsc::SyncSender<Ready>,
  prepared: Ready,
) -> Result<(), Never> {
  match returning.try_send(prepared) {
    Ok(()) => Ok(()),
    Err(TrySendError::Disconnected(stale) | TrySendError::Full(stale)) => {
      drop(stale);

      Ok(())
    }
  }
}

fn started_opening<Worker>(
  started: Result<Worker, impl std::fmt::Display>,
  ready: Receiver<Ready>,
) -> Result<Opening, Never> {
  Ok(match started {
    Ok(_one_shot) => Opening::Preparing(ready),
    Err(fault) => {
      console_core_logging::debug!("starting keyboard preparation: {fault}");

      Opening::None
    }
  })
}

impl PaintOpening {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn paint<Dependency: FontEnvironment>(
    self,
  ) -> impl Effect<Ready, io::Error, Dependency> {
    move |environment: &mut Dependency| {
      let Ok((fonts, painted)) = FontCatalogue::discover_with(|| {
        PreparedFrame::paint(self.device, |pixels| {
          self.view.paint(&self.configuration, pixels, self.device)
        })
      })
      .run(environment);
      let pixels = painted?;

      Ok(Ready {
        view: self.view,
        pixels,
        fonts,
      })
    }
  }
}
