//! An interruption retries the same suffix. A short read commits only the
//! returned prefix. The next offset matters only if more input is required.
use super::Effect;
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::checked_index;

pub enum ReadProgress {
  Interrupted,
  Bytes(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadFailure<E> {
  Source(E),
  UnexpectedEof,
  InvalidCount,
  OffsetOverflow,
  Endless(console_core_iteration::Endless),
}

#[doc = "Report the number of bytes written into the start of the buffer."]
#[doc = "Zero indicates end of input."]
pub trait ReadAt {
  type Error;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> Result<ReadProgress, Self::Error>;
}

struct Pending<'buffer> {
  offset: u64,
  remaining: &'buffer mut [u8],
}

impl Pending<'_> {
  fn advance<E>(self, count: u64) -> Result<Step<Self, ()>, ReadFailure<E>> {
    let used = checked_index(count).map_err(|_wide| ReadFailure::InvalidCount)?;
    let remaining = self
      .remaining
      .get_mut(used..)
      .ok_or(ReadFailure::InvalidCount)?;

    match remaining {
      [] => Ok(Step::Halt(())),
      [_, ..] => {
        let offset = self
          .offset
          .checked_add(count)
          .ok_or(ReadFailure::OffsetOverflow)?;

        Ok(Step::Again(Self { offset, remaining }))
      }
    }
  }

  fn read<P: ReadAt>(self, source: &mut P) -> Result<Step<Self, ()>, ReadFailure<P::Error>> {
    let progress = source
      .read_at(self.offset, self.remaining)
      .map_err(ReadFailure::Source)?;

    match progress {
      ReadProgress::Bytes(0) => Err(ReadFailure::UnexpectedEof),
      ReadProgress::Bytes(bytes) => self.advance(bytes),
      ReadProgress::Interrupted => Ok(Step::Again(self)),
    }
  }
}

#[must_use = "supply a positioned reader to fill the requested range"]
pub fn read_exact_at<P: ReadAt>(
  offset: u64,
  into: &mut [u8],
) -> impl Effect<(), ReadFailure<P::Error>, P> {
  move |source: &mut P| match into {
    [] => Ok(()),
    [_, ..] => fill(offset, into, source),
  }
}

fn fill<P: ReadAt>(
  offset: u64,
  into: &mut [u8],
  source: &mut P,
) -> Result<(), ReadFailure<P::Error>> {
  let pending = Pending {
    offset,
    remaining: into,
  };
  iterate((pending, source), |(state, reader)| {
    Ok(match state.read(reader) {
      Ok(Step::Again(next)) => Step::Again((next, reader)),
      Ok(Step::Halt(())) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })
  .map_err(ReadFailure::Endless)
  .flatten()
}
