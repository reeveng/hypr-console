//! What this desktop opens things with.
//!
//! Which browser a link means and which engine a question is asked of. Both
//! used to be written into a program. A setting no one can reach is a setting
//! someone has to be asked to change, and there is no one to ask on a machine
//! with one person on it.
//!
//! The browser is xdg-settings', because every program on the machine asks
//! that and a second copy here would be a second answer. The engine has no
//! such place, so it is kept in `console-device-preferences` with the other settings no
//! one else owns.

pub mod browsers;
pub mod clock;
pub mod editors;
pub mod engines;
pub mod keyboard;
pub mod opening;
pub mod policies;

use console_device_applications::{DesktopFiles, LocalDesktopFiles};
use console_operating_system_atomic_writes::Effect;
use console_device_external_programs::{LocalPrograms, Programs};
use console_device_locations::{LocalPlaces, Locations};

pub trait DesktopPreferences {
  type Programs: Programs;
  type Places: Locations;
  type Files: DesktopFiles;

  fn programs(&mut self) -> &mut Self::Programs;

  fn places(&mut self) -> &mut Self::Places;

  fn desktop_files(&mut self) -> &mut Self::Files;
}

pub struct LocalDesktopPreferences {
  programs: LocalPrograms,
  places: LocalPlaces,
  files: LocalDesktopFiles,
}

impl LocalDesktopPreferences {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        programs: LocalPrograms,
        places: LocalPlaces,
        files: LocalDesktopFiles::default(),
      })
    }
  }
}

impl DesktopPreferences for LocalDesktopPreferences {
  type Programs = LocalPrograms;
  type Places = LocalPlaces;
  type Files = LocalDesktopFiles;

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.programs
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn desktop_files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}
