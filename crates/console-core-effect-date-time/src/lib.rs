//! Civil time with explicit handling of gaps and ambiguous times.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

use console_core_time::{Date, Duration};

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
