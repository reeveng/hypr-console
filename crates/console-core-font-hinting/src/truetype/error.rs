//! Hinting error definitions.

use console_core_font_reading::tables::glyf::bytecode::{DecodeError, Opcode};

use super::program::Program;
use console_core_font_reading::types::GlyphId;

console_core_failures::failure! {
  #[derive(Clone, PartialEq, Debug)]
  pub enum HintErrorKind {
    UnexpectedEndOfBytecode => "unexpected end of bytecode",
    UnhandledOpcode(opcode: Opcode) => "unhandled instruction opcode {opcode}",
    DefinitionInGlyphProgram =>
      "function or instruction definition present in glyph program",
    NestedDefinition => "nested function or instruction definition",
    DefinitionTooLarge =>
      "function or instruction definition exceeded the maximum size of 64k",
    TooManyDefinitions => "too many function or instruction definitions",
    InvalidDefinition(key: i32) => "function or instruction definition {key} not found",
    ValueStackOverflow => "value stack overflow",
    ValueStackUnderflow => "value stack underflow",
    CallStackOverflow => "call stack overflow",
    CallStackUnderflow => "call stack underflow",
    InvalidStackValue(value: i32) =>
      "stack value {value} was invalid for the current operation",
    InvalidPointIndex(index: u64) => "point index {index} was out of bounds",
    InvalidPointRange(start: u64, end: u64) =>
      "point range {start}..{end} was out of bounds",
    InvalidContourIndex(index: u64) => "contour index {index} was out of bounds",
    InvalidCvtIndex(index: u64) => "cvt index {index} was out of bounds",
    InvalidStorageIndex(index: u64) => "storage area index {index} was out of bounds",
    InvalidOutlineBufferLength => "caller-provided outline buffers have invalid lengths",
    DivideByZero => "attempt to divide by 0",
    InvalidZoneIndex(index: i32) =>
      "zone index {index} was invalid (only 0 or 1 are permitted)",
    NegativeLoopCounter => "attempt to set the loop counter to a negative value",
    InvalidJump => "the target of a jump instruction was invalid",
    ExceededExecutionBudget => "too many instructions executed",
  }
}

impl From<DecodeError> for HintErrorKind {
  fn from(_: DecodeError) -> Self {
    Self::UnexpectedEndOfBytecode
  }
}

#[derive(Clone, Debug)]
pub struct HintError {
  pub program: Program,
  pub glyph_id: Option<GlyphId>,
  pub pc: u64,
  pub opcode: Option<Opcode>,
  pub kind: HintErrorKind,
}

impl core::fmt::Display for HintError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self.program {
      Program::ControlValue => write!(f, "prep")?,
      Program::Font => write!(f, "fpgm")?,
      Program::Glyph => write!(f, "glyf")?,
    }

    self.fmt_glyph_id(f)
  }
}

impl HintError {
  fn fmt_glyph_id(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self.glyph_id {
      Some(glyph_id) => {
        write!(f, "[{}]", {
          let Ok(value) = glyph_id.to_u32();
          value
        })?;
      }
      None => {}
    }

    let (opcode, colon) = match self.opcode {
      Some(opcode) => (
        {
          let Ok(parsed) = opcode.name();
          parsed
        },
        ":",
      ),
      None => ("", ""),
    };
    write!(f, "@{}:{opcode}{colon} {}", self.pc, self.kind)
  }
}

impl core::error::Error for HintError {}
