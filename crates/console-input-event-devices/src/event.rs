//! One event, as the kernel lays out `input_event` on this machine.
//!
//! Sixteen bytes of time, then a type, a code and a value, little-endian: the
//! width of the time is already a fact about the architecture, so the order is
//! said with it rather than left to whatever the compiler ran on. Readers can keep the
//! kernel timestamps for gesture timing. Synthetic events leave the timestamp
//! zero because uinput supplies its own clock.

use alloc::vec::Vec;

use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic};

use crate::codes::{EventType, SynchronizationCode};

pub const LONG: u32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
  pub kind: EventType,
  pub code: u16,
  pub value: i32,
}

impl InputEvent {
  pub const REPORT: InputEvent = InputEvent {
    kind: EventType::SYNCHRONIZATION,
    code: SynchronizationCode::SYN_REPORT.0,
    value: 0,
  };

  pub fn bytes(&self) -> Result<Vec<u8>, Never> {
    let mut bytes = Vec::from([0; 16]);

    bytes.extend(self.kind.0.to_le_bytes());
    bytes.extend(self.code.to_le_bytes());
    bytes.extend(self.value.to_le_bytes());

    Ok(bytes)
  }
}

pub fn events(read: &[u8]) -> Result<Vec<InputEvent>, Never> {
  let (complete, _incomplete) = read.as_chunks::<24>();

  Ok(
    complete
      .iter()
      .map(|event| {
        let Ok(event_2) = event_in(event);

        event_2
      })
      .collect(),
  )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedEvent {
  pub timestamp: Duration,
  pub event: InputEvent,
}

pub fn timed_events(
  read: &[u8],
) -> Result<impl DoubleEndedIterator<Item = TimedEvent> + '_, Never> {
  let (complete, _incomplete) = read.as_chunks::<24>();

  Ok(complete.iter().map(|bytes| {
    let (words, _) = bytes.as_chunks::<8>();
    let timestamp = match words {
      [seconds, micros, _] => {
        let Ok(time) = event_time(*seconds, *micros);
        time
      }
      _ => Duration::ZERO,
    };
    let Ok(event) = event_in(bytes);
    TimedEvent { timestamp, event }
  }))
}

fn event_time(seconds: [u8; 8], micros: [u8; 8]) -> Result<Duration, Never> {
  let whole = u64::try_from(i64::from_le_bytes(seconds));
  let part = u64::from_le_bytes(micros);
  Ok(match (whole, part) {
    (Ok(seconds), 0..=999_999) => {
      Duration::from_secs(seconds).within_limits_add(Duration::from_micros(part))
    }
    (Err(_), _) | (Ok(_), 1_000_000..) => Duration::ZERO,
  })
}

fn event_in(bytes: &[u8; 24]) -> Result<InputEvent, Never> {
  let [
    ..,
    kind_a,
    kind_b,
    code_a,
    code_b,
    value_a,
    value_b,
    value_c,
    value_d,
  ] = *bytes;

  Ok(InputEvent {
    kind: EventType(u16::from_le_bytes([kind_a, kind_b])),
    code: u16::from_le_bytes([code_a, code_b]),
    value: i32::from_le_bytes([value_a, value_b, value_c, value_d]),
  })
}

#[cfg(test)]
mod tests {
  use alloc::boxed::Box;
  use alloc::vec;

  use super::*;
  use crate::keys::KeyCode;
  use core::error::Error;

  #[test]
  fn a_batch_keeps_submillisecond_event_spacing_across_a_second_boundary() {
    let Ok(report) = InputEvent::REPORT.bytes();
    let mut batch = Vec::new();

    for (seconds, micros) in [(7_i64, 999_750_i64), (8, 250)] {
      batch.extend(seconds.to_le_bytes());
      batch.extend(micros.to_le_bytes());
      batch.extend(report.iter().skip(16));
    }

    batch.push(0);
    let Ok(events) = timed_events(&batch);
    assert_eq!(
      events.collect::<Vec<_>>(),
      [7_999_750, 8_000_250].map(|micros| TimedEvent {
        timestamp: Duration::from_micros(micros),
        event: InputEvent::REPORT,
      })
    );
  }

  #[test]
  fn an_event_reads_back_as_itself() {
    let pressed = InputEvent {
      kind: EventType::KEY,
      code: KeyCode::BTN_SOUTH.0,
      value: 1,
    };
    let Ok(bytes) = pressed.bytes();
    let Ok(read) = events(&bytes);

    assert_eq!(bytes.len(), 24);
    assert_eq!(read, vec![pressed]);
  }

  #[test]
  fn a_torn_event_is_not_read() -> Result<(), Box<dyn Error>> {
    let Ok(whole) = InputEvent::REPORT.bytes();
    let torn = match whole.split_last() {
      Some((_, torn)) => torn,
      None => return Err(Box::from("an event with nothing in it")),
    };
    let Ok(read) = events(torn);

    assert_eq!(read, Vec::new());

    Ok(())
  }
}
