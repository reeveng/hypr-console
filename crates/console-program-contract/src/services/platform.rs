use super::identity::{Generation, Grant, Operation, Session};
use console_core_effect::portable::Effect;
use console_core_time::{Date, Duration};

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
pub struct LocalTime {
  pub date: Date,
  pub since_midnight: Duration,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Resolution<Instant> {
  Missing,
  Unique(Instant),
  Ambiguous { earlier: Instant, later: Instant },
}

pub trait Calendar {
  type Error;
  type Instant;
  type Zone;

  fn wall_time(&mut self) -> Result<Self::Instant, Self::Error>;

  fn local(&mut self, when: Self::Instant, zone: Self::Zone) -> Result<LocalTime, Self::Error>;

  fn resolve(
    &mut self,
    time: LocalTime,
    zone: Self::Zone,
  ) -> Result<Resolution<Self::Instant>, Self::Error>;
}

#[must_use = "observe the civil clock"]
pub fn wall_time<P: Calendar>() -> impl Effect<P::Instant, P::Error, P> {
  P::wall_time
}

#[must_use = "convert an instant in the specified zone"]
pub fn local<P: Calendar>(
  when: P::Instant,
  zone: P::Zone,
) -> impl Effect<LocalTime, P::Error, P> {
  move |provider: &mut P| provider.local(when, zone)
}

#[must_use = "resolve local time including clock changes"]
pub fn resolve<P: Calendar>(
  time: LocalTime,
  zone: P::Zone,
) -> impl Effect<Resolution<P::Instant>, P::Error, P> {
  move |provider: &mut P| provider.resolve(time, zone)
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

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Incident(pub u128);

pub trait Diagnostics {
  type Error;
  type Failure;

  fn record(
    &mut self,
    operation: Operation,
    failure: &Self::Failure,
  ) -> Result<Incident, Self::Error>;

  fn report(&mut self, incident: Incident, permission: Grant) -> Result<Operation, Self::Error>;
}

#[must_use = "retain bounded evidence without consuming the original failure"]
pub fn record<P: Diagnostics>(
  operation: Operation,
  failure: &P::Failure,
) -> impl Effect<Incident, P::Error, P> {
  move |provider: &mut P| provider.record(operation, failure)
}

#[must_use = "submit the authorized report separately from recording it"]
pub fn report<P: Diagnostics>(
  incident: Incident,
  permission: Grant,
) -> impl Effect<Operation, P::Error, P> {
  move |provider: &mut P| provider.report(incident, permission)
}
