//! TrueType bytecode decoder.

#[cfg(test)]
use super::OperandEncoding;
use super::{InlineOperands, Instruction, Opcode};

#[derive(Copy, Clone, Debug)]
pub struct DecodeError;

impl core::fmt::Display for DecodeError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.write_str("unexpected end of bytecode")
  }
}

#[derive(Copy, Clone)]
pub struct Decoder<'a> {
  pub bytecode: &'a [u8],
  pub pc: u64,
}

impl<'a> Decoder<'a> {
  pub fn new(bytecode: &'a [u8], pc: u64) -> Result<Self, console_core_never::Never> {
    Ok(Self { bytecode, pc })
  }

  pub fn decode(&mut self) -> Result<Option<Instruction<'a>>, DecodeError> {
    let Ok(position) = console_core_number_conversion::index(self.pc);
    let byte = match self.bytecode.get(position) {
      Some(byte) => *byte,
      None => return Ok(None),
    };
    let Ok(opcode) = Opcode::from_byte(byte);
    self.decode_inner(opcode).map(Some)
  }

  fn decode_inner(&mut self, opcode: Opcode) -> Result<Instruction<'a>, DecodeError> {
    let Ok(mut opcode_len) = opcode.len();
    let count_len = self.decode_count_len(&mut opcode_len)?;

    let opcode_len_2 = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(opcode_len);
      migrated_value
    };
    let pc = self.pc;
    let next_pc = ::core::primitive::u64::wrapping_add(pc, opcode_len_2);

    let inline_start = ::core::primitive::u64::wrapping_add(
      ::core::primitive::u64::wrapping_add(pc, 1),
      count_len,
    );
    let inline_size = ::core::primitive::u64::wrapping_sub(next_pc, inline_start);
    let mut inline_operands = InlineOperands::default();

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(inline_size),
      &::core::convert::identity(0),
    ) {
      ::core::cmp::Ordering::Greater => {
        let Ok(value_3) = console_core_number_conversion::indices(
          inline_start..::core::primitive::u64::wrapping_add(inline_start, inline_size),
        );

        let bytecode = self.bytecode.get(value_3).ok_or(DecodeError)?;
        inline_operands.bytes = bytecode;
        let Ok(encoding) = opcode.operand_encoding();
        inline_operands.encoding = encoding;
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    {
      let (explicit_arithmetic_amount, explicit_arithmetic_place) = (opcode_len_2, &mut self.pc);
      *explicit_arithmetic_place = ::core::primitive::u64::wrapping_add(
        *explicit_arithmetic_place,
        explicit_arithmetic_amount,
      )
    };

    Ok(Instruction {
      opcode,
      inline_operands,
      pc,
    })
  }

  fn decode_count_len(&mut self, opcode_len: &mut i32) -> Result<u64, DecodeError> {
    let mut count_len = 0;

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(*opcode_len),
      &::core::convert::identity(0),
    ) {
      ::core::cmp::Ordering::Less => {
        let Ok(value_2) =
          console_core_number_conversion::index(::core::primitive::u64::wrapping_add(self.pc, 1));

        let inline_count =
          ::core::result::Result::<&_, _>::copied(self.bytecode.get(value_2).ok_or(DecodeError))?;
        *opcode_len = ::core::primitive::i32::wrapping_add(
          ::core::primitive::i32::wrapping_mul(opcode_len.abs(), {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i32>(inline_count);
            migrated_value
          }),
          2,
        );
        count_len = 1;
      }
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {}
    }

    Ok(count_len)
  }
}

impl<'a> Iterator for Decoder<'a> {
  type Item = Result<Instruction<'a>, DecodeError>;

  fn next(&mut self) -> Option<Self::Item> {
    self.decode().transpose()
  }
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn decode_all(
  bytecode: &[u8],
  pc: u64,
) -> Result<
  impl Iterator<Item = Result<Instruction<'_>, DecodeError>> + '_ + Clone,
  console_core_never::Never,
> {
  Decoder::new(bytecode, pc)
}

#[cfg(test)]
mod tests {
  use super::{Opcode, OperandEncoding};

  #[test]
  fn end_and_truncated_operands_leave_the_cursor_at_the_next_opcode()
  -> Result<(), super::DecodeError> {
    let Ok(mut decoder) = super::Decoder::new(&[0x30, 0xB0], 0);
    let first = decoder.decode()?;
    assert_eq!(first.map(|instruction| instruction.pc), Some(0));
    assert!(matches!(decoder.decode(), Err(super::DecodeError)));
    assert_eq!(decoder.pc, 1);
    assert!(matches!(decoder.next(), Some(Err(super::DecodeError))));
    let Ok(mut empty) = super::Decoder::new(&[], 0);
    let end = empty.decode()?;
    assert_eq!(end.map(|instruction| instruction.pc), None);
    let next = empty.next().transpose()?;
    assert_eq!(next.map(|instruction| instruction.pc), None);
    assert_eq!(empty.pc, 0);
    Ok(())
  }

  #[test]
  fn mixed_ops() -> Result<(), crate::test_support::Failure> {
    let mut enc = Encoder::default();

    let cases: &[(Opcode, &[i16])] = &[
      (Opcode::PUSHB100, &[1, 2, 3, 255, 5]),
      (Opcode::PUSHW010, &[-1, 4508, -3]),
      (Opcode::IUP0, &[]),
      (Opcode::NPUSHB, &[55; 255]),
      (Opcode::MDRP00110, &[]),
      (Opcode::NPUSHW, &[i16::MIN; 32]),
      (Opcode::LOOPCALL, &[]),
      (Opcode::FLIPOFF, &[]),
      (
        Opcode::PUSHW011,
        &[
          i16::MIN,
          ::core::primitive::i16::wrapping_div(i16::MIN, 2),
          i16::MAX,
          ::core::primitive::i16::wrapping_div(i16::MAX, 2),
        ],
      ),
      (Opcode::GETVARIATION, &[]),
    ];
    for (opcode, values) in cases {
      match values.len() {
        1.. => {
          enc.encode_push(values)?;
        }
        0 => {
          let Ok(()) = enc.encode(*opcode);
        }
      }
    }

    let Ok(parsed_decode_all) = super::decode_all(&enc.0, 0);
    let instructions = parsed_decode_all.collect::<Result<Vec<_>, _>>();
    let all_ins =
      crate::test_support::fixture_value(instructions, "encoded bytecode instructions")?;

    for (ins, (expected_opcode, expected_values)) in all_ins.iter().zip(cases) {
      assert_eq!(ins.opcode, *expected_opcode);
      let Ok(parsed_values) = ins.inline_operands.values();
      let values = parsed_values
        .map(|v| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(v);
          migrated_value
        })
        .collect::<Vec<_>>();
      assert_eq!(&values, expected_values);
    }

    Ok(())
  }

  #[test]
  fn non_push_ops() -> Result<(), super::DecodeError> {
    let non_push_ops: Vec<_> = (0..=255)
      .flat_map(|byte| {
        match {
          let Ok(parsed) = Opcode::from_byte(byte);
          parsed
        }
        .operand_encoding()
        {
          Ok(OperandEncoding::NoInlineOperands) => Some(byte),
          Ok(OperandEncoding::Bytes | OperandEncoding::WordArray) => None,
        }
      })
      .collect();
    let Ok(parsed_decode_all_2) = super::decode_all(&non_push_ops, 0);
    let decoded: Vec<_> = parsed_decode_all_2
      .map(|instruction| {
        instruction.map(|ins| {
          let Ok(byte) = ins.opcode.to_byte();
          byte
        })
      })
      .collect::<Result<_, _>>()?;
    assert_eq!(non_push_ops, decoded);
    Ok(())
  }

  #[test]
  fn real_bytecode() -> Result<(), super::DecodeError> {
    let bytecode = [
      181, 5, 1, 9, 3, 1, 76, 75, 176, 45, 80, 88, 64, 35, 0, 3, 0, 9, 7, 3, 9, 105, 6, 4, 2, 1,
      1, 2, 97, 5, 1, 2, 2, 109, 77, 11, 8, 2, 7, 7, 0, 95, 10, 1, 0, 0, 107, 0, 78, 27, 64, 41,
      0, 7, 8, 0, 8, 7, 114, 0, 3, 0, 9, 8, 3, 9, 105, 6, 4, 2, 1, 1, 2, 97, 5, 1, 2, 2, 109, 77,
      11, 1, 8, 8, 0, 95, 10, 1, 0, 0, 107, 0, 78, 89, 64, 31, 37, 36, 1, 0, 40, 38, 36, 44, 37,
      44, 34, 32, 27, 25, 24, 23, 22, 20, 17, 16, 12, 10, 9, 8, 0, 35, 1, 35, 12, 13, 22, 43,
    ];

    let expected = [
      "PUSHB[5] 5 1 9 3 1 76",
      "MPPEM",
      "PUSHB[0] 45",
      "LT",
      "IF",
      "NPUSHB 0 3 0 9 7 3 9 105 6 4 2 1 1 2 97 5 1 2 2 109 77 11 8 2 7 7 0 95 10 1 0 0 107 0 78",
      "ELSE",
      "NPUSHB 0 7 8 0 8 7 114 0 3 0 9 8 3 9 105 6 4 2 1 1 2 97 5 1 2 2 109 77 11 1 8 8 0 95 10 1 0 0 107 0 78",
      "EIF",
      "NPUSHB 37 36 1 0 40 38 36 44 37 44 34 32 27 25 24 23 22 20 17 16 12 10 9 8 0 35 1 35 12 13 22",
      "CALL",
    ];
    let Ok(parsed_decode_all_3) = super::decode_all(&bytecode, 0);
    let decoded_asm: Vec<_> = parsed_decode_all_3
      .map(|instruction| instruction.map(|ins| ins.to_string()))
      .collect::<Result<_, _>>()?;
    assert_eq!(decoded_asm, expected);
    Ok(())
  }

  #[derive(Default)]
  struct Encoder(Vec<u8>);

  impl Encoder {
    fn encode(&mut self, opcode: Opcode) -> Result<(), console_core_never::Never> {
      assert_eq!(
        opcode.operand_encoding(),
        Ok(OperandEncoding::NoInlineOperands),
        "use the encode_push method instead"
      );
      let Ok(raw) = opcode.to_byte();
      self.0.push(raw);
      Ok(())
    }

    fn encode_push(&mut self, values: &[i16]) -> Result<(), core::num::TryFromIntError> {
      let count = u8::try_from(values.len())?;

      match count {
        0 => return Ok(()),
        _nonempty => {}
      }

      #[derive(Clone, Copy)]
      enum PushWidth {
        Byte,
        Word,
      }

      let mut encoding = PushWidth::Byte;

      for value in values {
        match *value {
          0..=255 => {}
          _word => {
            encoding = PushWidth::Word;
            break;
          }
        }
      }

      let opcode = match (encoding, count) {
        (PushWidth::Byte, 1..=8) => Opcode::PUSHB000,
        (PushWidth::Word, 1..=8) => Opcode::PUSHW000,
        (PushWidth::Byte, _) => Opcode::NPUSHB,
        (PushWidth::Word, _) => Opcode::NPUSHW,
      };
      let Ok(raw) = opcode.to_byte();

      match count {
        1..=8 => self.0.push(raw.wrapping_add(count).wrapping_sub(1)),
        _extended => self.0.extend([raw, count]),
      }

      match encoding {
        PushWidth::Byte => self.0.extend(values.iter().map(|&value| {
          let Ok(byte) = console_core_number_conversion::wrapped::<_, u8>(value);
          byte
        })),
        PushWidth::Word => self
          .0
          .extend(values.iter().flat_map(|value| value.to_be_bytes())),
      }

      Ok(())
    }
  }
}
