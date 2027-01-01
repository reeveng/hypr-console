use super::{Opcode, OperandEncoding};
use crate::Emptiness;

#[derive(Copy, Clone, Debug)]
pub struct Instruction<'a> {
  pub opcode: Opcode,
  pub inline_operands: InlineOperands<'a>,
  pub pc: u64,
}

impl core::fmt::Display for Instruction<'_> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(f, "{}", {
      let Ok(parsed) = self.opcode.name();
      parsed
    })?;

    let Ok(parsed_values) = self.inline_operands.values();

    for value in parsed_values {
      write!(f, " {value}")?;
    }

    Ok(())
  }
}

#[derive(Copy, Clone, Default, Debug)]
pub struct InlineOperands<'a> {
  pub(super) bytes: &'a [u8],
  pub(super) encoding: OperandEncoding,
}

impl<'a> InlineOperands<'a> {
  #[inline]
  #[allow(
    clippy::len_without_is_empty,
    reason = "is_empty returns the typed Emptiness state required by the interface"
  )]
  pub fn len(&self) -> Result<u64, console_core_never::Never> {
    Ok(match self.encoding {
      OperandEncoding::WordArray => {
        let Ok(value_1) =
          console_core_number_conversion::fitted::<_, u64>(self.bytes.len().wrapping_div(2));

        value_1
      }
      OperandEncoding::Bytes | OperandEncoding::NoInlineOperands => {
        let Ok(value_2) = console_core_number_conversion::fitted::<_, u64>(self.bytes.len());

        value_2
      }
    })
  }

  pub fn is_empty(&self) -> Result<Emptiness, console_core_never::Never> {
    Ok(match self.bytes {
      [] => Emptiness::Empty,
      [_, ..] => Emptiness::NonEmpty,
    })
  }

  #[inline]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn values(
    &self,
  ) -> Result<impl Iterator<Item = i32> + 'a + Clone + use<'a>, console_core_never::Never> {
    let (bytes, words): (&[u8], &[u8]) = match self.encoding {
      OperandEncoding::WordArray => (&[], self.bytes),
      OperandEncoding::Bytes | OperandEncoding::NoInlineOperands => (self.bytes, &[]),
    };
    Ok(
      bytes
        .iter()
        .map(|byte| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(*byte);
            migrated_value
          });
          migrated_value
        })
        .chain(words.as_chunks::<2>().0.iter().map(|pair| {
          let word = i16::from_be_bytes(*pair);

          i32::from(word)
        })),
    )
  }
}

#[cfg(any(test, feature = "scaler_test"))]
pub struct MockInlineOperands {
  bytes: Vec<u8>,
  encoding: OperandEncoding,
}

#[cfg(any(test, feature = "scaler_test"))]
impl MockInlineOperands {
  pub fn from_bytes(bytes: &[u8]) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      bytes: <::std::vec::Vec<::core::primitive::u8> as ::core::convert::From<
        &[::core::primitive::u8],
      >>::from(bytes),
      encoding: OperandEncoding::Bytes,
    })
  }

  pub fn from_words(words: &[i16]) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      bytes: words
        .iter()
        .map(|word| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(*word);
          migrated_value
        })
        .flat_map(|word| {
          vec![
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(
                ::core::primitive::u16::wrapping_shr(word, 8_u32),
              );
              migrated_value
            }),
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(word);
              migrated_value
            }),
          ]
        })
        .collect(),
      encoding: OperandEncoding::WordArray,
    })
  }

  pub fn operands(&self) -> Result<InlineOperands<'_>, console_core_never::Never> {
    Ok(InlineOperands {
      bytes: &self.bytes,
      encoding: self.encoding,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::MockInlineOperands;

  #[test]
  fn byte_operands() {
    let values = [5, 2, 85, 92, 26, 42, u8::MIN, u8::MAX];
    let Ok(mock) = MockInlineOperands::from_bytes(&values);
    let decoded = {
      let Ok(parsed) = {
        let Ok(parsed) = mock.operands();
        parsed
      }
      .values();
      parsed
    }
    .collect::<Vec<_>>();
    assert!(
      values
        .iter()
        .map(|x| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(*x);
          migrated_value
        })
        .eq(decoded.iter().copied())
    );
  }

  #[test]
  fn word_operands() {
    let values = [-5, 2, 2845, 92, -26, 42, i16::MIN, i16::MAX];
    let Ok(mock) = MockInlineOperands::from_words(&values);
    let decoded = {
      let Ok(parsed) = {
        let Ok(parsed) = mock.operands();
        parsed
      }
      .values();
      parsed
    }
    .collect::<Vec<_>>();
    assert!(
      values
        .iter()
        .map(|x| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(*x);
          migrated_value
        })
        .eq(decoded.iter().copied())
    );
  }
}
