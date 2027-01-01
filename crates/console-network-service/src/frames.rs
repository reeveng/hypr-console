//! A single Ethernet frame in each direction per link. The protocol works
//! only with copies. Device headers, queue descriptors, DMA and reset remain
//! with the adapter. The driver validates the completion generation before
//! returning a transmit slot and discards both slots when the link closes.

use console_core_networking::device::{Device, DeviceCapabilities, ReceiveToken, TransmitToken};
use console_core_networking::time::Instant;
use console_core_never::Never;
use console_core_number_conversion::index;

const EMPTY: [u8; 1514] = [0; _];

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
  InvalidLength,
  Occupied,
  Exhausted,
  UnexpectedCompletion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
  generation: u64,
  number: u64,
}

enum Transmission {
  Available,
  Queued(u32),
  Submitted(u32),
  Invalid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
  pub frames: u64,
  pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterOverflow;

#[doc = "Ethernet lengths at the service boundary, excluding device headers."]
#[doc = "A submission hands a frame to the adapter. A matching completion releases"]
#[doc = "its slot and says nothing about receipt at the peer."]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
  pub generation: u64,
  pub delivered: Traffic,
  pub submitted: Traffic,
  pub completed: Traffic,
}

impl Activity {
  fn record(
    mut self,
    length: u32,
    select: fn(&mut Self) -> &mut Traffic,
  ) -> Result<Self, CounterOverflow> {
    let counter = select(&mut self);
    let frames = counter.frames.checked_add(1).ok_or(CounterOverflow)?;
    let bytes = counter
      .bytes
      .checked_add(u64::from(length))
      .ok_or(CounterOverflow)?;
    *counter = Traffic { frames, bytes };
    Ok(self)
  }
}

pub struct Frames {
  last: Ticket,
  activity: Result<Activity, CounterOverflow>,
  incoming: Option<Incoming>,
  outgoing: [u8; 1514],
  transmission: Transmission,
}

impl Frames {
  #[doc = "The owner supplies a fresh generation for each opening of this link."]
  pub fn new(generation: u64) -> Result<Self, Never> {
    Ok(Self {
      last: Ticket {
        generation,
        number: 0,
      },
      activity: Ok(Activity {
        generation,
        ..Activity::default()
      }),
      incoming: None,
      outgoing: EMPTY,
      transmission: Transmission::Available,
    })
  }

  #[doc = "A snapshot belongs to this opening only. Overflow leaves a gap for"]
  #[doc = "the rest of the generation without interrupting the data path."]
  pub fn activity(&self) -> Result<Activity, CounterOverflow> {
    self.activity
  }

  pub fn receive_space(&self) -> Result<Option<()>, Never> {
    Ok(self.incoming.is_none().then_some(()))
  }

  pub fn deliver(&mut self, frame: &[u8]) -> Result<(), Fault> {
    let Ok(space) = self.receive_space();
    space.ok_or(Fault::Occupied)?;
    let length = u32::try_from(frame.len()).map_err(|_| Fault::InvalidLength)?;
    let mut bytes = EMPTY;
    let payload = bytes.get_mut(..frame.len()).ok_or(Fault::InvalidLength)?;
    (length >= 14).then_some(()).ok_or(Fault::InvalidLength)?;

    for (byte, source) in payload.iter_mut().zip(frame) {
      *byte = *source;
    }

    self.incoming = Some(Incoming { bytes, length });
    self.activity = self
      .activity
      .and_then(|a| a.record(length, |t| &mut t.delivered));
    Ok(())
  }

  #[doc = "Only the matching ticket can release this slot after submission."]
  pub fn submit(&mut self) -> Result<Option<(Ticket, &[u8])>, Fault> {
    match self.transmission {
      Transmission::Available | Transmission::Submitted(_) => Ok(None),
      Transmission::Invalid => Err(Fault::InvalidLength),
      Transmission::Queued(length) => {
        let Ok(end) = index(length);
        let frame = self.outgoing.get(..end).ok_or(Fault::InvalidLength)?;
        let number = self.last.number.checked_add(1).ok_or(Fault::Exhausted)?;
        self.last.number = number;
        self.transmission = Transmission::Submitted(length);
        self.activity = self
          .activity
          .and_then(|a| a.record(length, |t| &mut t.submitted));
        Ok(Some((self.last, frame)))
      }
    }
  }

  pub fn complete(&mut self, ticket: Ticket) -> Result<(), Fault> {
    (ticket == self.last)
      .then_some(())
      .ok_or(Fault::UnexpectedCompletion)?;

    match self.transmission {
      Transmission::Submitted(length) => {
        self.transmission = Transmission::Available;
        self.activity = self
          .activity
          .and_then(|a| a.record(length, |t| &mut t.completed));
        Ok(())
      }
      Transmission::Available | Transmission::Queued(_) | Transmission::Invalid => {
        Err(Fault::UnexpectedCompletion)
      }
    }
  }

  fn available(&self) -> Result<Option<()>, Never> {
    Ok(matches!(self.transmission, Transmission::Available).then_some(()))
  }
}

pub struct Incoming {
  bytes: [u8; 1514],
  length: u32,
}

impl ReceiveToken for Incoming {
  fn consume<T, F: FnOnce(&[u8]) -> T>(self, read: F) -> T {
    let Ok(end) = index(self.length);

    match self.bytes.get(..end) {
      Some(frame) => read(frame),
      None => read(&[]),
    }
  }
}

pub struct Outgoing<'a>(&'a mut Frames);

impl TransmitToken for Outgoing<'_> {
  fn consume<T, F: FnOnce(&mut [u8]) -> T>(self, length: u32, write: F) -> T {
    let Ok(end) = index(length);

    match (length, self.0.outgoing.get_mut(..end)) {
      (14.., Some(frame)) => {
        frame.fill(0);
        let result = write(frame);
        self.0.transmission = Transmission::Queued(length);
        result
      }
      _ => {
        self.0.transmission = Transmission::Invalid;
        write(&mut [])
      }
    }
  }
}

impl Device for Frames {
  type ReceiveToken<'a> = Incoming;
  type TransmitToken<'a> = Outgoing<'a>;

  fn receive(&mut self, _: Instant) -> Option<(Incoming, Outgoing<'_>)> {
    let Ok(available) = self.available();
    available?;
    let packet = self.incoming.take()?;
    Some((packet, Outgoing(self)))
  }

  fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
    let Ok(available) = self.available();
    available?;
    Some(Outgoing(self))
  }

  fn capabilities(&self) -> DeviceCapabilities {
    let mut capabilities = DeviceCapabilities::default();
    let Ok(limit) = console_core_number_conversion::fitted::<_, u32>(EMPTY.len());
    capabilities.max_transmission_unit = limit;
    capabilities.max_burst_size = Some(1);
    capabilities
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn overflow_marks_a_gap_without_blocking_traffic() -> Result<(), Fault> {
    let Ok(mut link) = Frames::new(1);
    link.activity = Ok(Activity {
      generation: 1,
      delivered: Traffic {
        frames: 1,
        bytes: u64::MAX,
      },
      ..Activity::default()
    });
    link.deliver(&[1; 14])?;
    assert_eq!(link.activity(), Err(CounterOverflow));
    let (incoming, outgoing) = link.receive(Instant::ZERO).ok_or(Fault::Occupied)?;
    incoming.consume(|bytes| assert_eq!(bytes, [1; 14]));
    outgoing.consume(14, |bytes| bytes.fill(2));
    let submission = link.submit()?;
    let (ticket, bytes) = submission.ok_or(Fault::Occupied)?;
    assert_eq!(bytes, [2; 14]);
    link.complete(ticket)?;
    assert_eq!(link.activity(), Err(CounterOverflow));
    Ok(())
  }
}
