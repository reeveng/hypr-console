//! Admission for the trusted VM console. A provisioned key is a random
//! 128-bit bearer token typed as 32 lowercase hexadecimal digits. Never use
//! these fixed-length verifiers for human-chosen passwords.
use console_core_checksums::sha256;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_program_contract::configuration::Error;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum User {
  First,
  Second,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
  Public,
  SignedOut,
  Active(User),
  Locked(User),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
  SignIn,
  Resume,
  Refused,
}

pub struct Seat {
  state: State,
  first: [u8; 32],
  second: [u8; 32],
}

fn verified_keys(sector: &[u8; 512]) -> Result<&[u8], Error> {
  let (body, checksum) = sector.split_last_chunk::<32>().ok_or(Error::InvalidData)?;
  let Ok(digest) = sha256::of(body);
  let (magic, keys) = body.split_first_chunk::<8>().ok_or(Error::InvalidData)?;
  ((&digest, &magic) == (&(*checksum), &b"SEAT0001"))
    .then_some(keys)
    .ok_or(Error::InvalidData)
}

impl Seat {
  pub fn open(sector: &[u8; 512]) -> Result<Self, Error> {
    let keys = verified_keys(sector)?;
    let (first, rest) = keys.split_first_chunk::<32>().ok_or(Error::InvalidData)?;
    let (second, padding) = rest.split_first_chunk::<32>().ok_or(Error::InvalidData)?;
    padding
      .iter()
      .all(|v| *v == 0)
      .then_some(())
      .ok_or(Error::InvalidData)?;
    Self::from_keys(*first, *second)
  }

  fn from_keys(first: [u8; 32], second: [u8; 32]) -> Result<Self, Error> {
    let state = match (first == [0; 32], second == [0; 32], first == second) {
      (true, true, true) => State::Public,
      (false, false, false) => State::SignedOut,
      _ => return Err(Error::InvalidData),
    };
    Ok(Self {
      state,
      first,
      second,
    })
  }

  pub fn state(&self) -> Result<State, Never> {
    Ok(self.state)
  }

  pub fn home(&self) -> Result<User, Error> {
    match self.state {
      State::Public => Ok(User::First),
      State::Active(user) => Ok(user),
      State::SignedOut | State::Locked(_) => Err(Error::Unavailable),
    }
  }

  fn active_owner(&self) -> Result<User, Error> {
    match self.state {
      State::Active(user) => Ok(user),
      State::Public | State::SignedOut | State::Locked(_) => Err(Error::Unavailable),
    }
  }

  pub fn sign_out(&mut self) -> Result<(), Error> {
    let _owner = self.active_owner()?;
    self.state = State::SignedOut;
    Ok(())
  }

  pub fn lock(&mut self) -> Result<(), Error> {
    let owner = self.active_owner()?;
    self.state = State::Locked(owner);
    Ok(())
  }

  pub fn enter(&mut self, key: &[u8; 32]) -> Result<Change, Never> {
    let Ok(digest) = sha256::of(key);
    let candidate = match (self.first == digest, self.second == digest) {
      (true, false) => Some(User::First),
      (false, true) => Some(User::Second),
      _ => None,
    };
    let Ok((state, change)) = authenticate(self.state, candidate);
    self.state = state;
    Ok(change)
  }
}

fn authenticate(state: State, candidate: Option<User>) -> Result<(State, Change), Never> {
  Ok(match (state, candidate) {
    (State::SignedOut, Some(user)) => (State::Active(user), Change::SignIn),
    (State::Locked(owner), Some(user)) => match Equality::from(owner == user) {
      Equality::Equal => (State::Active(owner), Change::Resume),
      Equality::Unequal => (state, Change::Refused),
    },
    (State::Public | State::Active(_), _) | (State::SignedOut | State::Locked(_), None) => {
      (state, Change::Refused)
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_state_and_identity_pair_preserves_the_owner_until_logout() {
    use State::{Active, Locked, Public, SignedOut};
    use User::{First, Second};

    use Change::{Refused, Resume, SignIn};

    for (state, first, second) in [
      (Public, (Public, Refused), (Public, Refused)),
      (SignedOut, (Active(First), SignIn), (Active(Second), SignIn)),
      (
        Active(First),
        (Active(First), Refused),
        (Active(First), Refused),
      ),
      (
        Active(Second),
        (Active(Second), Refused),
        (Active(Second), Refused),
      ),
      (
        Locked(First),
        (Active(First), Resume),
        (Locked(First), Refused),
      ),
      (
        Locked(Second),
        (Locked(Second), Refused),
        (Active(Second), Resume),
      ),
    ] {
      assert_eq!(authenticate(state, None), Ok((state, Refused)));
      assert_eq!(authenticate(state, Some(First)), Ok(first));
      assert_eq!(authenticate(state, Some(Second)), Ok(second));
    }
  }

  fn provisioned_record() -> Result<[u8; 512], Error> {
    let mut record = [0; 512];
    let (body, checksum) = record
      .split_last_chunk_mut::<32>()
      .ok_or(Error::InvalidData)?;
    let Ok(a) = sha256::of(&[b'a'; 32]);
    let Ok(b) = sha256::of(&[b'b'; 32]);

    for (place, byte) in body.iter_mut().zip(b"SEAT0001".iter().chain(&a).chain(&b)) {
      *place = *byte;
    }

    let Ok(digest) = sha256::of(body);
    *checksum = digest;
    Ok(record)
  }

  #[test]
  fn storage_is_unavailable_through_lock_and_logout() -> Result<(), Error> {
    let record = provisioned_record()?;
    let mut seat = Seat::open(&record)?;
    assert_eq!(seat.home(), Err(Error::Unavailable));
    assert_eq!(seat.enter(&[b'a'; 32]), Ok(Change::SignIn));
    seat.lock()?;
    assert_eq!(seat.home(), Err(Error::Unavailable));
    assert_eq!(seat.sign_out(), Err(Error::Unavailable));
    assert_eq!(seat.enter(&[b'b'; 32]), Ok(Change::Refused));
    assert_eq!(seat.enter(&[b'a'; 32]), Ok(Change::Resume));
    assert_eq!(seat.home(), Ok(User::First));
    seat.sign_out()?;
    assert_eq!(seat.home(), Err(Error::Unavailable));
    assert_eq!(seat.enter(&[b'b'; 32]), Ok(Change::SignIn));
    assert_eq!(seat.home(), Ok(User::Second));

    Ok(())
  }

  #[test]
  fn each_damaged_record_is_rejected() -> Result<(), Error> {
    let record = provisioned_record()?;

    for position in 0..512 {
      let mut broken = record;
      let byte = broken.get_mut(position).ok_or(Error::InvalidData)?;
      *byte ^= 1;
      assert!(matches!(Seat::open(&broken), Err(Error::InvalidData)));
    }

    Ok(())
  }
}
