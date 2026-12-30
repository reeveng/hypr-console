//! Two per-seat display preferences. The saved intensity changes pixel
//! values. It cannot change a physical backlight.
use super::shortcuts::DisplayChange;
use super::{Never, Session, SessionFiles, launcher, line};
use crate::display::{self, FirmwareDisplay};
use console_operating_system_consoleos::display::Appearance;
use console_program_contract::configuration::{Error, File};

pub(crate) trait Preferences {
  fn appearance(&mut self) -> Result<Settings, Error>;

  fn set_appearance(&mut self, value: Settings) -> Result<(), Error>;
}

#[derive(Clone, Copy)]
pub(crate) struct Settings(Appearance);

pub(crate) const DEFAULT: Settings = Settings(Appearance::DEFAULT);

impl Settings {
  pub(crate) fn read(record: &mut impl File) -> Result<Self, Error> {
    let stored = record.read::<2>()?;

    match stored {
      None => Ok(DEFAULT),
      Some(bytes) => Appearance::try_from(bytes)
        .map(Self)
        .map_err(|_invalid| Error::InvalidData),
    }
  }

  pub(crate) fn bytes(self) -> Result<[u8; 2], Never> {
    Ok(<[u8; 2]>::from(self.0))
  }

  fn change(self, change: DisplayChange) -> Result<Option<Self>, Error> {
    let Ok([size, level]) = self.bytes();
    let next = match (change, size, level) {
      (DisplayChange::TextSize, 1, _) => [2, level],
      (DisplayChange::TextSize, 2, _) => [1, level],
      (DisplayChange::Intensity, _, 100) => [size, 50],
      (DisplayChange::Intensity, _, 50) => [size, 100],
      _ => return Ok(None),
    };
    Appearance::try_from(next)
      .map(Self)
      .map(Some)
      .map_err(|_invalid| Error::InvalidData)
  }

  pub(super) fn apply(self) -> Result<(), Never> {
    match FirmwareDisplay::run(display::appearance(self.0)) {
      Ok(()) => Ok(()),
      Err(fault) => line(format_args!("Display settings unavailable ({fault:?})")),
    }
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn restore_appearance(&mut self) -> Result<(), Never> {
    match self.runtime.configuration.appearance() {
      Ok(value) => value.apply(),
      Err(fault) => {
        let Ok(()) = line(format_args!("Using default display settings ({fault})"));
        DEFAULT.apply()
      }
    }
  }

  #[doc = "Preview immediately, then restore confirmed settings if publication fails."]
  pub(super) fn change_display(&mut self, change: DisplayChange) -> Result<(), Never> {
    let next = match self
      .runtime
      .configuration
      .appearance()
      .and_then(|current| current.change(change))
    {
      Ok(Some(next)) => next,
      Ok(None) => return Ok(()),
      Err(fault) => return line(format_args!("Display preferences unavailable ({fault})")),
    };

    let Ok(()) = next.apply();
    let Ok(()) = launcher(self.runtime.state.calculator);
    let Ok([size, intensity]) = next.bytes();
    let message = format_args!("Text {size}x | Intensity {intensity}%");
    let Ok(()) = FirmwareDisplay::run(display::print(message));

    match &mut self.viewer {
      Some(viewer) => {
        let Ok(()) = viewer.publish();
      }
      None => {}
    }

    match self.runtime.configuration.set_appearance(next) {
      Ok(()) => Ok(()),
      Err(fault) => {
        match &mut self.viewer {
          Some(viewer) => {
            let Ok(()) = viewer.begin();
          }
          None => {}
        }

        let Ok(()) = self.restore_appearance();
        let Ok(()) = launcher(self.runtime.state.calculator);
        line(format_args!("Display preferences unconfirmed ({fault})"))
      }
    }
  }
}
