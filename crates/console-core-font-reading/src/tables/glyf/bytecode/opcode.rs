//! TrueType hinting opcodes.
//!
//! The internal discriminants carry even parity. `from_byte` and `to_byte`
//! preserve the one-byte TrueType encoding, and ordering follows that byte.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OperandEncoding {
  #[default]
  NoInlineOperands,
  Bytes,
  WordArray,
}

struct Encoding {
  byte: u8,
  name: &'static str,
  length: i32,
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one row defines the parity-protected variant, both wire conversions, the mnemonic and the instruction length for each of the 256 opcodes"
  )
)]
macro_rules! opcodes {
  ($($byte:literal => $variant:ident = $tag:literal, $name:literal, $length:literal;)+) => {
    #[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
    #[repr(u16)]
    pub enum Opcode {
      $($variant = $tag,)+
    }

    impl Opcode {
      #[inline]
      fn decode(byte: u8) -> Result<Self, console_core_never::Never> {
        Ok(match byte {
          $($byte => Self::$variant,)+
        })
      }

      #[inline]
      fn encoding(self) -> Result<Encoding, console_core_never::Never> {
        Ok(match self {
          $(Self::$variant => Encoding { byte: $byte, name: $name, length: $length },)+
        })
      }
    }
  };
}

opcodes! {
  0x00 => SVTCA0 = 0x00, "SVTCA[y]", 1;
  0x01 => SVTCA1 = 0x101, "SVTCA[x]", 1;
  0x02 => SPVTCA0 = 0x102, "SPVTCA[y]", 1;
  0x03 => SPVTCA1 = 0x03, "SPVTCA[x]", 1;
  0x04 => SFVTCA0 = 0x104, "SFVTCA[y]", 1;
  0x05 => SFVTCA1 = 0x05, "SFVTCA[x]", 1;
  0x06 => SPVTL0 = 0x06, "SPVTL[||]", 1;
  0x07 => SPVTL1 = 0x107, "SPVTL[+]", 1;
  0x08 => SFVTL0 = 0x108, "SFVTL[||]", 1;
  0x09 => SFVTL1 = 0x09, "SFVTL[+]", 1;
  0x0A => SPVFS = 0x0A, "SPVFS", 1;
  0x0B => SFVFS = 0x10b, "SFVFS", 1;
  0x0C => GPV = 0x0C, "GPV", 1;
  0x0D => GFV = 0x10d, "GFV", 1;
  0x0E => SFVTPV = 0x10e, "SFVTPV", 1;
  0x0F => ISECT = 0x0F, "ISECT", 1;
  0x10 => SRP0 = 0x110, "SRP0", 1;
  0x11 => SRP1 = 0x11, "SRP1", 1;
  0x12 => SRP2 = 0x12, "SRP2", 1;
  0x13 => SZP0 = 0x113, "SZP0", 1;
  0x14 => SZP1 = 0x14, "SZP1", 1;
  0x15 => SZP2 = 0x115, "SZP2", 1;
  0x16 => SZPS = 0x116, "SZPS", 1;
  0x17 => SLOOP = 0x17, "SLOOP", 1;
  0x18 => RTG = 0x18, "RTG", 1;
  0x19 => RTHG = 0x119, "RTHG", 1;
  0x1A => SMD = 0x11a, "SMD", 1;
  0x1B => ELSE = 0x1B, "ELSE", 1;
  0x1C => JMPR = 0x11c, "JMPR", 1;
  0x1D => SCVTCI = 0x1D, "SCVTCI", 1;
  0x1E => SSWCI = 0x1E, "SSWCI", 1;
  0x1F => SSW = 0x11f, "SSW", 1;
  0x20 => DUP = 0x120, "DUP", 1;
  0x21 => POP = 0x21, "POP", 1;
  0x22 => CLEAR = 0x22, "CLEAR", 1;
  0x23 => SWAP = 0x123, "SWAP", 1;
  0x24 => DEPTH = 0x24, "DEPTH", 1;
  0x25 => CINDEX = 0x125, "CINDEX", 1;
  0x26 => MINDEX = 0x126, "MINDEX", 1;
  0x27 => ALIGNPTS = 0x27, "ALIGNPTS", 1;
  0x28 => INS28 = 0x28, "INS_$28", 1;
  0x29 => UTP = 0x129, "UTP", 1;
  0x2A => LOOPCALL = 0x12a, "LOOPCALL", 1;
  0x2B => CALL = 0x2B, "CALL", 1;
  0x2C => FDEF = 0x12c, "FDEF", 1;
  0x2D => ENDF = 0x2D, "ENDF", 1;
  0x2E => MDAP0 = 0x2E, "MDAP[]", 1;
  0x2F => MDAP1 = 0x12f, "MDAP[rnd]", 1;
  0x30 => IUP0 = 0x30, "IUP[y]", 1;
  0x31 => IUP1 = 0x131, "IUP[x]", 1;
  0x32 => SHP0 = 0x132, "SHP[rp2]", 1;
  0x33 => SHP1 = 0x33, "SHP[rp1]", 1;
  0x34 => SHC0 = 0x134, "SHC[rp2]", 1;
  0x35 => SHC1 = 0x35, "SHC[rp1]", 1;
  0x36 => SHZ0 = 0x36, "SHZ[rp2]", 1;
  0x37 => SHZ1 = 0x137, "SHZ[rp1]", 1;
  0x38 => SHPIX = 0x138, "SHPIX", 1;
  0x39 => IP = 0x39, "IP", 1;
  0x3A => MSIRP0 = 0x3A, "MSIRP[]", 1;
  0x3B => MSIRP1 = 0x13b, "MSIRP[rp0]", 1;
  0x3C => ALIGNRP = 0x3C, "ALIGNRP", 1;
  0x3D => RTDG = 0x13d, "RTDG", 1;
  0x3E => MIAP0 = 0x13e, "MIAP[]", 1;
  0x3F => MIAP1 = 0x3F, "MIAP[rnd]", 1;
  0x40 => NPUSHB = 0x140, "NPUSHB", -1;
  0x41 => NPUSHW = 0x41, "NPUSHW", -2;
  0x42 => WS = 0x42, "WS", 1;
  0x43 => RS = 0x143, "RS", 1;
  0x44 => WCVTP = 0x44, "WCVTP", 1;
  0x45 => RCVT = 0x145, "RCVT", 1;
  0x46 => GC0 = 0x146, "GC[curr]", 1;
  0x47 => GC1 = 0x47, "GC[orig]", 1;
  0x48 => SCFS = 0x48, "SCFS", 1;
  0x49 => MD0 = 0x149, "MD[curr]", 1;
  0x4A => MD1 = 0x14a, "MD[orig]", 1;
  0x4B => MPPEM = 0x4B, "MPPEM", 1;
  0x4C => MPS = 0x14c, "MPS", 1;
  0x4D => FLIPON = 0x4D, "FLIPON", 1;
  0x4E => FLIPOFF = 0x4E, "FLIPOFF", 1;
  0x4F => DEBUG = 0x14f, "DEBUG", 1;
  0x50 => LT = 0x50, "LT", 1;
  0x51 => LTEQ = 0x151, "LTEQ", 1;
  0x52 => GT = 0x152, "GT", 1;
  0x53 => GTEQ = 0x53, "GTEQ", 1;
  0x54 => EQ = 0x154, "EQ", 1;
  0x55 => NEQ = 0x55, "NEQ", 1;
  0x56 => ODD = 0x56, "ODD", 1;
  0x57 => EVEN = 0x157, "EVEN", 1;
  0x58 => IF = 0x158, "IF", 1;
  0x59 => EIF = 0x59, "EIF", 1;
  0x5A => AND = 0x5A, "AND", 1;
  0x5B => OR = 0x15b, "OR", 1;
  0x5C => NOT = 0x5C, "NOT", 1;
  0x5D => DELTAP1 = 0x15d, "DELTAP1", 1;
  0x5E => SDB = 0x15e, "SDB", 1;
  0x5F => SDS = 0x5F, "SDS", 1;
  0x60 => ADD = 0x60, "ADD", 1;
  0x61 => SUB = 0x161, "SUB", 1;
  0x62 => DIV = 0x162, "DIV", 1;
  0x63 => MUL = 0x63, "MUL", 1;
  0x64 => ABS = 0x164, "ABS", 1;
  0x65 => NEG = 0x65, "NEG", 1;
  0x66 => FLOOR = 0x66, "FLOOR", 1;
  0x67 => CEILING = 0x167, "CEILING", 1;
  0x68 => ROUND00 = 0x168, "ROUND[G]", 1;
  0x69 => ROUND01 = 0x69, "ROUND[B]", 1;
  0x6A => ROUND10 = 0x6A, "ROUND[W]", 1;
  0x6B => ROUND11 = 0x16b, "ROUND[]", 1;
  0x6C => NROUND00 = 0x6C, "NROUND[G]", 1;
  0x6D => NROUND01 = 0x16d, "NROUND[B]", 1;
  0x6E => NROUND10 = 0x16e, "NROUND[W]", 1;
  0x6F => NROUND11 = 0x6F, "NROUND[]", 1;
  0x70 => WCVTF = 0x170, "WCVTF", 1;
  0x71 => DELTAP2 = 0x71, "DELTAP2", 1;
  0x72 => DELTAP3 = 0x72, "DELTAP3", 1;
  0x73 => DELTAC1 = 0x173, "DELTAC1", 1;
  0x74 => DELTAC2 = 0x74, "DELTAC2", 1;
  0x75 => DELTAC3 = 0x175, "DELTAC3", 1;
  0x76 => SROUND = 0x176, "SROUND", 1;
  0x77 => S45ROUND = 0x77, "S45ROUND", 1;
  0x78 => JROT = 0x78, "JROT", 1;
  0x79 => JROF = 0x179, "JROF", 1;
  0x7A => ROFF = 0x17a, "ROFF", 1;
  0x7B => INS7B = 0x7B, "INS_$7B", 1;
  0x7C => RUTG = 0x17c, "RUTG", 1;
  0x7D => RDTG = 0x7D, "RDTG", 1;
  0x7E => SANGW = 0x7E, "SANGW", 1;
  0x7F => AA = 0x17f, "AA", 1;
  0x80 => FLIPPT = 0x180, "FLIPPT", 1;
  0x81 => FLIPRGON = 0x81, "FLIPRGON", 1;
  0x82 => FLIPRGOFF = 0x82, "FLIPRGOFF", 1;
  0x83 => INS83 = 0x183, "INS_$83", 1;
  0x84 => INS84 = 0x84, "INS_$84", 1;
  0x85 => SCANCTRL = 0x185, "SCANCTRL", 1;
  0x86 => SDPVTL0 = 0x186, "SDPVTL[||]", 1;
  0x87 => SDPVTL1 = 0x87, "SDPVTL[+]", 1;
  0x88 => GETINFO = 0x88, "GETINFO", 1;
  0x89 => IDEF = 0x189, "IDEF", 1;
  0x8A => ROLL = 0x18a, "ROLL", 1;
  0x8B => MAX = 0x8B, "MAX", 1;
  0x8C => MIN = 0x18c, "MIN", 1;
  0x8D => SCANTYPE = 0x8D, "SCANTYPE", 1;
  0x8E => INSTCTRL = 0x8E, "INSTCTRL", 1;
  0x8F => INS8F = 0x18f, "INS_$8F", 1;
  0x90 => INS90 = 0x90, "INS_$90", 1;
  0x91 => GETVARIATION = 0x191, "GETVARIATION", 1;
  0x92 => GETDATA = 0x192, "GETDATA", 1;
  0x93 => INS93 = 0x93, "INS_$93", 1;
  0x94 => INS94 = 0x194, "INS_$94", 1;
  0x95 => INS95 = 0x95, "INS_$95", 1;
  0x96 => INS96 = 0x96, "INS_$96", 1;
  0x97 => INS97 = 0x197, "INS_$97", 1;
  0x98 => INS98 = 0x198, "INS_$98", 1;
  0x99 => INS99 = 0x99, "INS_$99", 1;
  0x9A => INS9A = 0x9A, "INS_$9A", 1;
  0x9B => INS9B = 0x19b, "INS_$9B", 1;
  0x9C => INS9C = 0x9C, "INS_$9C", 1;
  0x9D => INS9D = 0x19d, "INS_$9D", 1;
  0x9E => INS9E = 0x19e, "INS_$9E", 1;
  0x9F => INS9F = 0x9F, "INS_$9F", 1;
  0xA0 => INSA0 = 0xA0, "INS_$A0", 1;
  0xA1 => INSA1 = 0x1a1, "INS_$A1", 1;
  0xA2 => INSA2 = 0x1a2, "INS_$A2", 1;
  0xA3 => INSA3 = 0xA3, "INS_$A3", 1;
  0xA4 => INSA4 = 0x1a4, "INS_$A4", 1;
  0xA5 => INSA5 = 0xA5, "INS_$A5", 1;
  0xA6 => INSA6 = 0xA6, "INS_$A6", 1;
  0xA7 => INSA7 = 0x1a7, "INS_$A7", 1;
  0xA8 => INSA8 = 0x1a8, "INS_$A8", 1;
  0xA9 => INSA9 = 0xA9, "INS_$A9", 1;
  0xAA => INSAA = 0xAA, "INS_$AA", 1;
  0xAB => INSAB = 0x1ab, "INS_$AB", 1;
  0xAC => INSAC = 0xAC, "INS_$AC", 1;
  0xAD => INSAD = 0x1ad, "INS_$AD", 1;
  0xAE => INSAE = 0x1ae, "INS_$AE", 1;
  0xAF => INSAF = 0xAF, "INS_$AF", 1;
  0xB0 => PUSHB000 = 0x1b0, "PUSHB[0]", 2;
  0xB1 => PUSHB001 = 0xB1, "PUSHB[1]", 3;
  0xB2 => PUSHB010 = 0xB2, "PUSHB[2]", 4;
  0xB3 => PUSHB011 = 0x1b3, "PUSHB[3]", 5;
  0xB4 => PUSHB100 = 0xB4, "PUSHB[4]", 6;
  0xB5 => PUSHB101 = 0x1b5, "PUSHB[5]", 7;
  0xB6 => PUSHB110 = 0x1b6, "PUSHB[6]", 8;
  0xB7 => PUSHB111 = 0xB7, "PUSHB[7]", 9;
  0xB8 => PUSHW000 = 0xB8, "PUSHW[0]", 3;
  0xB9 => PUSHW001 = 0x1b9, "PUSHW[1]", 5;
  0xBA => PUSHW010 = 0x1ba, "PUSHW[2]", 7;
  0xBB => PUSHW011 = 0xBB, "PUSHW[3]", 9;
  0xBC => PUSHW100 = 0x1bc, "PUSHW[4]", 11;
  0xBD => PUSHW101 = 0xBD, "PUSHW[5]", 13;
  0xBE => PUSHW110 = 0xBE, "PUSHW[6]", 15;
  0xBF => PUSHW111 = 0x1bf, "PUSHW[7]", 17;
  0xC0 => MDRP00000 = 0xC0, "MDRP[G]", 1;
  0xC1 => MDRP00001 = 0x1c1, "MDRP[B]", 1;
  0xC2 => MDRP00010 = 0x1c2, "MDRP[W]", 1;
  0xC3 => MDRP00011 = 0xC3, "MDRP[]", 1;
  0xC4 => MDRP00100 = 0x1c4, "MDRP[rG]", 1;
  0xC5 => MDRP00101 = 0xC5, "MDRP[rB]", 1;
  0xC6 => MDRP00110 = 0xC6, "MDRP[rW]", 1;
  0xC7 => MDRP00111 = 0x1c7, "MDRP[r]", 1;
  0xC8 => MDRP01000 = 0x1c8, "MDRP[mG]", 1;
  0xC9 => MDRP01001 = 0xC9, "MDRP[mB]", 1;
  0xCA => MDRP01010 = 0xCA, "MDRP[mW]", 1;
  0xCB => MDRP01011 = 0x1cb, "MDRP[m]", 1;
  0xCC => MDRP01100 = 0xCC, "MDRP[mrG]", 1;
  0xCD => MDRP01101 = 0x1cd, "MDRP[mrB]", 1;
  0xCE => MDRP01110 = 0x1ce, "MDRP[mrW]", 1;
  0xCF => MDRP01111 = 0xCF, "MDRP[mr]", 1;
  0xD0 => MDRP10000 = 0x1d0, "MDRP[pG]", 1;
  0xD1 => MDRP10001 = 0xD1, "MDRP[pB]", 1;
  0xD2 => MDRP10010 = 0xD2, "MDRP[pW]", 1;
  0xD3 => MDRP10011 = 0x1d3, "MDRP[p]", 1;
  0xD4 => MDRP10100 = 0xD4, "MDRP[prG]", 1;
  0xD5 => MDRP10101 = 0x1d5, "MDRP[prB]", 1;
  0xD6 => MDRP10110 = 0x1d6, "MDRP[prW]", 1;
  0xD7 => MDRP10111 = 0xD7, "MDRP[pr]", 1;
  0xD8 => MDRP11000 = 0xD8, "MDRP[pmG]", 1;
  0xD9 => MDRP11001 = 0x1d9, "MDRP[pmB]", 1;
  0xDA => MDRP11010 = 0x1da, "MDRP[pmW]", 1;
  0xDB => MDRP11011 = 0xDB, "MDRP[pm]", 1;
  0xDC => MDRP11100 = 0x1dc, "MDRP[pmrG]", 1;
  0xDD => MDRP11101 = 0xDD, "MDRP[pmrB]", 1;
  0xDE => MDRP11110 = 0xDE, "MDRP[pmrW]", 1;
  0xDF => MDRP11111 = 0x1df, "MDRP[pmr]", 1;
  0xE0 => MIRP00000 = 0x1e0, "MIRP[G]", 1;
  0xE1 => MIRP00001 = 0xE1, "MIRP[B]", 1;
  0xE2 => MIRP00010 = 0xE2, "MIRP[W]", 1;
  0xE3 => MIRP00011 = 0x1e3, "MIRP[]", 1;
  0xE4 => MIRP00100 = 0xE4, "MIRP[rG]", 1;
  0xE5 => MIRP00101 = 0x1e5, "MIRP[rB]", 1;
  0xE6 => MIRP00110 = 0x1e6, "MIRP[rW]", 1;
  0xE7 => MIRP00111 = 0xE7, "MIRP[r]", 1;
  0xE8 => MIRP01000 = 0xE8, "MIRP[mG]", 1;
  0xE9 => MIRP01001 = 0x1e9, "MIRP[mB]", 1;
  0xEA => MIRP01010 = 0x1ea, "MIRP[mW]", 1;
  0xEB => MIRP01011 = 0xEB, "MIRP[m]", 1;
  0xEC => MIRP01100 = 0x1ec, "MIRP[mrG]", 1;
  0xED => MIRP01101 = 0xED, "MIRP[mrB]", 1;
  0xEE => MIRP01110 = 0xEE, "MIRP[mrW]", 1;
  0xEF => MIRP01111 = 0x1ef, "MIRP[mr]", 1;
  0xF0 => MIRP10000 = 0xF0, "MIRP[pG]", 1;
  0xF1 => MIRP10001 = 0x1f1, "MIRP[pB]", 1;
  0xF2 => MIRP10010 = 0x1f2, "MIRP[pW]", 1;
  0xF3 => MIRP10011 = 0xF3, "MIRP[p]", 1;
  0xF4 => MIRP10100 = 0x1f4, "MIRP[prG]", 1;
  0xF5 => MIRP10101 = 0xF5, "MIRP[prB]", 1;
  0xF6 => MIRP10110 = 0xF6, "MIRP[prW]", 1;
  0xF7 => MIRP10111 = 0x1f7, "MIRP[pr]", 1;
  0xF8 => MIRP11000 = 0x1f8, "MIRP[pmG]", 1;
  0xF9 => MIRP11001 = 0xF9, "MIRP[pmB]", 1;
  0xFA => MIRP11010 = 0xFA, "MIRP[pmW]", 1;
  0xFB => MIRP11011 = 0x1fb, "MIRP[pm]", 1;
  0xFC => MIRP11100 = 0xFC, "MIRP[pmrG]", 1;
  0xFD => MIRP11101 = 0x1fd, "MIRP[pmrB]", 1;
  0xFE => MIRP11110 = 0x1fe, "MIRP[pmrW]", 1;
  0xFF => MIRP11111 = 0xFF, "MIRP[pmr]", 1;
}

impl Opcode {
  #[inline]
  pub fn to_byte(self) -> Result<u8, console_core_never::Never> {
    let Ok(encoding) = self.encoding();

    Ok(encoding.byte)
  }

  #[inline]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the published `Opcode::from_byte` method supports direct construction or chaining with its existing Self return"
    )
  )]
  pub fn from_byte(byte: u8) -> Self {
    let Ok(opcode) = Self::decode(byte);

    opcode
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the published `Opcode::name` method returns a borrow tied to the source lifetime directly"
    )
  )]
  pub fn name(self) -> &'static str {
    let Ok(encoding) = self.encoding();

    encoding.name
  }

  #[inline]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the published `Opcode::operand_encoding` method returns `OperandEncoding` directly in the existing parser interface"
    )
  )]
  pub fn operand_encoding(self) -> OperandEncoding {
    let Ok(byte) = self.to_byte();

    match byte {
      0x40 | 0xB0..=0xB7 => OperandEncoding::Bytes,
      0x41 | 0xB8..=0xBF => OperandEncoding::WordArray,
      _ => OperandEncoding::NoInlineOperands,
    }
  }

  #[must_use]
  pub(super) fn len(self) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(encoding) = self.encoding();

    Ok(encoding.length)
  }
}

impl PartialOrd for Opcode {
  fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
    Some(self.cmp(other))
  }
}

impl Ord for Opcode {
  fn cmp(&self, other: &Self) -> core::cmp::Ordering {
    let Ok(byte) = self.to_byte();
    let Ok(other_byte) = other.to_byte();
    byte.cmp(&other_byte)
  }
}

impl core::fmt::Display for Opcode {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(f, "{}", self.name())
  }
}

#[cfg(test)]
mod tests {
  use super::Opcode;

  #[test]
  fn every_byte_round_trips_and_keeps_its_order() {
    let mut previous = None;

    for byte in u8::MIN..=u8::MAX {
      let opcode = Opcode::from_byte(byte);
      let Ok(encoded) = opcode.to_byte();
      assert_eq!(encoded, byte);

      match previous {
        Some(earlier) => assert!(earlier < opcode),
        None => {}
      }

      previous = Some(opcode);
    }
  }
}
