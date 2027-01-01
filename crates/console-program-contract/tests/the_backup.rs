use console_core_effect::portable::Effect;
use console_program_contract::services::backup::{self, Capture, Failure, Receipt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
  Full,
  Lost,
  Revoked,
  Corrupt,
  Complete,
}

struct Provider {
  stop: Stop,
  published: usize,
  staged: usize,
}

const EXPECTED: Receipt = Receipt {
  bytes: 32,
  sha256: [1; 32],
};

impl Capture for Provider {
  type Error = Stop;
  type Stage = ();

  fn stage(&mut self) -> Result<((), Receipt), Stop> {
    self.staged += 1;
    match self.stop {
      Stop::Full => Err(Stop::Full),
      _ => Ok(((), EXPECTED)),
    }
  }

  fn read_back(&mut self, _: &()) -> Result<Receipt, Stop> {
    match self.stop {
      Stop::Lost => Err(Stop::Lost),
      Stop::Corrupt => Ok(Receipt {
        sha256: [2; 32],
        ..EXPECTED
      }),
      _ => Ok(EXPECTED),
    }
  }

  fn publish(&mut self, _: ()) -> Result<(), Stop> {
    if self.stop == Stop::Revoked {
      return Err(Stop::Revoked);
    }
    self.published += 1;
    Ok(())
  }
}

#[test]
fn cancellation_and_failed_or_revoked_transfers_never_publish() {
  for stop in [
    Stop::Full,
    Stop::Lost,
    Stop::Corrupt,
    Stop::Revoked,
    Stop::Complete,
  ] {
    let mut provider = Provider {
      stop,
      published: 0,
      staged: 0,
    };
    let _cancelled = backup::backup::<Provider>();
    assert_eq!(provider.staged, 0);
    let outcome = backup::backup().run(&mut provider);
    let expected = match stop {
      Stop::Corrupt => Err(Failure::Mismatch),
      Stop::Complete => Ok(EXPECTED),
      other => Err(Failure::Provider(other)),
    };
    assert_eq!(outcome, expected);
    assert_eq!(provider.staged, 1);
    assert_eq!(provider.published, usize::from(stop == Stop::Complete));
  }
}
