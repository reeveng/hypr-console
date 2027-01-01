//! Hosted cost of the same checked command with three ownership strategies.
//! The kernel call machine runs locally. No mappings, devices or privileges change.
//! Allocation, warmup and full-buffer validation are outside each timed interval.

#![forbid(unsafe_code)]

use console_core_computer_concepts::{ByteCount, Equality};
use console_core_number_conversion::index;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::interprocess_communication::{
  Call, Effect, Event, Outcome, Packet, QueueCleanup, Receipt, RequestIdentifier, State,
};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use std::hint::black_box;
use std::io;

#[derive(Clone, Copy, Debug)]
enum Route {
  Copy,
  Move,
  Command,
}

#[derive(Clone, Copy, Debug)]
enum Work {
  FirstByte,
  WholeBuffer,
}

impl TryFrom<u64> for Work {
  type Error = io::Error;

  fn try_from(value: u64) -> io::Result<Self> {
    match value {
      1 => Ok(Self::FirstByte),
      2 => Ok(Self::WholeBuffer),
      _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
    }
  }
}

impl From<Work> for u64 {
  fn from(work: Work) -> Self {
    match work {
      Work::FirstByte => 1,
      Work::WholeBuffer => 2,
    }
  }
}

#[derive(Clone, Copy)]
struct Workload {
  size: ByteCount,
  iterations: u32,
  work: Work,
}

struct Buffer(Box<[u8]>);

impl Buffer {
  fn allocate(bytes: ByteCount) -> io::Result<Self> {
    match bytes {
      ByteCount(1..=1_048_576) => {}
      ByteCount(_) => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    }

    let Ok(requested) = index(bytes.0);
    let mut buffer = Vec::new();
    buffer
      .try_reserve_exact(requested.min(1_048_576))
      .map_err(io::Error::other)?;
    buffer.resize(requested.min(1_048_576), 0);
    Ok(Self(buffer.into_boxed_slice()))
  }

  #[inline(never)]
  fn update(&mut self, work: Work) -> io::Result<u8> {
    let (first, rest) = self
      .0
      .split_first_mut()
      .ok_or(io::ErrorKind::InvalidInput)?;
    *first = !*first;

    match work {
      Work::FirstByte => {}
      Work::WholeBuffer => {
        for byte in rest {
          *byte = !*byte;
        }
      }
    }

    Ok(*first)
  }

  #[inline(never)]
  fn transferred(mut self, work: Work) -> io::Result<(Self, u8)> {
    let reply = self.update(work)?;
    Ok((self, reply))
  }

  fn copy_from(&mut self, source: &Self) -> io::Result<()> {
    match Equality::from(self.0.len() == source.0.len()) {
      Equality::Unequal => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
      Equality::Equal => {}
    }

    self.0.copy_from_slice(black_box(&source.0));
    black_box(&self.0);
    Ok(())
  }
}

enum Payload {
  Copy { client: Buffer, service: Buffer },
  Move(Buffer),
  Command { service: Buffer },
}

impl Payload {
  fn new(route: Route, bytes: ByteCount) -> io::Result<Self> {
    let buffer = Buffer::allocate(bytes)?;

    match route {
      Route::Copy => {
        let service = Buffer::allocate(bytes)?;
        Ok(Self::Copy {
          client: buffer,
          service,
        })
      }
      Route::Move => Ok(Self::Move(buffer)),
      Route::Command => Ok(Self::Command { service: buffer }),
    }
  }

  fn execute(self, work: Work) -> io::Result<(Self, u8)> {
    match self {
      Self::Copy {
        mut client,
        mut service,
      } => {
        service.copy_from(&client)?;
        let reply = service.update(work)?;
        client.copy_from(&service)?;
        Ok((Self::Copy { client, service }, reply))
      }
      Self::Move(buffer) => {
        let (returned, reply) = buffer.transferred(work)?;
        Ok((Self::Move(returned), reply))
      }
      Self::Command { mut service } => {
        let reply = service.update(work)?;
        Ok((Self::Command { service }, reply))
      }
    }
  }

  fn verify(&self, work: Work, last: u8) -> io::Result<()> {
    let buffer = match self {
      Self::Copy { client, .. } => client,
      Self::Move(returned) => returned,
      Self::Command { service } => service,
    };

    let (first, rest) = buffer.0.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    let expected = match work {
      Work::FirstByte => 0,
      Work::WholeBuffer => last,
    };

    for byte in rest {
      if *byte != expected {
        return Err(io::Error::other("unexpected buffer contents"));
      }
    }

    match Equality::from(*first == last) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(io::Error::other("unexpected response byte")),
    }
  }
}

fn transition(state: State, event: Event, expected: Effect) -> io::Result<State> {
  let Ok(step) = Call::handle(state, black_box(event));

  match Equality::from(step.effect == Some(expected)) {
    Equality::Equal => Ok(step.state),
    Equality::Unequal => Err(io::Error::other("unexpected call transition")),
  }
}

fn run(mut payload: Payload, work: Work, iterations: u32) -> io::Result<Payload> {
  let mut state = State::EMPTY;
  let mut expected_byte = 0_u8;

  for sequence in 1..=iterations {
    let identifier = RequestIdentifier(u64::from(sequence));
    expected_byte = !expected_byte;
    let packet = Packet {
      identifier,
      operation: None,
      value: u64::from(work),
    };
    let next = transition(state, Event::Submit(packet), Effect::Reserved)?;
    let received = transition(next, Event::Receive(packet), Effect::Received)?;
    let command = Work::try_from(black_box(packet.value))?;
    let (returned, reply) = payload.execute(command)?;
    payload = returned;
    let receipt = Receipt {
      packet,
      outcome: Outcome::Reply(u64::from(expected_byte)),
    };
    let event = Event::Reply {
      identifier,
      value: u64::from(reply),
    };
    let expected = Effect::Refunded {
      receipt,
      cleanup: QueueCleanup::None,
    };
    let replied = transition(received, event, expected)?;
    let claimed = transition(replied, Event::Take(identifier), Effect::Claimed(receipt))?;
    state = claimed;
  }

  let Ok(reserved) = state.reserved();

  match reserved {
    0 => {}
    _ => return Err(io::Error::other("a completed call retained credit")),
  }

  black_box(&payload);
  Ok(payload)
}

fn trial(route: Route, workload: Workload, sample: u32) -> io::Result<()> {
  let Workload {
    size: bytes,
    iterations,
    work,
  } = workload;
  let payload = Payload::new(route, bytes)?;
  let warm = run(payload, work, 128)?;
  warm.verify(work, 0)?;
  let Ok(start) = SystemMonotonicClock::observe();
  let finished = run(warm, work, iterations)?;
  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
  let last = match iterations & 1 {
    0 => 0,
    _ => u8::MAX,
  };
  finished.verify(work, last)?;
  let average = elapsed.as_secs_f64() * 1_000_000_000.0 / f64::from(iterations);
  println!(
    "{work:?},{route:?},{},{sample},{iterations},{average:.3}",
    bytes.0
  );
  Ok(())
}

fn main() -> io::Result<()> {
  println!("work,route,bytes,trial,round_trips,ns_per_round_trip");
  let mut order = [Route::Copy, Route::Move, Route::Command];

  for (bytes, iterations) in [
    (64, 100_001),
    (4096, 50_001),
    (65_536, 4_001),
    (1_048_576, 257),
  ] {
    for work in [Work::FirstByte, Work::WholeBuffer] {
      let workload = Workload {
        size: ByteCount(bytes),
        iterations,
        work,
      };

      for sample in 1..=9 {
        for route in order {
          trial(route, workload, sample)?;
        }

        order.rotate_left(1);
      }
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn editing_the_source_after_a_copy_leaves_the_snapshot_alone() -> io::Result<()> {
    let mut original = Buffer::allocate(ByteCount(4096))?;
    let mut snapshot = Buffer::allocate(ByteCount(4096))?;
    snapshot.copy_from(&original)?;
    let _updated = original.update(Work::WholeBuffer)?;
    assert_eq!(snapshot.0.first(), Some(&0));
    assert_eq!(snapshot.0.last(), Some(&0));
    let _changed = snapshot.update(Work::FirstByte)?;
    let _restored = snapshot.update(Work::FirstByte)?;
    assert_eq!(snapshot.0.first(), Some(&0));
    assert_eq!(original.0.first(), Some(&255));
    Ok(())
  }

  #[test]
  fn a_copy_of_the_wrong_size_leaves_the_target_untouched() -> io::Result<()> {
    let source = Buffer::allocate(ByteCount(64))?;
    let mut target = Buffer::allocate(ByteCount(1))?;
    let _changed = target.update(Work::FirstByte)?;
    let fault = target.copy_from(&source).expect_err("size mismatch");
    assert_eq!(fault.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(target.0.first(), Some(&255));
    Ok(())
  }

  #[test]
  fn moving_and_returning_preserves_the_allocation() -> io::Result<()> {
    let buffer = Buffer::allocate(ByteCount(4096))?;
    let address = buffer.0.as_ptr();
    let (returned, reply) = buffer.transferred(Work::FirstByte)?;
    assert_eq!(address, returned.0.as_ptr());
    assert_eq!(reply, 255);
    Ok(())
  }

  #[test]
  fn every_route_returns_the_same_results_and_releases_credit() -> io::Result<()> {
    for route in [Route::Copy, Route::Move, Route::Command] {
      for work in [Work::FirstByte, Work::WholeBuffer] {
        let start = Payload::new(route, ByteCount(64))?;
        let odd = run(start, work, 3)?;
        odd.verify(work, 255)?;
        let fresh = Payload::new(route, ByteCount(64))?;
        let even = run(fresh, work, 4)?;
        even.verify(work, 0)?;
      }
    }

    Ok(())
  }
}
