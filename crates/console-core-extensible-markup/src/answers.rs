//! The categories the XML tree and tokenizer can report.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
  Reached,
  Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixMatch {
  Matches,
  Different,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consumption {
  Consumed,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameStart {
  Valid,
  Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
  Present,
  Absent,
}

impl From<bool> for Presence {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeMatch {
  Matches,
  Different,
}

impl From<bool> for NodeMatch {
  fn from(matches: bool) -> Self {
    match matches {
      true => Self::Matches,
      false => Self::Different,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dtd {
  Allow,
  Deny,
}
