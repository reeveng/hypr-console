#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
  pub name: String,
  pub association: Association,
  pub signal: i32,
  pub band: Band,
  pub security: Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Association {
  Connected,
  Available,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
  Open,
  Secured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
  TwoPointFourGigahertz,
  FiveGigahertz,
  Unknown,
}
