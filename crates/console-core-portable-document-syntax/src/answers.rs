//! The categories returned by this crate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsOneAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcittSizeOkAnswer {
  Yes,
  No,
}

impl From<bool> for CcittSizeOkAnswer {
  fn from(fits: bool) -> Self {
    match fits {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsWhiteSpaceCharacterAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsRegularCharacterAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsEolCharacterAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsNearlyZeroAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsDigitAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsDigitOrMinusAnswer {
  Yes,
  No,
}

impl From<bool> for IsDigitOrMinusAnswer {
  fn from(digit_or_minus: bool) -> Self {
    match digit_or_minus {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

impl From<bool> for Emptiness {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainsKeyAnswer {
  Yes,
  No,
}

impl From<bool> for ContainsKeyAnswer {
  fn from(contains_key: bool) -> Self {
    match contains_key {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsRepairedAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasOptionalContentGroupsAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedsDecryptionAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
  Reached,
  Pending,
}

#[doc = "The grammar used to skip PDF objects."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectReadMode {
  #[doc = "Document objects may contain indirect references."]
  Document,
  #[doc = "Content-stream operands use the content grammar."]
  ContentStream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectStorage {
  Standalone,
  ObjectStream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentChainContainsAnswer {
  Yes,
  No,
}
