use console_core_arithmetic::WithinLimitsAdd;
#[path = "../src/virtio_network/clients.rs"]
mod clients;

use console_kernel::interprocess_communication::supervised::Failure;

#[test]
fn two_clients_keep_independent_receipts_and_only_one_reconnects() -> Result<(), Failure> {
  let mut clients = clients::Clients::start()?;
  let pending = clients.request()?;
  let late = clients.retire(pending)?;
  let retry = clients.retry(late)?;
  clients.finish(retry, 42)
}

#[path = "../src/virtio_network/ring.rs"]
mod ring;

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

#[path = "../src/virtio_network/dhcp.rs"]
mod dhcp;

use ring::{CAPACITY, Direction, Invalid, Ring, SIZE};

#[test]
fn the_only_buffer_stays_owned_until_a_matching_completion() -> Result<(), Invalid> {
  let mut ring = Ring::default();
  assert_eq!(Direction::Receive.number(), Ok(0));
  assert_eq!(Direction::Transmit.number(), Ok(1));
  assert_eq!(ring.entry(1), Err(Invalid));
  assert_eq!(ring.post(), Ok(1));
  assert_eq!(ring.post(), Err(Invalid));
  assert_eq!(ring.entry(0), Ok(None));
  assert_eq!(ring.entry(2), Err(Invalid));

  for (head, length) in [
    (0, 23),
    (0, CAPACITY.within_limits_add(1)),
    (1, 24),
    (u32::MAX, 512),
  ] {
    assert_eq!(
      ring.complete(Direction::Receive, 1, (head, length)),
      Err(Invalid)
    );
  }

  assert_eq!(ring.pending(), Ok(Some(1)));
  ring.complete(Direction::Receive, 1, (0, CAPACITY))?;
  assert_eq!(ring.complete(Direction::Receive, 1, (0, 24)), Err(Invalid));
  assert_eq!(ring.pending(), Ok(None));
  Ok(())
}

#[test]
fn ring_positions_wrap_without_replaying_the_previous_completion() -> Result<(), Invalid> {
  let mut ring = Ring::default();

  for last in 0..=u16::MAX {
    let next = ring.post()?;
    assert_eq!(next, last.wrapping_add(1));
    assert_eq!(ring.entry(next), Ok(Some(last.rem_euclid(SIZE))));
    assert_eq!(
      ring.complete(Direction::Transmit, last, (0, 0)),
      Err(Invalid)
    );
    assert_eq!(
      ring.complete(Direction::Transmit, next, (0, 1)),
      Err(Invalid)
    );
    ring.complete(Direction::Transmit, next, (0, 0))?;
  }

  assert_eq!(ring.entry(0), Ok(None));
  assert_eq!(ring.post(), Ok(1));
  Ok(())
}

#[test]
fn an_offer_belongs_to_one_attempt_and_one_adapter() -> Result<(), Invalid> {
  fn reject_truncated_offers(current: [u8; 4], packet: &[u8]) -> Result<(), Invalid> {
    for length in 0..244 {
      let truncated = packet.get(..length).ok_or(Invalid)?;
      assert_eq!(dhcp::offer(truncated, current), Err(Error::Frame));
    }

    Ok(())
  }

  let current = *b"NET2";
  let Ok(mut packet) = dhcp::discover(current);

  for (offset, value) in [(0, 2), (16, 10), (18, 2), (19, 15), (242, 2)] {
    let byte = packet.get_mut(offset).ok_or(Invalid)?;
    *byte = value;
  }

  assert_eq!(dhcp::offer(&packet, current), Ok(Some([10, 0, 2, 15])));
  assert_eq!(dhcp::offer(&packet, *b"NET1"), Ok(None));

  reject_truncated_offers(current, &packet)?;

  for offset in [0, 4, 28, 236, 241, 242] {
    let mut broken = packet;
    let byte = broken.get_mut(offset).ok_or(Invalid)?;
    *byte ^= 1;
    assert!(matches!(
      dhcp::offer(&broken, current),
      Ok(None) | Err(Error::Frame)
    ));
  }

  Ok(())
}

#[test]
fn wakeups_do_not_extend_an_outstanding_transmit_deadline() -> Result<(), ring::Stalled> {
  let mut watchdog = ring::Watchdog::default();

  for tick in 1..=32 {
    watchdog.observe(Some(1), tick)?;
  }

  assert_eq!(watchdog.observe(Some(1), 33), Err(ring::Stalled));
  watchdog.observe(None, 34)?;
  watchdog.observe(Some(2), 40)?;
  watchdog.observe(Some(3), 72)?;
  watchdog.observe(None, 130)
}

#[path = "../src/virtio_network/supervision.rs"]
mod supervision;

use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_time::Duration;
use supervision::{Error, Stage, Transport};

struct Faults {
  calls: Vec<Stage>,
  refusal: Option<Error>,
}

impl Transport for Faults {
  fn exchange(&mut self, stage: Stage) -> Result<[u8; 4], Error> {
    self.calls.push(stage);

    match self.refusal.take() {
      Some(error) => Err(error),
      None => Err(Error::Stalled),
    }
  }

  fn elapsed() -> Result<Duration, Never> {
    Ok(Duration::ZERO)
  }
}

#[test]
fn reset_failure_and_combined_scope_failure_must_stop_before_replacement() {
  for fault in [
    Error::Reset,
    Error::Scope,
    Error::Allocation,
    Error::Discovery,
    Error::Queue,
    Error::Completion,
    Error::Socket,
    Error::Timeout,
    Error::Frame,
  ] {
    let expected = core::mem::discriminant(&fault);
    let mut device = Faults {
      calls: Vec::new(),
      refusal: Some(fault),
    };
    let outcome = supervision::check().run(&mut device);
    assert_eq!(
      outcome.map_err(|refusal| core::mem::discriminant(&refusal)),
      Err(expected)
    );
    assert_eq!(device.calls, [Stage::First]);
  }
}

#[test]
fn the_replacement_cannot_restart_indefinitely() {
  let mut device = Faults {
    calls: Vec::new(),
    refusal: None,
  };
  assert_eq!(supervision::check().run(&mut device), Err(Error::Stalled));
  assert_eq!(device.calls, [Stage::First, Stage::Replacement]);
}
