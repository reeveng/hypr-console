//! Single-use serial contract for the two-guest test. Each operation has a
//! distinct request and reply. Only one can be outstanding. A timeout, stale
//! byte or refusal ends the entire session. No addresses, paths or credentials
//! come from the caller. The two GET replies are the actual one-byte bodies.
use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
  Join,
  Fetch,
  Suspend,
  Resume,
  Refresh,
  Stop,
}

pub const SESSION: [Operation; 6] = [
  Operation::Join,
  Operation::Fetch,
  Operation::Suspend,
  Operation::Resume,
  Operation::Refresh,
  Operation::Stop,
];

impl Operation {
  pub fn request(self) -> Result<u8, Never> {
    Ok(match self {
      Self::Join => b'J',
      Self::Fetch => b'F',
      Self::Suspend => b'S',
      Self::Resume => b'R',
      Self::Refresh => b'G',
      Self::Stop => b'X',
    })
  }

  pub fn accept(self, answer: Option<u8>) -> Result<Option<()>, Never> {
    Ok(match (self, answer) {
      (Self::Join, Some(b'j'))
      | (Self::Fetch, Some(b'A'))
      | (Self::Suspend, Some(b's'))
      | (Self::Resume, Some(b'r'))
      | (Self::Refresh, Some(b'B'))
      | (Self::Stop, Some(b'x')) => Some(()),
      _ => None,
    })
  }
}

#[test]
fn responses_expire_at_the_next_turn() {
  for (turn, current) in SESSION.into_iter().zip(*b"jAsrBx") {
    assert_eq!(turn.accept(None), Ok(None));
    for byte in u8::MIN..=u8::MAX {
      assert_eq!(turn.accept(Some(byte)), Ok((byte == current).then_some(())));
    }
  }
}
