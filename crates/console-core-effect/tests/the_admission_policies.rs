use console_core_effect::{
  bulkhead,
  circuit_breaker::{Circuit, Failure, Health},
  configuration,
  deadline::{Deadline, Request, update},
  partitioned_semaphore::Partitions,
  portable::Effect,
  rate_limiter::{EmptyPeriod, Refused, ReservationError, SlidingWindow, Window},
  semaphore::Semaphore,
};
use console_core_time::Duration;
use core::num::NonZeroU32;
const SECOND: Duration = Duration::from_secs(1);

#[test]
fn the_clock_cannot_be_rewound_to_regain_credit() -> Result<(), EmptyPeriod> {
  let mut window = Window::new(NonZeroU32::MIN, SECOND, Duration::ZERO)?;
  assert_eq!(Window::admit(Duration::ZERO).run(&mut window), Ok(()));
  assert_eq!(
    Window::admit(Duration::ZERO).run(&mut window),
    Err(Refused::Wait(SECOND))
  );
  assert_eq!(Window::admit(SECOND).run(&mut window), Ok(()));
  assert_eq!(
    Window::admit(Duration::ZERO).run(&mut window),
    Err(Refused::ClockReversed)
  );
  assert_eq!(window.remaining(), Ok(0));
  Ok(())
}

#[test]
fn rejected_turns_release_permits_and_one_healthy_probe_restores_admission() {
  let Ok(shared) = Semaphore::new(1);
  let Ok(slot) = Semaphore::new(1);
  let limits = Partitions {
    shared,
    limits: [slot],
  };
  let Ok(mut circuit) = Circuit::new(NonZeroU32::MIN, SECOND);
  let mut calls = Vec::new();
  let failed = |log: &mut Vec<u8>| {
    log.push(1);
    Err::<(), _>("offline")
  };
  let healthy = |log: &mut Vec<u8>| {
    log.push(2);
    Ok::<_, &str>(())
  };
  let turn = circuit.protect(Duration::ZERO, failed, |_| Health::Unavailable);
  assert_eq!(
    bulkhead::run(&limits, 0, turn).run(&mut calls),
    Err(bulkhead::Failure::Operation(Failure::Operation("offline")))
  );
  let refused = circuit.protect(Duration::ZERO, healthy, |_| Health::Unavailable);
  assert_eq!(refused.run(&mut calls), Err(Failure::Open(SECOND)));
  let probe = circuit.protect(SECOND, healthy, |_| Health::Unavailable);
  assert_eq!(bulkhead::run(&limits, 0, probe).run(&mut calls), Ok(()));
  assert_eq!(
    circuit
      .protect(SECOND, healthy, |_| Health::Unavailable)
      .run(&mut calls),
    Ok(())
  );
  assert_eq!(calls, [1, 2, 2]);
}

#[test]
fn an_old_timer_cannot_dispatch_a_replacement_early() {
  let mut owner = Deadline::<Duration, configuration::Effect<1>>::Idle;
  let first = Request::Arm {
    at: Duration::ZERO,
    work: configuration::Effect::Read,
  };
  let second = Request::Arm {
    at: SECOND,
    work: configuration::Effect::Replace([2]),
  };
  assert_eq!(update(first).run(&mut owner), Ok(None));
  assert_eq!(update(second).run(&mut owner), Ok(None));
  assert_eq!(
    update(Request::Poll(Duration::ZERO)).run(&mut owner),
    Ok(None)
  );
  assert_eq!(update(Request::Cancel).run(&mut owner), Ok(None));
  assert_eq!(update(Request::Poll(SECOND)).run(&mut owner), Ok(None));
  assert_eq!(update(second).run(&mut owner), Ok(None));
  assert_eq!(
    update(Request::Poll(SECOND)).run(&mut owner),
    Ok(Some(configuration::Effect::Replace([2])))
  );
}

#[test]
fn reservations_preserve_the_longer_delay_and_leave_no_charge_on_refusal()
-> Result<(), ReservationError> {
  type Starts = SlidingWindow<2>;
  let mut window = Starts::new(Duration::from_secs(10))?;
  let later = Duration::from_secs(4);
  assert_eq!(Starts::reserve(SECOND, later).run(&mut window), Ok(later));
  assert_eq!(
    Starts::reserve(Duration::ZERO, SECOND).run(&mut window),
    Err(ReservationError::ClockReversed)
  );
  assert_eq!(
    Starts::reserve(Duration::MAX, SECOND).run(&mut window),
    Err(ReservationError::TimeOverflow)
  );
  assert_eq!(Starts::reserve(SECOND, SECOND).run(&mut window), Ok(later));
  assert_eq!(
    Starts::reserve(later, SECOND).run(&mut window),
    Ok(Duration::from_secs(11))
  );
  assert!(matches!(
    SlidingWindow::<0>::new(SECOND),
    Err(ReservationError::EmptyWindow)
  ));
  assert!(matches!(
    Starts::new(Duration::ZERO),
    Err(ReservationError::EmptyWindow)
  ));
  Ok(())
}
