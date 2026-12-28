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
fn a_lease_needs_an_ack_for_this_attempt_and_the_selected_server() -> Result<(), Invalid> {
  let transaction = *b"NET3";
  let address = [10, 0, 2, 15];
  let Ok(mut packet) = dhcp::request(transaction, address);
  assert_eq!(packet.get(4..8), Some(transaction.as_slice()));
  assert_eq!(
    packet.get(240..256),
    Some([53, 1, 3, 50, 4, 10, 0, 2, 15, 54, 4, 10, 0, 2, 2, 255].as_slice())
  );
  prepare_reply(&mut packet, address)?;

  for kind in [2, 3, 6] {
    let message = packet.get_mut(242).ok_or(Invalid)?;
    *message = kind;
    assert_eq!(dhcp::acknowledge(&packet, transaction), Ok(None));
  }

  let ack = packet.get_mut(242).ok_or(Invalid)?;
  *ack = 5;
  assert_eq!(dhcp::offer(&packet, transaction), Ok(None));
  assert_eq!(dhcp::acknowledge(&packet, *b"NET2"), Ok(None));
  assert_eq!(dhcp::acknowledge(&packet, transaction), Ok(Some(address)));
  Ok(())
}

fn prepare_reply(packet: &mut [u8], address: [u8; 4]) -> Result<(), Invalid> {
  let opcode = packet.first_mut().ok_or(Invalid)?;
  *opcode = 2;
  let offered = packet.get_mut(16..20).ok_or(Invalid)?;
  let field = <&mut [u8; 4]>::try_from(offered).map_err(|_width| Invalid)?;
  *field = address;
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

#[path = "../src/virtio_network/resolver.rs"]
mod resolver;

#[test]
fn the_fixture_requires_a_fresh_authoritative_address_for_its_exact_question()
-> Result<(), Invalid> {
  let Ok(query) = resolver::query(49152);
  let name = b"\x07console\x04test\0\0\x01\0\x01";
  assert_eq!(query.get(12..), Some(name.as_slice()));
  let mut answer = Vec::from([0xc0, 0, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
  answer.extend_from_slice(name);
  answer.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 10, 0, 2, 53]);
  assert_eq!(resolver::resolve(49152, &answer), Ok(Some([10, 0, 2, 53])));
  assert_eq!(resolver::resolve(49153, &answer), Ok(None));

  for (offset, _) in answer.iter().enumerate() {
    let prefix = answer.get(..offset).ok_or(Invalid)?;
    assert_eq!(resolver::resolve(49152, prefix), Ok(None));

    for bit in [1, 2, 4, 8, 16, 32, 64, 128] {
      let mut changed = answer.clone();
      let byte = changed.get_mut(offset).ok_or(Invalid)?;
      *byte ^= bit;
      assert_eq!(resolver::resolve(49152, &changed), Ok(None));
    }
  }

  answer.push(0);
  assert_eq!(resolver::resolve(49152, &answer), Ok(None));
  Ok(())
}

#[path = "../src/virtio_network/protocol.rs"]
mod protocol;

mod downloads {
  use super::{Error, Invalid, dhcp, prepare_reply, protocol};
  use console_core_state_machine::{
    EffectDependencies, Service, SingleEffectMachine, portable::Effect,
  };
  use protocol::{Attempt, Command, Datagram, Phase, Reply, Resource, Response};

  const PORT: u16 = 49152;
  const SERVER: [u8; 4] = [10, 0, 2, 53];
  const GATEWAY: [u8; 4] = [10, 0, 2, 2];
  const TOKEN: [u8; 8] = [0, 3, 0, 1, 1, 2, 3, 4];
  const DNS: &[u8] = b"\xc0\0\x84\0\0\x01\0\x01\0\0\0\0\x07console\x04test\0\0\x01\0\x01\xc0\x0c\0\x01\0\x01\0\0\0\0\0\x04\x0a\0\x02\x35";

  struct Recorder {
    calls: Vec<Command>,
    fail: Option<Command>,
    incoming: Option<Datagram<'static>>,
    reads: u32,
  }

  impl protocol::Socket for Recorder {
    fn receive(&mut self) -> Result<Option<Datagram<'_>>, Error> {
      use console_core_arithmetic::WithinLimitsAdd;
      self.reads = self.reads.within_limits_add(1);
      Ok(self.incoming.take())
    }

    fn send(&mut self, command: Command) -> Result<(), Error> {
      self.calls.push(command);
      (self.fail != Some(command))
        .then_some(())
        .ok_or(Error::Socket)
    }
  }

  fn reply(transaction: [u8; 4], kind: u8) -> Result<[u8; 300], Invalid> {
    let Ok(mut packet) = dhcp::discover(transaction);
    prepare_reply(&mut packet, [10, 0, 2, 15])?;
    let message = packet.get_mut(242).ok_or(Invalid)?;
    *message = kind;
    Ok(packet)
  }

  #[test]
  fn terminal_states_ignore_further_input_and_keep_the_original_result() {
    let answer = Phase::Answer(Response::Value([1, 2, 3, 4]));
    let Ok(done) = Reply::handle(Ok(answer), Err(Error::Frame));
    assert_eq!(done.state, Ok(answer));
    assert_eq!(done.effect, None);

    let Ok(failed) = Reply::handle(Err(Error::Socket), Ok(Reply::Lease));
    assert_eq!(failed.state, Err(Error::Socket));
    assert_eq!(failed.effect, None);
    let Ok(resumed) = Reply::initialize(&Attempt::Replace, Some(failed.state));
    assert_eq!(resumed.state, Err(Error::Socket));
    assert_eq!(resumed.effect, None);
  }

  #[test]
  fn a_probe_stops_at_its_own_offer_without_requesting_a_lease() -> Result<(), Invalid> {
    for (attempt, xid) in [(Attempt::Stall, *b"NET1"), (Attempt::Replace, *b"NET2")] {
      let Ok(start) = Reply::initialize(&attempt, None);
      assert_eq!(start.effect, Some(Command::Discover(attempt)));
      let offer = reply(xid, 2)?;
      let packet = Datagram {
        address: GATEWAY,
        port: 67,
        bytes: &offer,
      };
      let Ok(result) = packet.apply(Phase::Waiting(attempt));
      assert_eq!(
        result.state,
        Ok(Phase::Answer(Response::Value([10, 0, 2, 15])))
      );
      assert_eq!(result.effect, None);
    }

    Ok(())
  }

  #[test]
  fn another_lease_or_a_stale_question_cannot_start_a_transfer() -> Result<(), Invalid> {
    let xid = u32::from(PORT).to_be_bytes();
    let mut lease = reply(xid, 5)?;
    prepare_reply(&mut lease, [10, 0, 2, 16])?;
    let leasing = Phase::Leasing(PORT, Resource::Token);
    let packet = Datagram {
      address: GATEWAY,
      port: 67,
      bytes: &lease,
    };
    let Ok(result) = packet.apply(leasing);
    assert_eq!(result.state, Ok(leasing));
    assert_eq!(result.effect, None);
    let resolving = Phase::Resolving(49153, Resource::Token);
    let stale = Datagram {
      address: SERVER,
      port: 53,
      bytes: DNS,
    };
    let Ok(ignored) = stale.apply(resolving);
    assert_eq!(ignored.state, Ok(resolving));
    assert_eq!(ignored.effect, None);
    Ok(())
  }

  #[test]
  fn only_the_current_exchange_can_publish_a_complete_download() -> Result<(), Invalid> {
    let xid = u32::from(PORT).to_be_bytes();
    let offer = reply(xid, 2)?;
    let lease = reply(xid, 5)?;
    let attempt = Attempt::Fetch(PORT, Resource::Token);
    let waiting = Phase::Waiting(attempt);
    let leasing = Phase::Leasing(PORT, Resource::Token);
    let resolving = Phase::Resolving(PORT, Resource::Token);
    let fetching = Phase::Fetching(Resource::Token);
    let finished = Phase::Answer(Response::Value([1, 2, 3, 4]));
    let Ok(start) = Reply::initialize(&attempt, None);
    assert_eq!(start.state, Ok(waiting));
    assert_eq!(start.effect, Some(Command::Discover(attempt)));

    for (from, address, port, bytes, next, command) in [
      (waiting, SERVER, 67, offer.as_slice(), waiting, None),
      (waiting, GATEWAY, 68, &offer, waiting, None),
      (waiting, GATEWAY, 67, &lease, waiting, None),
      (
        waiting,
        GATEWAY,
        67,
        &offer,
        leasing,
        Some(Command::Lease(PORT)),
      ),
      (leasing, GATEWAY, 67, &offer, leasing, None),
      (leasing, SERVER, 67, &lease, leasing, None),
      (
        leasing,
        GATEWAY,
        67,
        &lease,
        resolving,
        Some(Command::Resolve(PORT)),
      ),
      (resolving, GATEWAY, 53, DNS, resolving, None),
      (resolving, SERVER, 67, DNS, resolving, None),
      (
        resolving,
        SERVER,
        53,
        DNS,
        fetching,
        Some(Command::Fetch(Resource::Token)),
      ),
      (fetching, GATEWAY, 2222, &TOKEN, fetching, None),
      (
        fetching,
        SERVER,
        2222,
        &TOKEN,
        finished,
        Some(Command::Acknowledge(2222)),
      ),
      (finished, SERVER, 2222, &TOKEN, finished, None),
    ] {
      let Ok(turn) = Datagram {
        address,
        port,
        bytes,
      }
      .apply(from);
      assert_eq!(turn.state, Ok(next));
      assert_eq!(turn.effect, command);
    }

    Ok(())
  }

  #[test]
  fn a_failed_acknowledgement_never_publishes_the_answer() {
    let packet = Datagram {
      address: SERVER,
      port: 4321,
      bytes: &TOKEN,
    };
    let command = Command::Acknowledge(4321);
    let mut socket = Recorder {
      calls: Vec::new(),
      fail: Some(command),
      incoming: Some(packet),
      reads: 0,
    };
    let pending = protocol::poll(
      Attempt::Fetch(PORT, Resource::Token),
      Some(Phase::Fetching(Resource::Token)),
    );
    assert_eq!(socket.reads, 0);
    assert!(socket.calls.is_empty());
    assert_eq!(pending.run(&mut socket), Err(Error::Socket));
    assert_eq!(socket.reads, 1);
    assert_eq!(socket.calls, [command]);
    assert_eq!(command.services(), Ok([Service::Network].as_slice()));
  }

  #[test]
  fn discovery_and_completed_downloads_do_not_consume_a_datagram() -> Result<(), Error> {
    let mut socket = Recorder {
      calls: Vec::new(),
      fail: None,
      incoming: None,
      reads: 0,
    };
    let attempt = Attempt::Fetch(PORT, Resource::Token);
    let waiting = protocol::poll(attempt, None).run(&mut socket)?;
    assert_eq!(waiting, Phase::Waiting(attempt));
    assert_eq!(socket.reads, 0);
    assert_eq!(
      protocol::poll(attempt, Some(waiting)).run(&mut socket),
      Ok(waiting)
    );
    let finished = Phase::Answer(Response::Value([1, 2, 3, 4]));
    assert_eq!(
      protocol::poll(attempt, Some(finished)).run(&mut socket),
      Ok(finished)
    );
    assert_eq!(socket.reads, 1);
    assert_eq!(socket.calls, [Command::Discover(attempt)]);
    Ok(())
  }

  #[test]
  fn only_the_requested_block_size_can_be_acknowledged() -> Result<(), Invalid> {
    let mut data = [0; 45];
    let header = data.first_chunk_mut::<4>().ok_or(Invalid)?;
    *header = [0, 3, 0, 1];

    for (resource, expected) in [
      (Resource::First, 44),
      (Resource::Last, 44),
      (Resource::Token, 8),
    ] {
      for length in 0..=45 {
        let bytes = data.get(..length).ok_or(Invalid)?;
        let packet = Datagram {
          address: SERVER,
          port: 42,
          bytes,
        };
        let Ok(turn) = packet.apply(Phase::Fetching(resource));
        assert_eq!(
          turn.effect,
          (length == expected).then_some(Command::Acknowledge(42))
        );
        assert_eq!(matches!(turn.state, Err(Error::Frame)), length != expected);
      }
    }

    Ok(())
  }
}

#[test]
fn link_reuse_requires_clean_retirement_and_a_fresh_port() {
  let answer = Ok(protocol::Response::Value([0; 4]));
  assert_eq!(protocol::next_port(49152, &answer), Ok(Some(49153)));
  assert_eq!(protocol::next_port(u16::MAX, &answer), Ok(None));

  for fault in [Error::Timeout, Error::Stalled, Error::Frame, Error::Socket] {
    assert_eq!(protocol::next_port(49152, &Err(fault)), Ok(Some(49153)));
  }

  for fault in [
    Error::Allocation,
    Error::Discovery,
    Error::Queue,
    Error::Reset,
    Error::Completion,
    Error::Scope,
    Error::Route(Failure::Offline),
  ] {
    assert_eq!(protocol::next_port(49152, &Err(fault)), Ok(None));
  }
}
