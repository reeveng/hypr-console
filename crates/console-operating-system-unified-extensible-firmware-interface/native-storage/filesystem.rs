//! One ring-3 attempt on the session's immutable document slot. Only the
//! supervisor holds the retained receipt and can resume this generation.
//! Recovery uses one sector buffer and at most three calls. Publication uses
//! the vacancy read and two ordered write/flush pairs. No operation retries.

#![cfg_attr(not(test), no_std, no_main)]

extern crate self as console_core_never;

pub type Never = core::convert::Infallible;

#[path = "../../console-core-checksums/src/fnv1a.rs"]
pub mod fnv1a;
#[path = "../../console-operating-system-consoleos/src/publication/format.rs"]
mod format;
pub mod frame;
#[path = "filesystem_wire.rs"]
pub mod wire;
#[cfg(not(test))]
pub mod x86_64;

use format::Image;

mod block {
  pub type Sector = [u8; 512];
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Damaged;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Receipt {
  operation: u64,
  bytes: u64,
}

const VACANT: Receipt = Receipt {
  operation: 0,
  bytes: 0,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
  Published,
  Recovered,
  Conflict,
  Verified(Receipt),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sector {
  Body,
  Selector,
}

impl Image {
  fn sector(self) -> Result<Sector, Never> {
    Ok(match self {
      Self::Body(_) => Sector::Body,
      Self::Selector(_) => Sector::Selector,
    })
  }
}

trait Volume {
  fn read(&mut self, sector: Sector) -> Result<&block::Sector, Damaged>;
  fn write(&mut self, image: Image) -> Result<(), Damaged>;
  fn flush(&mut self) -> Result<(), Damaged>;
}

impl Receipt {
  fn reopen(volume: &mut impl Volume) -> Result<Self, Damaged> {
    let selector = volume.read(Sector::Selector)?;

    if selector == &format::VACANT {
      return Ok(VACANT);
    }

    let selected = format::payload::<8>(selector);
    let body = volume.read(Sector::Body)?;
    let record = format::payload::<16>(body)?;
    let Ok(actual) = format::checksum(&record);
    let expected = selected?;

    if actual != expected {
      return Err(Damaged);
    }

    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = record;
    let operation = u64::from_le_bytes([a, b, c, d, e, f, g, h]);
    let bytes = u64::from_le_bytes([i, j, k, l, m, n, o, p]);

    match operation {
      0 => Err(Damaged),
      1.. => {
        volume.flush()?;
        Ok(Self { operation, bytes })
      }
    }
  }

  fn publish(self, volume: &mut impl Volume) -> Result<Outcome, Damaged> {
    let [a, b, c, d, e, f, g, h] = self.operation.to_le_bytes();
    let [i, j, k, l, m, n, o, p] = self.bytes.to_le_bytes();
    let record = [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p];
    let Ok((body, selector)) = Image::for_receipt(record);
    volume.write(body)?;
    volume.flush()?;
    volume.write(selector)?;
    volume.flush()?;
    Ok(Outcome::Published)
  }

  fn attempt(self, retained: Self, volume: &mut impl Volume) -> Result<Outcome, Damaged> {
    match retained {
      VACANT => {}
      Self { operation: 0, .. } => return Err(Damaged),
      _ if self.operation != 0 && self != retained => return Ok(Outcome::Conflict),
      _ => {}
    }

    let reopened = Self::reopen(volume)?;

    if retained != VACANT && retained != reopened {
      return Err(Damaged);
    }

    match (self.operation, reopened) {
      (0, _) => Ok(Outcome::Verified(reopened)),
      (1.., VACANT) => self.publish(volume),
      (1.., document) if document == self => Ok(Outcome::Recovered),
      (1.., _) => Err(Damaged),
    }
  }
}

#[cfg(not(test))]
mod native {
  use super::*;
  struct Endpoint {
    handle: u64,
  }

  impl Sector {
    fn number(self) -> Result<u64, Never> {
      Ok(match self {
        Self::Body => 0,
        Self::Selector => 1,
      })
    }
  }

  impl Endpoint {
    fn invoke(&self, action: u64, sector: u64) -> Result<(), Damaged> {
      let reply = x86_64::invoke(frame::Call {
        handle: self.handle,
        argument: sector,
        action,
        value: 0,
        extra: 0,
      });
      match reply.action {
        x86_64::call::OK => Ok(()),
        _ => Err(Damaged),
      }
    }

    fn buffer(&mut self) -> &mut block::Sector {
      // SAFETY: The loader reserves the bottom 512 bytes of the stack page.
      // No borrow of this buffer survives a trap or escapes this endpoint.
      // SAFETY REVIEW: owner=filesystem process | bounds=512 mapped bytes | lifetime=exclusive endpoint borrow | synchronization=supervisor copies only while trapped
      unsafe { &mut *(wire::BUFFER as *mut block::Sector) }
    }

    fn finish(self, result: Result<Outcome, Damaged>) -> ! {
      let (status, record) = match result {
        Ok(Outcome::Published) => (wire::PUBLISHED, VACANT),
        Ok(Outcome::Recovered) => (wire::RECOVERED, VACANT),
        Ok(Outcome::Conflict) => (wire::CONFLICT, VACANT),
        Ok(Outcome::Verified(record)) => (wire::VERIFIED, record),
        Err(Damaged) => (wire::DAMAGED, VACANT),
      };

      x86_64::finish(frame::Call {
        handle: self.handle,
        argument: 0,
        action: status,
        value: record.operation,
        extra: record.bytes,
      })
    }
  }

  impl Volume for Endpoint {
    fn read(&mut self, sector: Sector) -> Result<&block::Sector, Damaged> {
      let Ok(number) = sector.number();
      self.invoke(wire::READ, number)?;
      Ok(self.buffer())
    }

    fn write(&mut self, image: Image) -> Result<(), Damaged> {
      let Ok(sector) = image.sector();
      let Ok(number) = sector.number();
      let Ok(()) = image.encode(self.buffer());
      self.invoke(wire::WRITE, number)
    }

    fn flush(&mut self) -> Result<(), Damaged> {
      self.invoke(wire::FLUSH, 0)
    }
  }

  pub(super) fn serve(entry: frame::Entry) -> ! {
    let mut volume = Endpoint {
      handle: entry.call.handle,
    };
    let request = Receipt {
      operation: entry.call.argument,
      bytes: entry.call.value,
    };
    let retained = Receipt {
      operation: entry.call.extra,
      bytes: entry.extension,
    };
    let result = request.attempt(retained, &mut volume);
    volume.finish(result)
  }
}

#[cfg(not(test))]
use native::serve;

#[cfg(test)]
mod tests {
  use super::*;

  const DOCUMENT: Receipt = Receipt {
    operation: 42,
    bytes: u64::from_le_bytes(*b"document"),
  };

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  enum Step {
    Read(Sector),
    Write(Sector),
    Flush,
  }

  const PUBLISH: [Step; 5] = [
    Step::Read(Sector::Selector),
    Step::Write(Sector::Body),
    Step::Flush,
    Step::Write(Sector::Selector),
    Step::Flush,
  ];
  const REOPEN: [Step; 3] = [
    Step::Read(Sector::Selector),
    Step::Read(Sector::Body),
    Step::Flush,
  ];

  struct Disk {
    body: block::Sector,
    selector: block::Sector,
    trace: Vec<Step>,
    refuse: Option<usize>,
  }

  impl Default for Disk {
    fn default() -> Self {
      Self {
        body: format::VACANT,
        selector: format::VACANT,
        trace: Vec::new(),
        refuse: None,
      }
    }
  }

  impl Disk {
    fn begin(&mut self, step: Step) -> Result<(), Damaged> {
      self.trace.push(step);

      match self.refuse {
        Some(limit) if self.trace.len() == limit => Err(Damaged),
        _ => Ok(()),
      }
    }
  }

  impl Volume for Disk {
    fn read(&mut self, sector: Sector) -> Result<&block::Sector, Damaged> {
      self.begin(Step::Read(sector))?;
      Ok(match sector {
        Sector::Body => &self.body,
        Sector::Selector => &self.selector,
      })
    }

    fn write(&mut self, image: Image) -> Result<(), Damaged> {
      let Ok(sector) = image.sector();
      self.begin(Step::Write(sector))?;
      let bytes = match sector {
        Sector::Body => &mut self.body,
        Sector::Selector => &mut self.selector,
      };
      let Ok(()) = image.encode(bytes);
      Ok(())
    }

    fn flush(&mut self) -> Result<(), Damaged> {
      self.begin(Step::Flush)
    }
  }

  #[test]
  fn verification_never_writes_and_retry_only_confirms_the_existing_document() {
    let mut disk = Disk::default();
    assert_eq!(
      VACANT.attempt(VACANT, &mut disk),
      Ok(Outcome::Verified(VACANT))
    );
    assert_eq!(disk.trace, [Step::Read(Sector::Selector)]);
    disk.trace.clear();
    assert_eq!(DOCUMENT.attempt(VACANT, &mut disk), Ok(Outcome::Published));
    assert_eq!(disk.trace, PUBLISH);
    assert_eq!(
      disk.body.first_chunk(),
      Some(b"CONSDOC2\x2a\0\0\0\0\0\0\0document")
    );

    for retained in [VACANT, DOCUMENT] {
      disk.trace.clear();
      assert_eq!(
        VACANT.attempt(retained, &mut disk),
        Ok(Outcome::Verified(DOCUMENT))
      );
      assert_eq!(disk.trace, REOPEN);
      disk.trace.clear();
      assert_eq!(
        DOCUMENT.attempt(retained, &mut disk),
        Ok(Outcome::Recovered)
      );
      assert_eq!(disk.trace, REOPEN);
    }
  }

  #[test]
  fn each_interruption_stops_until_a_fresh_attempt_reconciles_the_slot() {
    for limit in 1..=PUBLISH.len() {
      let mut disk = Disk {
        refuse: Some(limit),
        ..Disk::default()
      };
      assert_eq!(DOCUMENT.attempt(VACANT, &mut disk), Err(Damaged));
      assert_eq!(Some(disk.trace.as_slice()), PUBLISH.get(..limit));
      disk.refuse = None;
      disk.trace.clear();
      let result = DOCUMENT.attempt(VACANT, &mut disk);

      match limit {
        5 => {
          assert_eq!(result, Ok(Outcome::Recovered));
          assert_eq!(disk.trace, REOPEN);
        }
        _ => {
          assert_eq!(result, Ok(Outcome::Published));
          assert_eq!(disk.trace, PUBLISH);
        }
      }

      for refused in 1..=REOPEN.len() {
        disk.refuse = Some(refused);
        disk.trace.clear();
        assert_eq!(DOCUMENT.attempt(DOCUMENT, &mut disk), Err(Damaged));
        assert_eq!(Some(disk.trace.as_slice()), REOPEN.get(..refused));
      }
    }
  }

  #[test]
  fn missing_or_clashing_media_cannot_replace_the_retained_document() {
    let mut disk = Disk::default();
    let malformed = Receipt {
      operation: 0,
      ..DOCUMENT
    };
    assert_eq!(DOCUMENT.attempt(malformed, &mut disk), Err(Damaged));
    assert_eq!(disk.trace, []);
    assert_eq!(DOCUMENT.attempt(DOCUMENT, &mut disk), Err(Damaged));
    assert_eq!(disk.trace, [Step::Read(Sector::Selector)]);
    assert_eq!(DOCUMENT.attempt(VACANT, &mut disk), Ok(Outcome::Published));

    for other in [
      Receipt {
        operation: 43,
        ..DOCUMENT
      },
      Receipt {
        bytes: 0,
        ..DOCUMENT
      },
    ] {
      disk.trace.clear();
      assert_eq!(other.attempt(DOCUMENT, &mut disk), Ok(Outcome::Conflict));
      assert_eq!(disk.trace, []);
      assert_eq!(other.attempt(VACANT, &mut disk), Err(Damaged));
      assert_eq!(disk.trace, REOPEN);
      disk.trace.clear();
      assert_eq!(VACANT.attempt(other, &mut disk), Err(Damaged));
      assert_eq!(disk.trace, REOPEN);
    }
  }

  #[test]
  fn torn_headers_padding_and_checksums_never_authorize_overwrite() -> Result<(), Damaged> {
    for sector in [Sector::Body, Sector::Selector] {
      for offset in [0, 8, 16, 511] {
        let mut disk = Disk::default();
        assert_eq!(DOCUMENT.attempt(VACANT, &mut disk), Ok(Outcome::Published));
        let target = match sector {
          Sector::Body => &mut disk.body,
          Sector::Selector => &mut disk.selector,
        };
        let byte = target.get_mut(offset).ok_or(Damaged)?;
        *byte ^= 1;
        disk.trace.clear();
        assert_eq!(DOCUMENT.attempt(VACANT, &mut disk), Err(Damaged));
        assert_eq!(
          disk.trace,
          [Step::Read(Sector::Selector), Step::Read(Sector::Body)]
        );
      }
    }

    let mut disk = Disk::default();
    let Ok((body, selector)) = Image::for_receipt([0; 16]);
    let Ok(()) = body.encode(&mut disk.body);
    let Ok(()) = selector.encode(&mut disk.selector);
    assert_eq!(VACANT.attempt(VACANT, &mut disk), Err(Damaged));
    Ok(())
  }
}
