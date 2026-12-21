//! Platform services for launching applications and moving files to the trash.
//!
//! Consumers can disable the default desktop feature to use these contracts
//! on targets without the standard library.
//! Each platform defines its application identifiers, launch options, file
//! targets, and errors.

pub use console_core_effect::portable::Effect;
use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
  Available,
  Unavailable,
}

pub trait Launcher {
  type Application: ?Sized;
  type Options: ?Sized;
  type Error;

  fn available(&mut self) -> Result<Availability, Never>;

  fn launch(
    &mut self,
    application: &Self::Application,
    options: Option<&Self::Options>,
  ) -> Result<(), Self::Error>;
}

pub trait Trash {
  type Target: ?Sized;
  type Error;

  fn trash(&mut self, target: &Self::Target) -> Result<(), Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn available<Platform: Launcher>() -> impl Effect<Availability, Never, Platform> {
  Platform::available
}

#[must_use = "this effect does nothing until it is run"]
pub fn launch<Platform: Launcher>(
  application: &Platform::Application,
  options: Option<&Platform::Options>,
) -> impl Effect<(), Platform::Error, Platform> {
  move |platform: &mut Platform| platform.launch(application, options)
}

#[must_use = "this effect does nothing until it is run"]
pub fn trash<Platform: Trash>(
  target: &Platform::Target,
) -> impl Effect<(), Platform::Error, Platform> {
  move |platform: &mut Platform| platform.trash(target)
}
