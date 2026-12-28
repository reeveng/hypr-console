use crate::{socket::transmission_control_protocol::RoundTripTimeEstimator, time::Instant};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

use super::Controller;

const DEFAULT_MSS: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovery {
  Normal,
  Fast,
  Timeout,
}

#[derive(Debug)]
pub struct Reno {
  cwnd: u32,
  mss: u32,
  ssthresh: u32,
  rwnd: u32,

  recovery: Recovery,
}

impl Reno {
  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Reno {
      cwnd: DEFAULT_MSS.wrapping_mul(2),
      mss: DEFAULT_MSS,
      ssthresh: u32::MAX,
      rwnd: DEFAULT_MSS.wrapping_mul(64),
      recovery: Recovery::Normal,
    })
  }
}

impl Controller for Reno {
  fn window(&self) -> Option<u32> {
    Some(self.cwnd)
  }

  fn on_ack(
    &mut self,
    _now: Instant,
    len: u32,
    _rtt: &RoundTripTimeEstimator,
  ) -> core::result::Result<(), console_core_never::Never> {
    match len {
      0 => {
        return Ok(());
      }
      _ => {}
    }

    let previous = core::mem::replace(&mut self.recovery, Recovery::Normal);

    match previous {
      Recovery::Fast => {
        self.cwnd = self.ssthresh;
        return Ok(());
      }
      Recovery::Normal | Recovery::Timeout => {}
    }

    let Ok(inc) = self.on_ack_inc(len);

    self.cwnd = self
      .cwnd
      .within_limits_add(inc)
      .min(self.rwnd)
      .max(self.mss);
    Ok(())
  }

  fn on_dup_ack(
    &mut self,
    _now: Instant,
    len: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.recovery {
      Recovery::Fast => {
        self.cwnd = self
          .cwnd
          .within_limits_add(len)
          .min(self.rwnd)
          .max(self.mss);
      }
      Recovery::Normal | Recovery::Timeout => {}
    }

    Ok(())
  }

  fn on_loss(
    &mut self,
    _now: Instant,
    in_flight: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.recovery {
      Recovery::Normal | Recovery::Timeout => {
        self.ssthresh = in_flight.wrapping_shr(1_u32).max(self.mss.wrapping_mul(2));
        self.cwnd = self
          .ssthresh
          .min(self.rwnd)
          .within_limits_add(self.mss.wrapping_mul(3));

        self.recovery = Recovery::Fast;
      }
      Recovery::Fast => {}
    }

    Ok(())
  }

  fn on_rto(
    &mut self,
    _now: Instant,
    in_flight: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.recovery {
      Recovery::Normal | Recovery::Fast => {
        self.ssthresh = in_flight.wrapping_shr(1_u32).max(self.mss.wrapping_mul(2));
        self.recovery = Recovery::Timeout;
      }
      Recovery::Timeout => {}
    }

    self.cwnd = self.mss;

    Ok(())
  }

  fn set_mss(&mut self, mss: u32) -> core::result::Result<(), console_core_never::Never> {
    self.mss = mss;
    Ok(())
  }

  fn set_remote_window(
    &mut self,
    remote_window: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.rwnd.cmp(&remote_window) {
      core::cmp::Ordering::Less => {
        self.rwnd = remote_window;
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    Ok(())
  }
}

impl Reno {
  fn on_ack_inc(&mut self, len: u32) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self.cwnd.cmp(&self.ssthresh) {
      core::cmp::Ordering::Less => len.min(self.mss),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        match self
          .mss
          .within_limits_multiply(self.mss)
          .checked_div(self.cwnd)
        {
          Some(increment) => increment.max(1),
          None => self.mss,
        }
      }
    })
  }
}

#[cfg(test)]
mod test {
  use crate::time::Instant;

  use super::*;

  const MSS: u32 = 1024;

  fn ack(
    reno: &mut Reno,
    len: u32,
    now: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(on_ack) = reno.on_ack(now, len, &{
        let Ok(explicit_value) = rtte();
        explicit_value
      });

      on_ack
    };

    Ok(())
  }

  fn rtte() -> core::result::Result<RoundTripTimeEstimator, console_core_never::Never> {
    Ok(RoundTripTimeEstimator::default())
  }

  #[test]
  fn congestion_avoidance_works() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);
    reno.cwnd = u32::wrapping_mul(MSS, 32);
    reno.ssthresh = u32::wrapping_mul(MSS, 16);

    for i in 0..10 {
      let initial_cwnd = reno.cwnd;
      let Ok(instant) = Instant::from_millis(i);
      let Ok(()) = ack(&mut reno, MSS, instant);
      assert!(reno.cwnd < u32::wrapping_add(initial_cwnd, MSS));
    }

    reno.cwnd = u32::wrapping_sub(reno.rwnd, 1);
    let Ok(instant) = Instant::from_millis(20);
    let Ok(()) = ack(&mut reno, MSS, instant);
    assert_eq!(reno.cwnd, reno.rwnd);
  }

  #[test]
  fn fast_recovery_works() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);
    reno.cwnd = u32::wrapping_mul(MSS, 32);

    let initial_cwnd = reno.cwnd;

    for _ in 0..3 {
      let Ok(instant) = Instant::from_millis(0);
      let Ok(()) = reno.on_dup_ack(instant, MSS);
    }

    assert_eq!(reno.cwnd, initial_cwnd);

    let inflight = initial_cwnd.wrapping_div(2);
    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = reno.on_loss(instant, inflight);
    assert_eq!(reno.ssthresh, inflight.wrapping_div(2));
    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(inflight.wrapping_div(2), u32::wrapping_mul(3, MSS))
    );

    let window_before_step_2 = reno.cwnd;

    for i in 0..3 {
      for _ in 0..3 {
        let initial_cwnd_2 = reno.cwnd;
        let Ok(()) = reno.on_dup_ack(
          {
            let Ok(explicit_value) = Instant::from_millis(i);
            explicit_value
          },
          MSS,
        );
        assert_eq!(reno.cwnd, u32::wrapping_add(initial_cwnd_2, MSS));
      }

      let initial_cwnd_3 = reno.cwnd;
      let initial_ssthresh = reno.ssthresh;
      let Ok(()) = reno.on_loss(
        {
          let Ok(explicit_value) = Instant::from_millis(i);
          explicit_value
        },
        initial_cwnd_3,
      );
      assert_eq!(reno.cwnd, initial_cwnd_3);
      assert_eq!(reno.ssthresh, initial_ssthresh);
    }

    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(window_before_step_2, u32::wrapping_mul(MSS, 9))
    );

    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(10);
      explicit_value
    });
    assert_eq!(reno.cwnd, reno.ssthresh);

    let window_before_step_3 = reno.cwnd;
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(30);
      explicit_value
    });
    assert!(reno.cwnd < u32::wrapping_add(window_before_step_3, MSS));
  }

  #[test]
  fn slow_start_works() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);
    reno.cwnd = u32::wrapping_mul(MSS, 32);
    reno.ssthresh = u32::wrapping_mul(MSS, 16);

    let initial_cwnd = reno.cwnd;
    let inflight = initial_cwnd;
    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = reno.on_rto(instant, initial_cwnd);
    assert_eq!(reno.ssthresh, inflight.wrapping_div(2));
    assert_eq!(reno.cwnd, MSS);

    let window_before_step_2 = reno.cwnd;

    for i in 0..10 {
      let initial_cwnd_2 = reno.cwnd;
      let Ok(now) = Instant::from_millis(i);
      let Ok(()) = ack(&mut reno, u32::wrapping_mul(MSS, 2), now);
      assert_eq!(reno.cwnd, u32::wrapping_add(initial_cwnd_2, MSS));
    }

    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(window_before_step_2, u32::wrapping_mul(MSS, 10))
    );

    let window_before_step_3 = reno.cwnd;

    for i in 0..10 {
      let initial_cwnd_3 = reno.cwnd;
      let Ok(now) = Instant::from_millis(i32::wrapping_add(10, i));
      let Ok(()) = ack(&mut reno, MSS.wrapping_div(2), now);
      assert_eq!(
        reno.cwnd,
        u32::wrapping_add(initial_cwnd_3, MSS.wrapping_div(2))
      );
    }

    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(
        window_before_step_3,
        u32::wrapping_mul(MSS.wrapping_div(2), 10)
      )
    );

    let window_before_step_4 = reno.cwnd;
    reno.ssthresh = u32::wrapping_add(window_before_step_4, MSS);
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(30);
      explicit_value
    });
    assert_eq!(reno.cwnd, u32::wrapping_add(window_before_step_4, MSS));
    assert_eq!(reno.ssthresh, u32::wrapping_add(window_before_step_4, MSS));

    let window_before_step_5 = reno.cwnd;
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(30);
      explicit_value
    });
    assert!(reno.cwnd < u32::wrapping_add(window_before_step_5, MSS));
  }

  #[test]
  fn progress_to_ca_via_rto() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);

    let mut time = 0;

    let initial_cwnd = reno.cwnd;

    for _ in 0..30 {
      time = i32::wrapping_add(time, 1);
      let Ok(instant) = Instant::from_millis(time);
      let Ok(()) = ack(&mut reno, MSS, instant);
    }

    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(initial_cwnd, u32::wrapping_mul(MSS, 30))
    );
    assert!(reno.cwnd < reno.ssthresh);

    let rto_cwnd = reno.cwnd;
    let Ok(instant) = Instant::from_millis(time);
    let Ok(()) = reno.on_rto(instant, rto_cwnd);
    assert_eq!(reno.cwnd, MSS);
    assert_eq!(reno.ssthresh, rto_cwnd.wrapping_div(2));

    for _step in 0..32 {
      match reno.cwnd.cmp(&reno.ssthresh) {
        core::cmp::Ordering::Less => {}
        core::cmp::Ordering::Greater | core::cmp::Ordering::Equal => break,
      }

      time = i32::wrapping_add(time, 1);
      let initial_cwnd_2 = reno.cwnd;
      let Ok(()) = ack(&mut reno, MSS, {
        let Ok(explicit_value) = Instant::from_millis(time);
        explicit_value
      });
      assert_eq!(reno.cwnd, u32::wrapping_add(initial_cwnd_2, MSS));
    }

    assert_eq!(reno.cwnd, reno.ssthresh);

    time = i32::wrapping_add(time, 1);
    let window_before_step_2 = reno.cwnd;
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(time);
      explicit_value
    });
    assert!(reno.cwnd > window_before_step_2);
    assert!(reno.cwnd < u32::wrapping_add(window_before_step_2, MSS));
  }

  #[test]
  fn progress_to_ca_via_loss() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);

    let mut time = 0;

    let initial_cwnd = reno.cwnd;

    for _ in 0..30 {
      time = i32::wrapping_add(time, 1);
      let Ok(instant) = Instant::from_millis(time);
      let Ok(()) = ack(&mut reno, MSS, instant);
    }

    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(initial_cwnd, u32::wrapping_mul(MSS, 30))
    );
    assert!(reno.cwnd < reno.ssthresh);

    time = i32::wrapping_add(time, 1);
    let loss_cwnd = reno.cwnd;
    let expected_ssthresh = loss_cwnd.wrapping_div(2);
    let Ok(instant) = Instant::from_millis(time);
    let Ok(()) = reno.on_loss(instant, loss_cwnd);
    assert_eq!(reno.ssthresh, expected_ssthresh);
    assert_eq!(
      reno.cwnd,
      u32::wrapping_add(expected_ssthresh, u32::wrapping_mul(3, MSS))
    );
    assert!(matches!(reno.recovery, Recovery::Fast));

    for _ in 0..9 {
      time = i32::wrapping_add(time, 1);
      let initial_cwnd_2 = reno.cwnd;
      let Ok(()) = reno.on_dup_ack(
        {
          let Ok(explicit_value) = Instant::from_millis(time);
          explicit_value
        },
        MSS,
      );
      assert_eq!(reno.cwnd, u32::wrapping_add(initial_cwnd_2, MSS));
    }

    time = i32::wrapping_add(time, 1);
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(time);
      explicit_value
    });
    assert_eq!(reno.cwnd, expected_ssthresh);
    assert!(!matches!(reno.recovery, Recovery::Fast));

    time = i32::wrapping_add(time, 1);
    let window_before_step_2 = reno.cwnd;
    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(time);
      explicit_value
    });
    assert!(reno.cwnd > window_before_step_2);
    assert!(reno.cwnd < u32::wrapping_add(window_before_step_2, MSS));
  }

  #[test]
  fn zero_length_ack_does_not_exit_fast_recovery() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);
    reno.cwnd = u32::wrapping_mul(MSS, 32);

    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = reno.on_loss(instant, reno.cwnd);
    assert!(matches!(reno.recovery, Recovery::Fast));

    let cwnd = reno.cwnd;
    let ssthresh = reno.ssthresh;

    let Ok(()) = ack(&mut reno, 0, {
      let Ok(explicit_value) = Instant::from_millis(1);
      explicit_value
    });
    assert!(matches!(reno.recovery, Recovery::Fast));
    assert_eq!(reno.cwnd, cwnd);
    assert_eq!(reno.ssthresh, ssthresh);

    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(2);
      explicit_value
    });
    assert!(!matches!(reno.recovery, Recovery::Fast));
    assert_eq!(reno.cwnd, ssthresh);
  }

  #[test]
  fn zero_length_ack_does_not_grow_window() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);

    let cwnd = reno.cwnd;
    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = ack(&mut reno, 0, instant);
    assert_eq!(reno.cwnd, cwnd);

    reno.cwnd = u32::wrapping_mul(MSS, 32);
    reno.ssthresh = u32::wrapping_mul(MSS, 16);
    let Ok(()) = ack(&mut reno, 0, {
      let Ok(explicit_value) = Instant::from_millis(1);
      explicit_value
    });
    assert_eq!(reno.cwnd, u32::wrapping_mul(MSS, 32));
  }

  #[test]
  fn repeated_rto_holds_ssthresh() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_mss(MSS);
    reno.cwnd = u32::wrapping_mul(MSS, 32);

    let Ok(instant) = Instant::from_millis(0);
    let Ok(()) = reno.on_rto(instant, u32::wrapping_mul(MSS, 32));
    assert_eq!(reno.ssthresh, u32::wrapping_mul(MSS, 16));
    assert_eq!(reno.cwnd, MSS);

    let Ok(()) = reno.on_rto(
      {
        let Ok(explicit_value) = Instant::from_millis(1);
        explicit_value
      },
      MSS,
    );
    assert_eq!(reno.ssthresh, u32::wrapping_mul(MSS, 16));
    assert_eq!(reno.cwnd, MSS);

    let Ok(()) = ack(&mut reno, MSS, {
      let Ok(explicit_value) = Instant::from_millis(2);
      explicit_value
    });
    let Ok(()) = reno.on_rto(
      {
        let Ok(explicit_value) = Instant::from_millis(3);
        explicit_value
      },
      u32::wrapping_mul(MSS, 4),
    );
    assert_eq!(reno.ssthresh, u32::wrapping_mul(MSS, 2));
  }

  #[test]
  fn test_reno() {
    let remote_window = u32::wrapping_mul(64, 1024);
    let Ok(now) = Instant::from_millis(0);

    for i in 0..10 {
      for j in 0..9 {
        let Ok(mut reno) = Reno::new();
        let Ok(()) = reno.set_mss(1480);

        let Ok(()) = reno.set_remote_window(remote_window);

        let Ok(()) = reno.on_ack(now, 4096, &RoundTripTimeEstimator::default());

        let mut n = i;

        for _ in 0..j {
          {
            let (explicit_arithmetic_amount, explicit_arithmetic_place) = (i, &mut n);
            *explicit_arithmetic_place =
              u32::wrapping_mul(*explicit_arithmetic_place, explicit_arithmetic_amount)
          };
        }

        match (i & 1).cmp(&0) {
          core::cmp::Ordering::Equal => {
            let Ok(()) = reno.on_rto(now, reno.cwnd);
          }
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
            let Ok(()) = reno.on_loss(now, reno.cwnd);
          }
        }

        let Ok(elapsed) = Instant::from_millis(1000);
        let Ok(()) = reno.on_ack(elapsed, n, &RoundTripTimeEstimator::default());

        let cwnd = reno.cwnd;
        println!("Reno: elapsed = {}, cwnd = {}", elapsed, cwnd);

        assert!(cwnd >= reno.mss);
        assert!(reno.cwnd <= remote_window);
      }
    }
  }

  #[test]
  fn reno_min_cwnd() {
    let remote_window = u32::wrapping_mul(64, 1024);
    let Ok(now) = Instant::from_millis(0);

    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_remote_window(remote_window);

    for _ in 0..100 {
      let Ok(()) = reno.on_rto(now, reno.cwnd);
      assert!(reno.cwnd >= reno.mss);
    }
  }

  #[test]
  fn reno_set_rwnd() {
    let Ok(mut reno) = Reno::new();
    let Ok(()) = reno.set_remote_window(u32::wrapping_mul(u32::wrapping_mul(64, 1024), 1024));

    println!("{reno:?}");
  }
}
