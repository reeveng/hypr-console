//! Instruction decoding and dispatch.

use console_core_font_reading::tables::glyf::bytecode::Opcode;
use console_core_never::Never;

use super::{super::program::Program, Engine, HintError, HintErrorKind, Instruction, OpResult};

const MAX_RUN_INSTRUCTIONS: u32 = 1_000_000;

enum Operation<'a> {
  Direct(fn(&mut Engine<'a>) -> OpResult),
  Variant(fn(&mut Engine<'a>, u8) -> OpResult),
  Delta(fn(&mut Engine<'a>, Opcode) -> OpResult),
  Push,
  NoEffect,
}

impl<'a> Engine<'a> {
  pub fn run_program(
    &mut self,
    program: Program,
    validation: crate::Validation,
  ) -> Result<(), HintError> {
    let Ok(()) = self.reset(program, validation);
    self.run()
  }

  pub fn reset(&mut self, program: Program, validation: crate::Validation) -> Result<(), Never> {
    let Ok(()) = self.program.reset(program);

    {
      let Ok(value) = self.graphics.reset();
      value
    };

    self.graphics.is_pedantic =
      crate::Pedantry::from(matches!(validation, crate::Validation::Pedantic));
    let Ok(()) = self.loop_budget.reset();

    match program {
      Program::Font => {
        let Ok(()) = self.definitions.functions.reset();
        let Ok(()) = self.definitions.instructions.reset();
      }
      Program::ControlValue => {
        self.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
      }
      Program::Glyph => {
        match self.graphics.instruct_control & 2 {
          0 => {}
          _ => {
            {
              let Ok(value) = self.graphics.reset_retained();
              value
            };
          }
        }

        let Ok(compatibility) = self.graphics.initial_backward_compatibility();

        self.graphics.backward_compatibility = compatibility;
      }
    }

    Ok(())
  }

  pub fn run(&mut self) -> Result<(), HintError> {
    for dispatched in 0..=MAX_RUN_INSTRUCTIONS {
      let decoded = self.decode()?;
      let ins = match decoded {
        Some(ins) => ins,
        None => return Ok(()),
      };
      self.run_dispatched(dispatched, ins)?;
    }

    Ok(())
  }

  fn run_dispatched(&mut self, dispatched: u32, ins: Instruction<'_>) -> Result<(), HintError> {
    self.dispatch(&ins)?;

    (!(dispatched == MAX_RUN_INSTRUCTIONS))
      .then_some(())
      .ok_or(HintError {
        program: self.program.current,
        glyph_id: None,
        pc: ins.pc,
        opcode: Some(ins.opcode),
        kind: HintErrorKind::ExceededExecutionBudget,
      })?;
    Ok(())
  }

  pub fn decode(&mut self) -> Result<Option<Instruction<'a>>, HintError> {
    let decoded = match self.program.decoder.decode() {
      Some(decoded) => decoded,
      None => return Ok(None),
    };
    let ins = decoded.map_err(|_decode_error| HintError {
      program: self.program.current,
      glyph_id: None,
      pc: self.program.decoder.pc,
      opcode: None,
      kind: HintErrorKind::UnexpectedEndOfBytecode,
    })?;
    Ok(Some(ins))
  }

  pub fn dispatch(&mut self, ins: &Instruction) -> Result<(), HintError> {
    let current_program = self.program.current;
    self.dispatch_inner(ins).map_err(|kind| HintError {
      program: current_program,
      glyph_id: None,
      pc: ins.pc,
      opcode: Some(ins.opcode),
      kind,
    })
  }

  fn dispatch_inner(&mut self, ins: &Instruction) -> OpResult {
    let Ok(byte) = ins.opcode.to_byte();
    let Ok(index) = console_core_number_conversion::index(byte);

    match Self::OPERATIONS.get(index) {
      Some((_, operation)) => self.execute(operation, ins, byte),
      None => self.dispatch_extended(ins, byte),
    }
  }

  fn execute(&mut self, operation: &Operation<'a>, ins: &Instruction, byte: u8) -> OpResult {
    match operation {
      Operation::Direct(run) => run(self),
      Operation::Variant(run) => run(self, byte),
      Operation::Delta(run) => run(self, ins.opcode),
      Operation::Push => self.op_push(&ins.inline_operands),
      Operation::NoEffect => Ok(()),
    }
  }

  fn dispatch_extended(&mut self, ins: &Instruction, byte: u8) -> OpResult {
    match byte {
      0xb0..=0xbf => self.op_push(&ins.inline_operands),
      0xc0..=0xdf => self.op_mdrp(byte),
      0xe0..=0xff => self.op_mirp(byte),
      _ => self.op_unknown(byte),
    }
  }

  const OPERATIONS: &'a [(Opcode, Operation<'a>); 0x93] = &[
    (
      Opcode::SVTCA0,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (
      Opcode::SVTCA1,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (
      Opcode::SPVTCA0,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (
      Opcode::SPVTCA1,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (
      Opcode::SFVTCA0,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (
      Opcode::SFVTCA1,
      Operation::Variant(Self::set_vectors_to_axis),
    ),
    (Opcode::SPVTL0, Operation::Variant(Self::set_vector_to_line)),
    (Opcode::SPVTL1, Operation::Variant(Self::set_vector_to_line)),
    (Opcode::SFVTL0, Operation::Variant(Self::set_vector_to_line)),
    (Opcode::SFVTL1, Operation::Variant(Self::set_vector_to_line)),
    (Opcode::SPVFS, Operation::Direct(Self::op_spvfs)),
    (Opcode::SFVFS, Operation::Direct(Self::op_sfvfs)),
    (Opcode::GPV, Operation::Direct(Self::op_gpv)),
    (Opcode::GFV, Operation::Direct(Self::op_gfv)),
    (Opcode::SFVTPV, Operation::Direct(Self::op_sfvtpv)),
    (Opcode::ISECT, Operation::Direct(Self::op_isect)),
    (Opcode::SRP0, Operation::Direct(Self::op_srp0)),
    (Opcode::SRP1, Operation::Direct(Self::op_srp1)),
    (Opcode::SRP2, Operation::Direct(Self::op_srp2)),
    (Opcode::SZP0, Operation::Direct(Self::op_szp0)),
    (Opcode::SZP1, Operation::Direct(Self::op_szp1)),
    (Opcode::SZP2, Operation::Direct(Self::op_szp2)),
    (Opcode::SZPS, Operation::Direct(Self::op_szps)),
    (Opcode::SLOOP, Operation::Direct(Self::op_sloop)),
    (Opcode::RTG, Operation::Direct(Self::op_rtg)),
    (Opcode::RTHG, Operation::Direct(Self::op_rthg)),
    (Opcode::SMD, Operation::Direct(Self::op_smd)),
    (Opcode::ELSE, Operation::Direct(Self::op_else)),
    (Opcode::JMPR, Operation::Direct(Self::op_jmpr)),
    (Opcode::SCVTCI, Operation::Direct(Self::op_scvtci)),
    (Opcode::SSWCI, Operation::Direct(Self::op_sswci)),
    (Opcode::SSW, Operation::Direct(Self::op_ssw)),
    (Opcode::DUP, Operation::Direct(Self::op_dup)),
    (Opcode::POP, Operation::Direct(Self::op_pop)),
    (Opcode::CLEAR, Operation::Direct(Self::op_clear)),
    (Opcode::SWAP, Operation::Direct(Self::op_swap)),
    (Opcode::DEPTH, Operation::Direct(Self::op_depth)),
    (Opcode::CINDEX, Operation::Direct(Self::op_cindex)),
    (Opcode::MINDEX, Operation::Direct(Self::op_mindex)),
    (Opcode::ALIGNPTS, Operation::Direct(Self::op_alignpts)),
    (Opcode::INS28, Operation::Variant(Self::op_unknown)),
    (Opcode::UTP, Operation::Direct(Self::op_utp)),
    (Opcode::LOOPCALL, Operation::Direct(Self::op_loopcall)),
    (Opcode::CALL, Operation::Direct(Self::op_call)),
    (Opcode::FDEF, Operation::Direct(Self::op_fdef)),
    (Opcode::ENDF, Operation::Direct(Self::op_endf)),
    (Opcode::MDAP0, Operation::Variant(Self::op_mdap)),
    (Opcode::MDAP1, Operation::Variant(Self::op_mdap)),
    (Opcode::IUP0, Operation::Variant(Self::op_iup)),
    (Opcode::IUP1, Operation::Variant(Self::op_iup)),
    (Opcode::SHP0, Operation::Variant(Self::op_shp)),
    (Opcode::SHP1, Operation::Variant(Self::op_shp)),
    (Opcode::SHC0, Operation::Variant(Self::op_shc)),
    (Opcode::SHC1, Operation::Variant(Self::op_shc)),
    (Opcode::SHZ0, Operation::Variant(Self::op_shz)),
    (Opcode::SHZ1, Operation::Variant(Self::op_shz)),
    (Opcode::SHPIX, Operation::Direct(Self::op_shpix)),
    (Opcode::IP, Operation::Direct(Self::op_ip)),
    (Opcode::MSIRP0, Operation::Variant(Self::op_msirp)),
    (Opcode::MSIRP1, Operation::Variant(Self::op_msirp)),
    (Opcode::ALIGNRP, Operation::Direct(Self::op_alignrp)),
    (Opcode::RTDG, Operation::Direct(Self::op_rtdg)),
    (Opcode::MIAP0, Operation::Variant(Self::op_miap)),
    (Opcode::MIAP1, Operation::Variant(Self::op_miap)),
    (Opcode::NPUSHB, Operation::Push),
    (Opcode::NPUSHW, Operation::Push),
    (Opcode::WS, Operation::Direct(Self::op_ws)),
    (Opcode::RS, Operation::Direct(Self::op_rs)),
    (Opcode::WCVTP, Operation::Direct(Self::op_wcvtp)),
    (Opcode::RCVT, Operation::Direct(Self::op_rcvt)),
    (Opcode::GC0, Operation::Variant(Self::op_gc)),
    (Opcode::GC1, Operation::Variant(Self::op_gc)),
    (Opcode::SCFS, Operation::Direct(Self::op_scfs)),
    (Opcode::MD0, Operation::Variant(Self::op_md)),
    (Opcode::MD1, Operation::Variant(Self::op_md)),
    (Opcode::MPPEM, Operation::Direct(Self::op_mppem)),
    (Opcode::MPS, Operation::Direct(Self::op_mps)),
    (Opcode::FLIPON, Operation::Direct(Self::op_flipon)),
    (Opcode::FLIPOFF, Operation::Direct(Self::op_flipoff)),
    (Opcode::DEBUG, Operation::Direct(Self::op_pop)),
    (Opcode::LT, Operation::Direct(Self::op_lt)),
    (Opcode::LTEQ, Operation::Direct(Self::op_lteq)),
    (Opcode::GT, Operation::Direct(Self::op_gt)),
    (Opcode::GTEQ, Operation::Direct(Self::op_gteq)),
    (Opcode::EQ, Operation::Direct(Self::op_eq)),
    (Opcode::NEQ, Operation::Direct(Self::op_neq)),
    (Opcode::ODD, Operation::Direct(Self::op_odd)),
    (Opcode::EVEN, Operation::Direct(Self::op_even)),
    (Opcode::IF, Operation::Direct(Self::op_if)),
    (Opcode::EIF, Operation::Direct(Self::op_eif)),
    (Opcode::AND, Operation::Direct(Self::op_and)),
    (Opcode::OR, Operation::Direct(Self::op_or)),
    (Opcode::NOT, Operation::Direct(Self::op_not)),
    (Opcode::DELTAP1, Operation::Delta(Self::op_deltap)),
    (Opcode::SDB, Operation::Direct(Self::op_sdb)),
    (Opcode::SDS, Operation::Direct(Self::op_sds)),
    (Opcode::ADD, Operation::Direct(Self::op_add)),
    (Opcode::SUB, Operation::Direct(Self::op_sub)),
    (Opcode::DIV, Operation::Direct(Self::op_div)),
    (Opcode::MUL, Operation::Direct(Self::op_mul)),
    (Opcode::ABS, Operation::Direct(Self::op_abs)),
    (Opcode::NEG, Operation::Direct(Self::op_neg)),
    (Opcode::FLOOR, Operation::Direct(Self::op_floor)),
    (Opcode::CEILING, Operation::Direct(Self::op_ceiling)),
    (Opcode::ROUND00, Operation::Direct(Self::op_round)),
    (Opcode::ROUND01, Operation::Direct(Self::op_round)),
    (Opcode::ROUND10, Operation::Direct(Self::op_round)),
    (Opcode::ROUND11, Operation::Direct(Self::op_round)),
    (Opcode::NROUND00, Operation::NoEffect),
    (Opcode::NROUND01, Operation::NoEffect),
    (Opcode::NROUND10, Operation::NoEffect),
    (Opcode::NROUND11, Operation::NoEffect),
    (Opcode::WCVTF, Operation::Direct(Self::op_wcvtf)),
    (Opcode::DELTAP2, Operation::Delta(Self::op_deltap)),
    (Opcode::DELTAP3, Operation::Delta(Self::op_deltap)),
    (Opcode::DELTAC1, Operation::Delta(Self::op_deltac)),
    (Opcode::DELTAC2, Operation::Delta(Self::op_deltac)),
    (Opcode::DELTAC3, Operation::Delta(Self::op_deltac)),
    (Opcode::SROUND, Operation::Direct(Self::op_sround)),
    (Opcode::S45ROUND, Operation::Direct(Self::op_s45round)),
    (Opcode::JROT, Operation::Direct(Self::op_jrot)),
    (Opcode::JROF, Operation::Direct(Self::op_jrof)),
    (Opcode::ROFF, Operation::Direct(Self::op_roff)),
    (Opcode::INS7B, Operation::Variant(Self::op_unknown)),
    (Opcode::RUTG, Operation::Direct(Self::op_rutg)),
    (Opcode::RDTG, Operation::Direct(Self::op_rdtg)),
    (Opcode::SANGW, Operation::Direct(Self::op_sangw)),
    (Opcode::AA, Operation::NoEffect),
    (Opcode::FLIPPT, Operation::Direct(Self::op_flippt)),
    (Opcode::FLIPRGON, Operation::Direct(Self::op_fliprgon)),
    (Opcode::FLIPRGOFF, Operation::Direct(Self::op_fliprgoff)),
    (Opcode::INS83, Operation::Variant(Self::op_unknown)),
    (Opcode::INS84, Operation::Variant(Self::op_unknown)),
    (Opcode::SCANCTRL, Operation::Direct(Self::op_scanctrl)),
    (Opcode::SDPVTL0, Operation::Variant(Self::op_sdpvtl)),
    (Opcode::SDPVTL1, Operation::Variant(Self::op_sdpvtl)),
    (Opcode::GETINFO, Operation::Direct(Self::op_getinfo)),
    (Opcode::IDEF, Operation::Direct(Self::op_idef)),
    (Opcode::ROLL, Operation::Direct(Self::op_roll)),
    (Opcode::MAX, Operation::Direct(Self::op_max)),
    (Opcode::MIN, Operation::Direct(Self::op_min)),
    (Opcode::SCANTYPE, Operation::Direct(Self::op_scantype)),
    (Opcode::INSTCTRL, Operation::Direct(Self::op_instctrl)),
    (Opcode::INS8F, Operation::Variant(Self::op_unknown)),
    (Opcode::INS90, Operation::Variant(Self::op_unknown)),
    (
      Opcode::GETVARIATION,
      Operation::Direct(Self::op_getvariation),
    ),
    (Opcode::GETDATA, Operation::Direct(Self::op_getdata)),
  ];
}

#[cfg(test)]
mod tests {
  use super::Engine;

  #[test]
  fn dispatch_table_follows_truetype_byte_order() {
    for (byte, (opcode, _)) in (0u8..=0x92).zip(Engine::OPERATIONS) {
      assert_eq!(opcode.to_byte(), Ok(byte));
    }
  }
}
