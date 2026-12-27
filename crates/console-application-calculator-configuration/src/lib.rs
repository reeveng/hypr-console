//! Calculator's persisted number format and the requests that change it.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use console_program_runtime::configuration::{self, Effect, File, Reply};

pub use console_program_runtime::configuration::Error;

pub const APPLICATION: &str = "calculator";
pub const RECORD: &str = "number-format";

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the Runtime's fixed-size record uses this constant as a Rust array length"
  )
)]
const LENGTH: usize = 6;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Format {
  #[default]
  Decimal,
  Scientific,
}

impl Format {
  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Decimal => "decimal",
      Self::Scientific => "scientific",
    })
  }

  const fn encode(self) -> Result<[u8; LENGTH], Never> {
    Ok(match self {
      Self::Decimal => *b"CALC\x01D",
      Self::Scientific => *b"CALC\x01S",
    })
  }

  fn decode(bytes: [u8; LENGTH]) -> Result<Self, Error> {
    match &bytes {
      b"CALC\x01D" => Ok(Self::Decimal),
      b"CALC\x01S" => Ok(Self::Scientific),
      _ => Err(Error::InvalidData),
    }
  }
}

impl core::str::FromStr for Format {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Error> {
    match text {
      "decimal" => Ok(Self::Decimal),
      "scientific" => Ok(Self::Scientific),
      _ => Err(Error::InvalidData),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  Open,
  Set(Format),
}

enum State {
  Reading,
  Saving(Format),
  Complete(Result<Format, Error>),
}

struct Calculator;

#[doc = "Reject unknown services."]
impl SingleEffectMachine for Calculator {
  type Input = Request;
  type State = State;
  type Effect = Effect<LENGTH>;
  type Request = Reply<LENGTH>;

  fn initialize(
    request: &Request,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect<LENGTH>>, Never> {
    let (state, effect) = match *request {
      Request::Open => (State::Reading, Effect::Read),
      Request::Set(format) => {
        let Ok(bytes) = format.encode();
        (State::Saving(format), Effect::Replace(bytes))
      }
    };

    Ok(SingleTransition {
      state,
      effect: Some(effect),
    })
  }

  fn handle(
    state: State,
    reply: Reply<LENGTH>,
  ) -> Result<SingleTransition<State, Effect<LENGTH>>, Never> {
    let next = match (state, reply) {
      (State::Reading, Reply::Read(Ok(Some(bytes)))) => State::Complete(Format::decode(bytes)),
      (State::Reading, Reply::Read(Ok(None))) => State::Complete(Ok(Format::Decimal)),
      (State::Reading, Reply::Read(Err(error))) => State::Complete(Err(error)),
      (State::Saving(format), Reply::Replaced(Ok(()))) => State::Complete(Ok(format)),
      (State::Saving(_), Reply::Replaced(Err(error))) => State::Complete(Err(error)),
      (unchanged, _) => unchanged,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<SettingsFile: File>(
  request: Request,
) -> impl console_program_runtime::Effect<Format, Error, SettingsFile> {
  move |file: &mut SettingsFile| {
    let effect = configuration::run::<Calculator, _, LENGTH>(&request, 1);

    match console_program_runtime::Effect::run(effect, file) {
      Ok(State::Complete(result)) => result,
      Ok(State::Reading | State::Saving(_)) | Err(_) => Err(Error::Unavailable),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_program_runtime::Effect;

  #[derive(Default)]
  struct Disk {
    bytes: Option<[u8; LENGTH]>,
    failure: Option<Error>,
  }

  impl File for Disk {
    fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
      self
        .bytes
        .as_ref()
        .map(|bytes| bytes.as_slice().try_into().map_err(|_| Error::InvalidData))
        .transpose()
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
      let written = bytes.try_into().map_err(|_| Error::InvalidData)?;

      match self.failure.take() {
        Some(Error::DurabilityUnknown) => {
          self.bytes = Some(written);
          Err(Error::DurabilityUnknown)
        }
        Some(fault) => Err(fault),
        None => {
          self.bytes = Some(written);
          Ok(())
        }
      }
    }
  }

  #[test]
  fn simulation_reopens_the_last_complete_configuration_and_retries() {
    let mut disk = Disk::default();
    assert_eq!(run(Request::Open).run(&mut disk), Ok(Format::Decimal));
    assert_eq!(
      run(Request::Set(Format::Decimal)).run(&mut disk),
      Ok(Format::Decimal)
    );

    for (error, expected) in [
      (Error::Full, Format::Decimal),
      (Error::DurabilityUnknown, Format::Scientific),
    ] {
      disk.failure = Some(error);
      assert_eq!(
        run(Request::Set(Format::Scientific)).run(&mut disk),
        Err(error)
      );
      disk = Disk {
        bytes: disk.bytes,
        failure: None,
      };
      assert_eq!(run(Request::Open).run(&mut disk), Ok(expected));
      assert_eq!(
        run(Request::Set(Format::Scientific)).run(&mut disk),
        Ok(Format::Scientific)
      );
      assert_eq!(
        run(Request::Set(Format::Decimal)).run(&mut disk),
        Ok(Format::Decimal)
      );
    }

    disk.bytes = Some(*b"CALC\x01?");
    assert_eq!(run(Request::Open).run(&mut disk), Err(Error::InvalidData));
  }
}
