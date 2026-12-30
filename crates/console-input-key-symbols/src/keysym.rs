use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
#[path = "../../../generated/console-input-key-symbols/tables.rs"]
#[rustfmt::skip]
#[allow(clippy::identity_op, reason = "the generated tables write every offset the generator computed, zero included")]
pub(crate) mod generated;
#[path = "../../../generated/console-input-key-symbols/constants.rs"]
mod constants;

use crate::keysym::generated::CHAR_TO_BESPOKE_IDX;
use crate::keysym::generated::DATAS;
use crate::keysym::generated::KEYSYM_TO_CHAR;
use crate::keysym::generated::KEYSYM_TO_IDX;
use crate::keysym::generated::KEYSYM_TO_UPPER_KEYSYM;
use crate::keysym::generated::KEYSYM32_TO_CHAR;
use crate::keysym::generated::LONGEST_NAME;
use crate::keysym::generated::LOWER_NAME_TO_IDX;
use crate::keysym::generated::NAMES;
use crate::keysym::hidden::Keysym;
use crate::syms;
use console_core_number_conversion::FromBytes;
use console_core_number_conversion::fitted;
use console_core_number_conversion::index;
use console_core_perfect_hash::{Hash, Map};
use core::fmt::Debug;
use core::fmt::Display;
use core::fmt::Formatter;
use generated::NAME_TO_IDX;

pub(crate) mod hidden {
  #[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Default)]
  pub struct Keysym(pub u32);
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Lettercase {
  Lower,
  Upper,
  Uncased,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Region {
  Keypad,
  Main,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Encoding {
  Unicode,
  Legacy,
}

const HAS_CHAR: u8 = 1 << 0;
const KEYSYM_IS_CHAR: u8 = 1 << 1;
const IS_LOWER: u8 = 1 << 2;
const IS_UPPER: u8 = 1 << 3;
const IS_SECONDARY_IDX: u8 = 1 << 4;
const IS_DEPRECATED: u8 = 1 << 5;

const LONGEST_SPELLING: u32 = LONGEST_NAME + 1;
const _: () = assert!(LONGEST_NAME >= 10);

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct KeysymData {
  keysym_or_definitive_idx: u32,
  name_start: u16,
  name_len: u8,
  flags: u8,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct KeysymChar {
  keysym: u16,
  char: char,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct Keysym32Char {
  keysym: u32,
  char: char,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct KeysymCaseMapping {
  keysym: u16,
  other: u32,
}

impl KeysymData {
  fn name(&self) -> Result<Option<&'static str>, Never> {
    let start = u32::from(self.name_start);
    let end = start.within_limits_add(u32::from(self.name_len));
    let Ok(from) = index(start);
    let Ok(to) = index(end);

    Ok(NAMES.get(from..to))
  }

  fn definitive(&'static self) -> Result<Option<&'static KeysymData>, Never> {
    Ok(match self.flags & IS_SECONDARY_IDX {
      0 => Some(self),
      _ => {
        let Ok(at) = index(self.keysym_or_definitive_idx);

        DATAS.get(at)
      }
    })
  }
}

fn looked_up<K>(map: &Map<K, u16>, key: &K) -> Result<Option<&'static KeysymData>, Never>
where
  K: ?Sized + Hash,
{
  let Ok(found) = map.candidate(key);

  Ok(match found {
    None => None,
    Some(&position) => {
      let Ok(at) = index(position);

      DATAS.get(at)
    }
  })
}

impl Keysym {
  pub fn from_char(char: char) -> Result<Self, Never> {
    let c = u32::from(char);

    match c {
      0x20..=0x7e | 0xa0..=0xff => return Ok(Self(c)),
      0x08..=0x0b | 0x0d | 0x1b => return Ok(Self(c | 0xff00)),
      0 => return Ok(syms::NoSymbol),
      0x7f => return Ok(syms::Delete),
      _ => {}
    }

    Self::from_written_as(char, c)
  }

  fn from_written_as(char: char, c: u32) -> Result<Self, Never> {
    let Ok(written) = Self::written_as(char);

    Ok(match written {
      Some(sym) => sym,
      None => Self(0x01_00_00_00 | c),
    })
  }

  fn written_as(char: char) -> Result<Option<Self>, Never> {
    let Ok(data) = looked_up(&CHAR_TO_BESPOKE_IDX, &char);

    Ok(match data {
      None => None,
      Some(found) => match Equality::from(found.flags & (HAS_CHAR | IS_DEPRECATED) == HAS_CHAR) {
        Equality::Unequal => None,
        Equality::Equal => {
          let Ok(spelled) = Self::spelled_by(found, char);

          spelled
        }
      },
    })
  }

  fn spelled_by(found: &KeysymData, char: char) -> Result<Option<Self>, Never> {
    let sym = Self(found.keysym_or_definitive_idx);

    Ok(
      match (
        found.flags & KEYSYM_IS_CHAR,
        Equality::from(sym.0 == u32::from(char)),
      ) {
        (KEYSYM_IS_CHAR, Equality::Equal) => Some(sym),
        (_flags, Equality::Equal | Equality::Unequal) => {
          let Ok(charted) = sym.charted();

          (charted == Some(char)).then_some(sym)
        }
      },
    )
  }

  fn charted(self) -> Result<Option<char>, Never> {
    let held = self.0;

    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(held), &(0xffff)) {
        Some(::core::cmp::Ordering::Greater) => {
          match KEYSYM32_TO_CHAR.binary_search_by(|k| k.keysym.cmp(&held)) {
            Ok(at) => KEYSYM32_TO_CHAR.get(at).map(|k| k.char),
            Err(_not_in_the_table) => None,
          }
        }
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {
          let Ok(selected_narrow) = Self::charted_narrow(held);
          selected_narrow
        }
      },
    )
  }

  fn charted_narrow(held: u32) -> Result<Option<char>, Never> {
    Ok({
      let Ok(narrow) = fitted::<u32, u16>(held);

      match KEYSYM_TO_CHAR.binary_search_by(|k| k.keysym.cmp(&narrow)) {
        Ok(at) => KEYSYM_TO_CHAR.get(at).map(|k| k.char),
        Err(_not_in_the_table) => None,
      }
    })
  }

  #[doc = "A perfect hash can return a different key for an unknown symbol."]
  fn verified<T>(
    self,
    candidate: Option<&T>,
    code: impl Fn(&T) -> u32,
  ) -> Result<Option<&T>, Never> {
    Ok(candidate.and_then(|found| (code(found) == self.0).then_some(found)))
  }

  fn data(self) -> Result<Option<&'static KeysymData>, Never> {
    let Ok(data) = looked_up(&KEYSYM_TO_IDX, &self.0);

    self.verified(data, |found| found.keysym_or_definitive_idx)
  }

  pub fn name(self) -> Result<Option<&'static str>, Never> {
    let Ok(data) = self.data();

    Ok(match data {
      None => None,
      Some(found) => {
        let Ok(name) = found.name();

        name
      }
    })
  }

  pub fn char(self) -> Result<Option<char>, Never> {
    let c = self.0;

    match c {
      0x20..=0x7e | 0xa0..=0xff => return Ok(char::from_u32(c)),
      _ => {}
    }

    let Ok(function) = self.function_char();

    match function {
      Some(written) => {
        return Ok(Some(written));
      }
      None => {}
    }

    let Ok(encoding) = self.encoding();

    self.char_with_encoding(encoding)
  }

  fn char_with_encoding(self, encoding: Encoding) -> Result<Option<char>, Never> {
    match encoding {
      Encoding::Unicode => self.unicode_char(),
      Encoding::Legacy => self.charted(),
    }
  }

  fn function_char(self) -> Result<Option<char>, Never> {
    let low = self.0 & 0xff;

    Ok(match self.0.wrapping_shr(8) {
      0xff => match low {
        0x80 => Some(' '),
        0x08..=0x0b | 0x0d | 0x1b | 0x89 | 0x8d | 0xaa..=0xb9 | 0xbd | 0xff => {
          char::from_u32(low & 0x7f)
        }
        _ => None,
      },
      _ => None,
    })
  }

  #[allow(
    clippy::should_implement_trait,
    reason = "symbol parsing retains the keymap API and its infallible error contract"
  )]
  pub fn from_str(name: &(impl AsRef<[u8]> + ?Sized)) -> Result<Option<Self>, Never> {
    let Ok(from_str) = from_str::<false>(name.as_ref());
    Ok(from_str)
  }

  pub fn to_uppercase(self) -> Result<Self, Never> {
    let held = self.0;

    match ::core::cmp::PartialOrd::partial_cmp(&(held), &(0xffff)) {
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
        match ::core::cmp::PartialOrd::partial_cmp(&(held), &(0x80)) {
          Some(::core::cmp::Ordering::Less) => {
            let Ok(byte) = fitted::<u32, u8>(held);

            Ok(Keysym(u32::from(byte.to_ascii_uppercase())))
          }
          Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
            self.legacy_uppercase()
          }
        }
      }
      Some(::core::cmp::Ordering::Greater) | None => self.to_uppercase_encoding(),
    }
  }

  fn to_uppercase_encoding(self) -> Result<Self, Never> {
    let Ok(encoding) = self.encoding();

    match encoding {
      Encoding::Unicode => self.unicode_uppercase(),
      Encoding::Legacy => Ok(self),
    }
  }

  fn legacy_uppercase(self) -> Result<Self, Never> {
    let Ok(mapping) = KEYSYM_TO_UPPER_KEYSYM.candidate(&self.0);
    let Ok(exact) = self.verified(mapping, |found| u32::from(found.keysym));

    Ok(match exact {
      Some(found) => Self(found.other),
      None => self,
    })
  }

  #[cold]
  fn unicode_uppercase(self) -> Result<Self, Never> {
    let Ok(unicode_char) = self.unicode_char();
    let source = match unicode_char {
      Some(source) => source,
      None => return Ok(self),
    };
    let mut cased = source.to_uppercase();
    let upper = match (cased.next(), cased.next()) {
      (Some(only), None) => u32::from(only),
      (None, _) | (Some(_), Some(_)) => return Ok(self),
    };

    Self::unicode_uppercase_with_upper(upper)
  }

  #[cold]
  fn unicode_uppercase_with_upper(upper: u32) -> Result<Self, Never> {
    Ok(match upper {
      0..=0xff => Self(upper),
      0x100.. => Self(0x01_00_00_00 | upper),
    })
  }

  fn unicode_char(self) -> Result<Option<char>, Never> {
    Ok(char::from_u32(self.0 & 0xff_ff_ff))
  }

  fn encoding(self) -> Result<Encoding, Never> {
    Ok(match self.0.wrapping_shr(24) {
      0x01 => Encoding::Unicode,
      _ => Encoding::Legacy,
    })
  }

  pub fn lettercase(self) -> Result<Lettercase, Never> {
    let Ok(encoding) = self.encoding();

    Ok(match encoding {
      Encoding::Unicode => {
        let Ok(character) = self.unicode_char();
        character.map_or(Lettercase::Uncased, Lettercase::from)
      }
      Encoding::Legacy => {
        let Ok(data) = self.data();

        match data.map_or(0, |found| found.flags & (IS_LOWER | IS_UPPER)) {
          IS_LOWER => Lettercase::Lower,
          IS_UPPER => Lettercase::Upper,
          _ => Lettercase::Uncased,
        }
      }
    })
  }

  pub fn region(self) -> Result<Region, Never> {
    const FIRST: u32 = syms::KP_Space.0;
    const LAST: u32 = syms::KP_Equal.0;

    Ok(match self.0 {
      FIRST..=LAST => Region::Keypad,
      _ => Region::Main,
    })
  }
}

impl From<char> for Lettercase {
  fn from(character: char) -> Self {
    match (
      character.is_lowercase().then_some(Self::Lower),
      character.is_uppercase().then_some(Self::Upper),
    ) {
      (Some(case), None) | (None, Some(case)) => case,
      (None, None) | (Some(_), Some(_)) => Self::Uncased,
    }
  }
}

fn from_str<const CASE_INSENSITIVE: bool>(s: &[u8]) -> Result<Option<Keysym>, Never> {
  let Ok(length) = fitted::<_, u32>(s.len());

  match length.cmp(&LONGEST_SPELLING) {
    core::cmp::Ordering::Greater => return Ok(None),
    core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
  }

  let Ok(named) = by_name::<CASE_INSENSITIVE>(s);

  match named {
    Some(sym) => Ok(Some(sym)),
    None => encoded_symbol::<CASE_INSENSITIVE>(s),
  }
}

fn encoded_symbol<const CASE_INSENSITIVE: bool>(spelled: &[u8]) -> Result<Option<Keysym>, Never> {
  let Ok(unicode) = after::<CASE_INSENSITIVE>(spelled, "U");

  match unicode {
    Some(digits) => {
      return match u32::from_bytes_hex(digits) {
        Some(cp) => keysym_from_cp(cp),
        None => Ok(None),
      };
    }
    None => {}
  }

  alternate_spelling::<CASE_INSENSITIVE>(spelled)
}

fn alternate_spelling<const CASE_INSENSITIVE: bool>(
  spelled: &[u8],
) -> Result<Option<Keysym>, Never> {
  let Ok(hexadecimal) = after::<CASE_INSENSITIVE>(spelled, "0x");

  match hexadecimal {
    Some(digits) => Ok(u32::from_bytes_hex(digits).map(Keysym)),
    None => {
      let Ok(xf86) = after::<CASE_INSENSITIVE>(spelled, "XF86_");

      match xf86 {
        Some(rest @ [_, ..]) => respelled::<CASE_INSENSITIVE>(rest),
        Some([]) | None => Ok(None),
      }
    }
  }
}

fn by_name<const CASE_INSENSITIVE: bool>(spelled: &[u8]) -> Result<Option<Keysym>, Never> {
  let Ok(sensitivity) = CaseSensitivity::lookup::<CASE_INSENSITIVE>();
  let Ok(candidate) = match sensitivity {
    CaseSensitivity::Insensitive => {
      looked_up(&LOWER_NAME_TO_IDX, spelled.to_ascii_lowercase().as_slice())
    }
    CaseSensitivity::Sensitive => looked_up(&NAME_TO_IDX, spelled),
  };

  Ok(candidate.and_then(|found| {
    let Ok(symbol) = found.named(spelled, sensitivity);
    symbol
  }))
}

impl KeysymData {
  fn named(
    &'static self,
    spelled: &[u8],
    sensitivity: CaseSensitivity,
  ) -> Result<Option<Keysym>, Never> {
    let Ok(name) = self.name();
    Ok(name.and_then(|candidate| {
      let Ok(matched) = sensitivity.matching(candidate.as_bytes(), spelled, self);
      let verified = matched?;
      let Ok(definitive) = verified.definitive();
      definitive.map(|held| Keysym(held.keysym_or_definitive_idx))
    }))
  }
}

fn after<'a, const CASE_INSENSITIVE: bool>(
  spelled: &'a [u8],
  prefix: &'static str,
) -> Result<Option<&'a [u8]>, Never> {
  let written = prefix.as_bytes();

  Ok(match spelled.split_at_checked(written.len()) {
    None => None,
    Some((head, rest)) => {
      let Ok(sensitivity) = CaseSensitivity::lookup::<CASE_INSENSITIVE>();
      let Ok(suffix) = sensitivity.matching(head, written, rest);
      suffix
    }
  })
}

fn respelled<const CASE_INSENSITIVE: bool>(rest: &[u8]) -> Result<Option<Keysym>, Never> {
  let mut tail = rest;

  for _ in rest {
    let candidate = [b"XF86".as_slice(), tail].concat();
    let Ok(named) = by_name::<CASE_INSENSITIVE>(&candidate);

    match named {
      Some(symbol) => return Ok(Some(symbol)),
      None => {}
    }

    match tail.strip_prefix(b"_") {
      Some(next) => tail = next,
      None => break,
    }
  }

  Ok(None)
}

fn keysym_from_cp(cp: u32) -> Result<Option<Keysym>, Never> {
  Ok(match cp {
    0x000100..=0x10ffff => Some(Keysym(cp | 0x01_00_00_00)),
    _ => char::from_u32(cp).map(|c| {
      let Ok(sym) = Keysym::from_char(c);
      sym
    }),
  })
}

impl Debug for Keysym {
  fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
    let Ok(named) = self.name();

    match named {
      Some(name) => {
        return f.write_str(name);
      }
      None => {}
    }

    let Ok(written) = self.char();

    match written {
      Some(char) => {
        return Debug::fmt(&char, f);
      }
      None => {}
    }

    write!(f, "0x{:08x}", self.0)
  }
}

impl Display for Keysym {
  fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
    let Ok(named) = self.name();

    match named {
      Some(name) => {
        return f.write_str(name);
      }
      None => {}
    }

    let Ok(encoding) = self.encoding();

    self.fmt_with_encoding(f, encoding)
  }
}

impl Keysym {
  fn fmt_with_encoding(&self, f: &mut Formatter<'_>, encoding: Encoding) -> core::fmt::Result {
    match encoding {
      Encoding::Unicode => {
        let d = self.0 & 0xff_ff_ff;
        let Ok(from_cp) = keysym_from_cp(d);

        match Equality::from(from_cp == Some(*self)) {
          Equality::Equal => {
            return write!(f, "U{d:x}");
          }
          Equality::Unequal => {}
        }
      }
      Encoding::Legacy => {}
    }

    write!(f, "0x{:08x}", self.0)
  }
}

enum CaseSensitivity {
  Insensitive,
  Sensitive,
}

impl CaseSensitivity {
  fn lookup<const INSENSITIVE: bool>() -> Result<Self, Never> {
    Ok(match INSENSITIVE {
      true => Self::Insensitive,
      false => Self::Sensitive,
    })
  }

  fn matching<T>(self, name: &[u8], spelled: &[u8], value: T) -> Result<Option<T>, Never> {
    Ok(match self {
      Self::Insensitive => name.eq_ignore_ascii_case(spelled).then_some(value),
      Self::Sensitive => (name == spelled).then_some(value),
    })
  }
}
