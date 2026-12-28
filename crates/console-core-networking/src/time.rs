/*! Time structures.

The `time` module contains structures used to represent both
absolute and relative time.

 - [Instant] is used to represent absolute time.
 - [Duration] is used to represent relative time.

[Instant]: struct.Instant.html
[Duration]: struct.Duration.html
*/

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsSubtract;
use core::{fmt, ops};

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Instant {
  micros: i64,
}

impl Instant {
  pub const fn within_limits_subtract(
    self,
    delay: Duration,
  ) -> Result<Self, console_core_never::Never> {
    let Ok(micros) = WithinLimits(self.micros).subtract_unsigned(delay.micros);
    Ok(Self { micros })
  }

  pub const fn within_limits_add(
    self,
    delay: Duration,
  ) -> Result<Self, console_core_never::Never> {
    let Ok(micros) = WithinLimits(self.micros).add_unsigned(delay.micros);
    Ok(Self { micros })
  }

  pub const ZERO: Instant = {
    let Ok(explicit_value) = Instant::from_micros_const(0);
    explicit_value
  };

  pub fn from_micros<T: Into<i64>>(
    micros: T,
  ) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(Instant {
      micros: Into::<i64>::into(micros),
    })
  }

  pub const fn from_micros_const(
    micros: i64,
  ) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(Instant { micros })
  }

  pub fn from_millis<T: Into<i64>>(
    millis: T,
  ) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(Instant {
      micros: i64::wrapping_mul(Into::<i64>::into(millis), 1000),
    })
  }

  pub const fn from_millis_const(
    millis: i64,
  ) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(Instant {
      micros: millis * 1000,
    })
  }

  pub fn from_secs<T: Into<i64>>(
    secs: T,
  ) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(Instant {
      micros: i64::wrapping_mul(Into::<i64>::into(secs), 1000000),
    })
  }

  pub const fn millis(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(self.micros % 1000000 / 1000)
  }

  pub const fn micros(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(self.micros % 1000000)
  }

  pub const fn secs(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(self.micros / 1000000)
  }

  pub const fn total_millis(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(self.micros / 1000)
  }

  pub const fn total_micros(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(self.micros)
  }
}

impl fmt::Display for Instant {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(secs) = self.secs();
    let Ok(millis) = self.millis();

    write!(f, "{}.{:0>3}s", secs, millis)
  }
}

impl ops::Add<Duration> for Instant {
  type Output = Instant;

  fn add(self, rhs: Duration) -> Instant {
    let Ok(total_micros) = rhs.total_micros();
    let Ok(instant) = Instant::from_micros(i64::wrapping_add(
      self.micros,
      u64::cast_signed(total_micros),
    ));

    instant
  }
}

impl ops::AddAssign<Duration> for Instant {
  fn add_assign(&mut self, rhs: Duration) {
    let Ok(total_micros) = rhs.total_micros();

    self.micros = i64::wrapping_add(self.micros, u64::cast_signed(total_micros));
  }
}

impl ops::Sub<Duration> for Instant {
  type Output = Instant;

  fn sub(self, rhs: Duration) -> Instant {
    let Ok(total_micros) = rhs.total_micros();
    let Ok(instant) = Instant::from_micros(i64::wrapping_sub(
      self.micros,
      u64::cast_signed(total_micros),
    ));

    instant
  }
}

impl ops::SubAssign<Duration> for Instant {
  fn sub_assign(&mut self, rhs: Duration) {
    let Ok(total_micros) = rhs.total_micros();

    self.micros = i64::wrapping_sub(self.micros, u64::cast_signed(total_micros));
  }
}

impl ops::Sub<Instant> for Instant {
  type Output = Duration;

  fn sub(self, rhs: Instant) -> Duration {
    let Ok(duration) =
      Duration::from_micros(i64::wrapping_sub(self.micros, rhs.micros).unsigned_abs());

    duration
  }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Duration {
  micros: u64,
}

impl Duration {
  pub const fn within_limits_add(self, delay: Self) -> Result<Self, console_core_never::Never> {
    let Ok(micros) = WithinLimits(self.micros).add(delay.micros);
    Ok(Self { micros })
  }

  pub const fn within_limits_subtract(
    self,
    delay: Self,
  ) -> Result<Self, console_core_never::Never> {
    let Ok(micros) = WithinLimits(self.micros).subtract(delay.micros);
    Ok(Self { micros })
  }

  pub const ZERO: Duration = {
    let Ok(explicit_value) = Duration::from_micros(0);
    explicit_value
  };
  pub const MAX: Duration = {
    let Ok(explicit_value) = Duration::from_micros(u64::MAX);
    explicit_value
  };

  pub const fn from_micros(
    micros: u64,
  ) -> core::result::Result<Duration, console_core_never::Never> {
    Ok(Duration { micros })
  }

  pub const fn from_millis(
    millis: u64,
  ) -> core::result::Result<Duration, console_core_never::Never> {
    Ok(Duration {
      micros: millis * 1000,
    })
  }

  pub const fn from_secs(secs: u64) -> core::result::Result<Duration, console_core_never::Never> {
    Ok(Duration {
      micros: secs * 1000000,
    })
  }

  pub const fn millis(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.micros / 1000 % 1000)
  }

  pub const fn micros(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.micros % 1000000)
  }

  pub const fn secs(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.micros / 1000000)
  }

  pub const fn total_millis(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.micros / 1000)
  }

  pub const fn total_micros(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.micros)
  }
}

impl fmt::Display for Duration {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(secs) = self.secs();
    let Ok(millis) = self.millis();

    write!(f, "{}.{:03}s", secs, millis)
  }
}

impl ops::Add<Duration> for Duration {
  type Output = Duration;

  fn add(self, rhs: Duration) -> Duration {
    let Ok(total_micros) = rhs.total_micros();
    let Ok(duration) = Duration::from_micros(u64::wrapping_add(self.micros, total_micros));

    duration
  }
}

impl ops::AddAssign<Duration> for Duration {
  fn add_assign(&mut self, rhs: Duration) {
    let Ok(total_micros) = rhs.total_micros();

    self.micros = u64::wrapping_add(self.micros, total_micros);
  }
}

impl ops::Sub<Duration> for Duration {
  type Output = Duration;

  fn sub(self, rhs: Duration) -> Duration {
    let Ok(total_micros) = rhs.total_micros();
    let Ok(duration) = Duration::from_micros(self.micros.within_limits_subtract(total_micros));

    duration
  }
}

impl ops::SubAssign<Duration> for Duration {
  fn sub_assign(&mut self, rhs: Duration) {
    let Ok(total_micros) = rhs.total_micros();
    self.micros = self.micros.within_limits_subtract(total_micros);
  }
}

impl ops::Mul<u32> for Duration {
  type Output = Duration;

  fn mul(self, rhs: u32) -> Duration {
    let Ok(duration) = Duration::from_micros(u64::wrapping_mul(self.micros, u64::from(rhs)));

    duration
  }
}

impl ops::MulAssign<u32> for Duration {
  fn mul_assign(&mut self, rhs: u32) {
    self.micros = u64::wrapping_mul(self.micros, u64::from(rhs));
  }
}

impl Duration {
  pub fn checked_div(self, divisor: u32) -> Result<Option<Self>, console_core_never::Never> {
    Ok(
      self
        .micros
        .checked_div(u64::from(divisor))
        .map(|micros| Self { micros }),
    )
  }
}

impl ops::Shl<u32> for Duration {
  type Output = Duration;

  fn shl(self, rhs: u32) -> Duration {
    let Ok(duration) = Duration::from_micros(u64::wrapping_shl(self.micros, rhs));

    duration
  }
}

impl ops::ShlAssign<u32> for Duration {
  fn shl_assign(&mut self, rhs: u32) {
    self.micros = u64::wrapping_shl(self.micros, rhs);
  }
}

impl ops::Shr<u32> for Duration {
  type Output = Duration;

  fn shr(self, rhs: u32) -> Duration {
    let Ok(duration) = Duration::from_micros(u64::wrapping_shr(self.micros, rhs));

    duration
  }
}

impl ops::ShrAssign<u32> for Duration {
  fn shr_assign(&mut self, rhs: u32) {
    self.micros = u64::wrapping_shr(self.micros, rhs);
  }
}

impl From<console_core_time::Duration> for Duration {
  fn from(other: console_core_time::Duration) -> Duration {
    let Ok(duration) = Duration::from_micros(u64::wrapping_add(
      u64::wrapping_mul(other.as_secs(), 1000000),
      u64::from(other.subsec_micros()),
    ));

    duration
  }
}

impl From<Duration> for console_core_time::Duration {
  fn from(val: Duration) -> Self {
    let Ok(total_micros) = val.total_micros();

    console_core_time::Duration::from_micros(total_micros)
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[test]
  fn test_instant_ops() {
    let Ok(instant) = Instant::from_millis(4);
    let Ok(duration) = Duration::from_millis(6);
    assert_eq!(
      {
        let Ok(deadline) = instant.within_limits_add(duration);
        deadline
      },
      {
        let Ok(explicit_value) = Instant::from_millis(10);
        explicit_value
      }
    );

    assert_eq!(
      {
        let Ok(value) = {
          let Ok(explicit_value) = Instant::from_millis(7);
          explicit_value
        }
        .within_limits_subtract({
          let Ok(explicit_value) = Duration::from_millis(5);
          explicit_value
        });
        value
      },
      {
        let Ok(explicit_value) = Instant::from_millis(2);
        explicit_value
      }
    );
  }

  #[test]
  fn test_instant_getters() {
    let Ok(instant) = Instant::from_millis(5674);
    let Ok(secs) = instant.secs();
    assert_eq!(secs, 5);
    let Ok(millis) = instant.millis();
    assert_eq!(millis, 674);
    let Ok(total_millis) = instant.total_millis();
    assert_eq!(total_millis, 5674);
  }

  #[test]
  fn test_instant_display() {
    let Ok(instant) = Instant::from_millis(74);
    assert_eq!(format!("{}", instant), "0.074s");
    assert_eq!(
      format!("{}", {
        let Ok(explicit_value) = Instant::from_millis(5674);
        explicit_value
      }),
      "5.674s"
    );
    assert_eq!(
      format!("{}", {
        let Ok(explicit_value) = Instant::from_millis(5000);
        explicit_value
      }),
      "5.000s"
    );
  }

  #[test]
  fn test_duration_ops() {
    let Ok(duration) = Duration::from_millis(40);
    assert_eq!(
      {
        let Ok(value) = duration.within_limits_add({
          let Ok(explicit_value) = Duration::from_millis(2);
          explicit_value
        });
        value
      },
      {
        let Ok(explicit_value) = Duration::from_millis(42);
        explicit_value
      }
    );

    assert_eq!(
      {
        let Ok(value) = {
          let Ok(explicit_value) = Duration::from_millis(555);
          explicit_value
        }
        .within_limits_subtract({
          let Ok(explicit_value) = Duration::from_millis(42);
          explicit_value
        });
        value
      },
      {
        let Ok(explicit_value) = Duration::from_millis(513);
        explicit_value
      }
    );

    assert_eq!(
      {
        let Ok(explicit_value) = Duration::from_millis(13);
        explicit_value
      } * 22,
      {
        let Ok(explicit_value) = Duration::from_millis(286);
        explicit_value
      }
    );

    let Ok(value) = Duration::from_millis(53);
    let Ok(expected) = Duration::from_micros(13250);
    assert_eq!(value.checked_div(4), Ok(Some(expected)));
  }

  #[test]
  fn test_duration_assign_ops() {
    let Ok(mut duration) = Duration::from_millis(4735);
    duration += {
      let Ok(explicit_value) = Duration::from_millis(1733);
      explicit_value
    };
    assert_eq!(duration, {
      let Ok(explicit_value) = Duration::from_millis(6468);
      explicit_value
    });
    duration -= {
      let Ok(explicit_value) = Duration::from_millis(1234);
      explicit_value
    };
    assert_eq!(duration, {
      let Ok(explicit_value) = Duration::from_millis(5234);
      explicit_value
    });
    duration *= 4;
    assert_eq!(duration, {
      let Ok(explicit_value) = Duration::from_millis(20936);
      explicit_value
    });
    let Ok(quotient) = duration.checked_div(5);
    let Ok(expected) = Duration::from_micros(4187200);
    assert_eq!(quotient, Some(expected));
  }

  #[test]
  fn test_sub_from_zero_overflow() {
    let Ok(duration) = Duration::from_millis(0);
    let Ok(one) = Duration::from_millis(1);
    assert_eq!(duration.within_limits_subtract(one), Ok(duration));
  }

  #[test]
  fn test_div_by_zero() {
    let Ok(duration) = Duration::from_millis(4);
    assert_eq!(duration.checked_div(0), Ok(None));
  }

  #[test]
  fn test_duration_getters() {
    let Ok(instant) = Duration::from_millis(4934);
    let Ok(secs) = instant.secs();
    assert_eq!(secs, 4);
    let Ok(millis) = instant.millis();
    assert_eq!(millis, 934);
    let Ok(total_millis) = instant.total_millis();
    assert_eq!(total_millis, 4934);
  }

  #[test]
  fn test_duration_conversions() {
    let mut std_duration = console_core_time::Duration::from_millis(4934);
    let duration: Duration = Into::<crate::time::Duration>::into(std_duration);
    assert_eq!(duration, {
      let Ok(explicit_value) = Duration::from_millis(4934);
      explicit_value
    });
    assert_eq!(Duration::from(std_duration), {
      let Ok(explicit_value) = Duration::from_millis(4934);
      explicit_value
    });

    std_duration = Into::<console_core_time::Duration>::into(duration);
    assert_eq!(std_duration, console_core_time::Duration::from_millis(4934));
  }
}
