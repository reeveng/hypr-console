//! Choose a wake reason from a caller-owned readiness set and an absolute deadline.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_time::Duration;
use core::num::NonZeroU64;

#[derive(Debug, PartialEq, Eq)]
pub enum Wake {
  Ready(NonZeroU64),
  Timeout,
  Park(Option<Duration>),
}

pub struct Interests(pub u64);

pub fn poll(
  interests: Interests,
  ready: u64,
  now: Duration,
  deadline: Option<Duration>,
) -> Result<Wake, Never> {
  let matched = NonZeroU64::new(interests.0 & ready);
  Ok(
    match (matched, deadline.is_some_and(|limit| limit <= now)) {
      (Some(mask), _) => Wake::Ready(mask),
      (None, true) => Wake::Timeout,
      (None, false) => Wake::Park(deadline),
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_interested_bits_take_precedence_over_the_timeout() {
    let now = Duration::from_secs(1);
    let future = Some(Duration::from_secs(2));

    for (deadline, idle) in [
      (None, Wake::Park(None)),
      (Some(Duration::ZERO), Wake::Timeout),
      (Some(now), Wake::Timeout),
      (future, Wake::Park(future)),
    ] {
      let Ok(missed) = poll(Interests(1), 2, now, deadline);
      let Ok(matched) = poll(Interests(1), 3, now, deadline);
      assert_eq!(missed, idle);
      assert_eq!(matched, Wake::Ready(NonZeroU64::MIN));
    }
  }
}
