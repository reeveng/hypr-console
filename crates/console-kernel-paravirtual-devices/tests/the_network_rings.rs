use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};
use console_kernel_paravirtual_devices::network::{
  CAPACITY, Direction, Invalid,
  Request::{Completed, Post},
  Ring, SIZE,
  Work::{Publish, Release},
  watchdog::{Sample, Stalled, Watchdog},
};

#[test]
fn the_only_buffer_stays_owned_until_a_matching_completion() -> Result<(), Invalid> {
  let direction = Direction::Receive;
  let Ok(start) = Ring::initialize(&direction, None);
  let mut ring = start.state;
  assert_eq!(direction.number(), Ok(0));
  assert_eq!(Direction::Transmit.number(), Ok(1));
  assert_eq!(ring.entry(1), Err(Invalid));
  assert_eq!(
    ring.observe(Post),
    Ok(Some(Publish {
      direction,
      index: 1
    }))
  );
  assert_eq!(ring.observe(Post), Ok(None));
  assert_eq!(ring.entry(0), Ok(None));
  assert_eq!(ring.entry(2), Err(Invalid));

  let entry = ring.entry(1)?;
  let validated = entry.ok_or(Invalid)?;
  let operation = validated.id;

  for (head, length) in [
    (0, 23),
    (0, CAPACITY.within_limits_add(1)),
    (1, 24),
    (u32::MAX, 512),
  ] {
    assert_eq!(
      ring.observe(Completed {
        operation,
        head,
        length
      }),
      Ok(None)
    );
  }

  assert_eq!(ring.pending(), Ok(Some(1)));
  assert_eq!(
    ring.observe(Completed {
      operation,
      head: 0,
      length: CAPACITY
    }),
    Ok(Some(Release { length: CAPACITY }))
  );
  assert_eq!(
    ring.observe(Completed {
      operation,
      head: 0,
      length: 24
    }),
    Ok(None)
  );
  assert_eq!(ring.pending(), Ok(None));
  Ok(())
}

#[test]
fn ring_positions_wrap_without_replaying_the_previous_completion() -> Result<(), Invalid> {
  let direction = Direction::Transmit;
  let Ok(start) = Ring::initialize(&direction, None);
  let mut ring = start.state;

  let mut first = None;

  for last in 0..=u16::MAX {
    let next = last.wrapping_add(1);
    assert_eq!(
      ring.observe(Post),
      Ok(Some(Publish {
        direction,
        index: next
      }))
    );
    assert_eq!(ring.entry(last), Ok(None));
    let available = ring.entry(next)?;
    let entry = available.ok_or(Invalid)?;
    assert_eq!(entry.value, last.rem_euclid(SIZE));
    let operation = entry.id;
    let _saved = first.get_or_insert(operation);
    assert_eq!(
      ring.observe(Completed {
        operation,
        head: 0,
        length: 1
      }),
      Ok(None)
    );
    assert_eq!(
      ring.observe(Completed {
        operation,
        head: 0,
        length: 0
      }),
      Ok(Some(Release { length: 0 }))
    );
  }

  assert_eq!(ring.entry(0), Ok(None));
  assert_eq!(
    ring.observe(Post),
    Ok(Some(Publish {
      direction,
      index: 1
    }))
  );
  let operation = first.ok_or(Invalid)?;
  assert_eq!(
    ring.observe(Completed {
      operation,
      head: 0,
      length: 0,
    }),
    Ok(None)
  );
  assert_eq!(ring.pending(), Ok(Some(1)));
  Ok(())
}

#[test]
fn wakeups_do_not_extend_an_outstanding_transmit_deadline() {
  let mut watchdog = Watchdog::default();

  for tick in 1..=32 {
    assert_eq!(
      watchdog.observe(Sample {
        pending: Some(1),
        tick
      }),
      Ok(None)
    );
  }

  assert_eq!(
    watchdog.observe(Sample {
      pending: Some(1),
      tick: 33
    }),
    Ok(Some(Stalled))
  );
  assert_eq!(
    watchdog.observe(Sample {
      pending: None,
      tick: 34
    }),
    Ok(None)
  );
  assert_eq!(
    watchdog.observe(Sample {
      pending: Some(2),
      tick: 40
    }),
    Ok(None)
  );
  assert_eq!(
    watchdog.observe(Sample {
      pending: Some(3),
      tick: 72
    }),
    Ok(None)
  );
  assert_eq!(
    watchdog.observe(Sample {
      pending: None,
      tick: 130
    }),
    Ok(None)
  );
}

#[test]
fn a_receive_completion_cannot_restart_a_saved_transmit_deadline() -> Result<(), Invalid> {
  let Ok(mut receive) = Ring::initialize(&Direction::Receive, None);
  let Ok(mut transmit) = Ring::initialize(&Direction::Transmit, None);

  for (ring, direction) in [
    (&mut receive.state, Direction::Receive),
    (&mut transmit.state, Direction::Transmit),
  ] {
    assert_eq!(
      ring.observe(Post),
      Ok(Some(Publish {
        index: 1,
        direction
      }))
    );
  }

  let mut watchdog = Watchdog::Idle;
  let Ok(pending) = transmit.state.pending();
  assert_eq!(watchdog.observe(Sample { pending, tick: 100 }), Ok(None));
  let available = receive.state.entry(1)?;
  let entry = available.ok_or(Invalid)?;
  assert_eq!(
    transmit.state.observe(Completed {
      operation: entry.id,
      head: 0,
      length: 0,
    }),
    Ok(None)
  );
  assert_eq!(
    receive.state.observe(Completed {
      operation: entry.id,
      head: 0,
      length: 24
    }),
    Ok(Some(Release { length: 24 }))
  );
  assert_eq!(receive.state.pending(), Ok(None));
  let Ok(saved) = Ring::initialize(&Direction::Transmit, Some(transmit.state));
  assert_eq!(saved.effect, None);
  assert_eq!(saved.state.pending(), Ok(Some(1)));
  let Ok(mut resumed) = Watchdog::initialize(&(), Some(watchdog));
  assert_eq!(
    resumed.state.observe(Sample { pending, tick: 99 }),
    Ok(None)
  );
  assert_eq!(
    resumed.state.observe(Sample { pending, tick: 132 }),
    Ok(Some(Stalled))
  );
  assert_eq!(Stalled.services(), Ok([Service::Network].as_slice()));
  Ok(())
}
