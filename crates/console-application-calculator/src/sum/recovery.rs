//! Only the visible entry and pending operation are recoverable. There
//! is no history of keystrokes. Clear and arithmetic errors retire the item.

use super::{Failed, FiniteF64, Never, Operator, Sum, Typing, apply_key};
use console_core_schema::{Effect, Identity, Schema};
use console_core_state_machine::{Decoder, Encoder, ParseError, RecoveryRecord, Serializable};
use std::io;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Calculation {
  pub entry: String,
  pub typing: u8,
  pub operator: u8,
  pub operand: u64,
}

impl RecoveryRecord for Calculation {
  const APPLICATION: &'static str = "calculator";
  const VERSION: u8 = 1;
}

impl Serializable for Calculation {
  fn encode(&self, out: &mut Encoder) -> Result<(), Never> {
    let Ok(()) = self.entry.encode(out);
    let Ok(()) = self.typing.encode(out);
    let Ok(()) = self.operator.encode(out);
    let Ok(()) = self.operand.encode(out);
    Ok(())
  }

  fn decode(input: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let entry = Serializable::decode(input)?;
    let typing = Serializable::decode(input)?;
    let operator = Serializable::decode(input)?;
    let operand = Serializable::decode(input)?;
    Ok(Self {
      entry,
      typing,
      operator,
      operand,
    })
  }
}

impl Sum {
  pub(crate) fn snapshot(&self) -> Result<Option<Calculation>, Never> {
    match (self.failed, self == &Self::default()) {
      (Failed::Yes, _) | (_, true) => return Ok(None),
      (Failed::No, false) => self.calculation().map(Some),
    }
  }

  fn calculation(&self) -> Result<Calculation, Never> {
    let typing = match self.typing {
      Typing::Fresh => 0,
      Typing::Along => 1,
    };
    let (operator, value) = match self.waiting {
      None => (0, FiniteF64::ZERO),
      Some((number, operator)) => {
        let Ok(key) = apply_key(operator);
        (key, number)
      }
    };
    Ok(Calculation {
      entry: self.entry.clone(),
      typing,
      operator,
      operand: f64::from(value).to_bits(),
    })
  }

  pub(crate) fn restored(record: &Calculation) -> io::Result<Self> {
    let invalid = io::ErrorKind::InvalidData;
    let typing = match record.typing {
      0 => Typing::Fresh,
      1 => Typing::Along,
      _ => return Err(io::Error::from(invalid)),
    };
    let waiting = record.pending()?;
    let entry = record.valid_entry()?;

    Ok(Self {
      entry,
      waiting,
      typing,
      failed: Failed::No,
    })
  }
}

impl Calculation {
  fn pending(&self) -> io::Result<Option<(FiniteF64, Operator)>> {
    let Ok(operand) = FiniteF64::of(f64::from_bits(self.operand));
    let value = operand.ok_or(io::ErrorKind::InvalidData)?;

    match (self.operator, value == FiniteF64::ZERO) {
      (0, true) => Ok(None),
      (0, false) => Err(io::Error::from(io::ErrorKind::InvalidData)),
      (symbol, _) => {
        let Ok(operator) = Identity::SCHEMA
          .first_by_key(&Operator::VARIANTS, &symbol, |candidate| {
            let Ok(key) = apply_key(*candidate);
            key
          })
          .run(&mut ());
        let pending = operator.copied().ok_or(io::ErrorKind::InvalidData)?;
        Ok(Some((value, pending)))
      }
    }
  }

  fn valid_entry(&self) -> io::Result<String> {
    match self.entry.len() {
      0..=64 => {}
      _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
    }

    let _finite = self
      .entry
      .parse::<FiniteF64>()
      .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(self.entry.clone())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sum::Key;

  #[test]
  fn interrupted_calculation_continues_and_clear_forgets_it() -> io::Result<()> {
    let mut sum = Sum::default();

    for key in [
      Key::Digit(7),
      Key::Operator(Operator::Multiply),
      Key::Digit(2),
      Key::Point,
    ] {
      let Ok(next) = sum.press(key);
      sum = next;
    }

    let Ok(saved) = sum.snapshot();
    let bytes = saved.ok_or(io::ErrorKind::InvalidData)?;
    let restored = Sum::restored(&bytes)?;
    assert_eq!(restored, sum);
    let Ok(edited) = restored.press(Key::Digit(5));
    let Ok(result) = edited.press(Key::Equals);
    assert_eq!(result.shown(), Ok("17.5".to_owned()));
    let Ok(clear) = result.press(Key::Clear);
    assert!(matches!(clear.snapshot(), Ok(None)));
    let mut invalid = bytes;
    invalid.operand = f64::NAN.to_bits();
    assert!(
      matches!(Sum::restored(&invalid), Err(error) if error.kind() == io::ErrorKind::InvalidData)
    );
    Ok(())
  }
}
