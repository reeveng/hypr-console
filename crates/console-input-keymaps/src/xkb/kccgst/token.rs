use crate::xkb::interner::Interned;
use crate::xkb::kccgst::parser::error::Expected;
use console_core_never::Never;
use console_input_keymaps_derive::CloneWithDelta;

#[derive(Copy, Clone, Debug, PartialEq, CloneWithDelta)]
pub(crate) enum Token {
  Ident(Interned),
  String(Interned),
  KeyName(Interned),
  Integer(Interned, i64),
  Float(Interned, f64),
  Punctuation(Punctuation),
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "Each punctuation variant needs the same static one-element slice for parser diagnostics."
  )
)]
macro_rules! punctuation_marks {
  ($($mark:ident),+ $(,)?) => {
    #[derive(Copy, Clone, Debug, PartialEq, Eq, CloneWithDelta)]
    pub(crate) enum Punctuation {
      $($mark,)+
    }

    impl Punctuation {
      pub(crate) fn expected(self) -> Result<&'static [Expected], Never> {
        Ok(match self {
          $(Self::$mark => &[Expected::Punctuation(Self::$mark)],)+
        })
      }
    }
  };
}

punctuation_marks! {
  Semicolon,
  Obrace,
  Cbrace,
  Equals,
  Obracket,
  Cbracket,
  Oparen,
  Cparen,
  Dot,
  Comma,
  Plus,
  Minus,
  Times,
  Divide,
  Exclam,
  Invert,
}

impl PartialEq<Punctuation> for Token {
  fn eq(&self, other: &Punctuation) -> bool {
    *self == Token::Punctuation(*other)
  }
}

impl From<Punctuation> for Token {
  fn from(value: Punctuation) -> Self {
    Self::Punctuation(value)
  }
}
