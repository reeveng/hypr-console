//! Protection observed by a session supervisor.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protection {
  Unlocked,
  Securing,
  Locked,
}
