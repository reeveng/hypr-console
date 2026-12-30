use super::identity::{Generation, Grant, Session};
use console_core_effect::portable::Effect;
pub use console_core_effect::date_time::{Calendar, LocalTime, Resolution, local, resolve, wall_time};
pub use console_core_effect::error_reporter::{
  Incident, IncidentRecording, IncidentReporting, record, report,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Shutdown {
  Hibernate { checkpoint: Grant },
  Restart,
  PowerOff,
}

pub trait ShutdownService {
  type Error;

  fn shutdown(&mut self, approval: Grant, mode: Shutdown) -> Result<(), Self::Error>;
}

#[must_use = "request an orderly shutdown after the session is drained"]
pub fn shutdown<P: ShutdownService>(
  approval: Grant,
  mode: Shutdown,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.shutdown(approval, mode)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Direction {
  LeftToRight,
  RightToLeft,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Appearance<Locale, Zone, Scale> {
  pub generation: Generation,
  pub locale: Locale,
  pub zone: Zone,
  pub direction: Direction,
  pub scale: Scale,
  pub palette: Grant,
  pub fonts: Grant,
}

pub type Resolved<P> =
  Appearance<<P as Preferences>::Locale, <P as Preferences>::Zone, <P as Preferences>::Scale>;

pub trait Preferences {
  type Error;
  type Locale;
  type Zone;
  type Scale;

  fn appearance(&mut self, session: Session) -> Result<Resolved<Self>, Self::Error>;
}

#[must_use = "resolve the session's language and layout resources together"]
pub fn appearance<P: Preferences>(session: Session) -> impl Effect<Resolved<P>, P::Error, P> {
  move |provider: &mut P| provider.appearance(session)
}
