//! Calculator's persisted number format and the requests that change it.

#![no_std]
#![forbid(unsafe_code)]

use console_core_schema::{Choices, Codec, Schema, Variant};
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use console_program_runtime::configuration::{self, Effect, File, Reply};

pub use console_program_runtime::configuration::Error;

pub const APPLICATION: &str = "calculator";
pub const RECORD: &str = "number-format";

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The six serialized bytes are a fixed array length and the const generic parameter of configuration::Effect and Reply."
  )
)]
const LENGTH: usize = 6;

#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Format {
  #[default]
  Decimal,
  Scientific,
}

const DECIMAL: Variant<Format> = Variant {
  encoded: "decimal",
  value: Format::Decimal,
};
const SCIENTIFIC: Variant<Format> = Variant {
  encoded: "scientific",
  value: Format::Scientific,
};

pub const FORMAT: Choices<Format> = Choices(&[DECIMAL, SCIENTIFIC]);

impl Format {
  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Decimal => DECIMAL.encoded,
      Self::Scientific => SCIENTIFIC.encoded,
    })
  }
}

impl core::str::FromStr for Format {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Error> {
    FORMAT.decode(text).map_err(|_| Error::InvalidData)
  }
}

#[doc = "The versioned, fixed-width representation used by the configuration runtime."]
pub struct FormatRecord;

const DECIMAL_BYTES: [u8; LENGTH] = *b"CALC\x01D";
const SCIENTIFIC_BYTES: [u8; LENGTH] = *b"CALC\x01S";

impl Schema for FormatRecord {
  type Value = Format;
  type Description = &'static [Variant<Format>];
  type Encoded = [u8; LENGTH];
  type Requirements = ();
  type Error = Error;

  fn describe(&self) -> Result<Self::Description, Never> {
    FORMAT.describe()
  }

  fn check(&self, value: &Format) -> Result<(), Error> {
    FORMAT.check(value).map_err(|_| Error::InvalidData)
  }

  fn read(&self, bytes: &[u8; LENGTH], _: &mut ()) -> Result<Format, Error> {
    match *bytes {
      DECIMAL_BYTES => Ok(Format::Decimal),
      SCIENTIFIC_BYTES => Ok(Format::Scientific),
      _ => Err(Error::InvalidData),
    }
  }

  fn write(&self, value: &Format, _: &mut ()) -> Result<[u8; LENGTH], Error> {
    Ok(match value {
      Format::Decimal => DECIMAL_BYTES,
      Format::Scientific => SCIENTIFIC_BYTES,
    })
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

impl FormatRecord {
  #[doc = "Uses no services."]
  fn bytes(format: Format) -> Result<[u8; LENGTH], Error> {
    Self.encode(&format)
  }

  #[doc = "Uses no services."]
  fn loaded(record: Result<Option<[u8; LENGTH]>, Error>) -> Result<Format, Error> {
    let bytes = record?;
    Self.decode_or(bytes.as_ref(), Format::default())
  }
}

struct Calculator;

#[doc = "Reject unknown services."]
#[doc = "Owner = Calculator configuration caller"]
#[doc = "Lifetime = 1 open or set request"]
#[doc = "Cost = 1 file operation"]
#[doc = "Failure = A read or replacement failure completes the request with its error."]
#[doc = "Recovery = The caller can open or save again."]
#[doc = "Late events = Only the expected operation can complete a pending request."]
#[doc = "Authorize Initialize by configuration caller -> Read, Replace"]
#[doc = "Authorize Read by settings file provider -> none"]
#[doc = "Authorize Replaced by settings file provider -> none"]
impl SingleEffectMachine for Calculator {
  type Input = Request;
  type State = State;
  type Effect = Effect<LENGTH>;
  type Request = Reply<LENGTH>;

  fn initialize(
    request: &Request,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect<LENGTH>>, Never> {
    Ok(match *request {
      Request::Open => SingleTransition {
        state: State::Reading,
        effect: Some(Effect::Read),
      },
      Request::Set(format) => match FormatRecord::bytes(format) {
        Ok(bytes) => SingleTransition {
          state: State::Saving(format),
          effect: Some(Effect::Replace(bytes)),
        },
        Err(error) => SingleTransition {
          state: State::Complete(Err(error)),
          effect: None,
        },
      },
    })
  }

  fn handle(
    state: State,
    reply: Reply<LENGTH>,
  ) -> Result<SingleTransition<State, Effect<LENGTH>>, Never> {
    let next = match (state, reply) {
      (State::Reading, Reply::Read(result)) => State::Complete(FormatRecord::loaded(result)),
      (State::Saving(format), Reply::Replaced(Ok(()))) => State::Complete(Ok(format)),
      (State::Saving(_), Reply::Replaced(Err(error))) => State::Complete(Err(error)),
      (unchanged @ State::Reading, Reply::Replaced(_))
      | (unchanged @ State::Saving(_), Reply::Read(_))
      | (unchanged @ State::Complete(_), _) => unchanged,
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

#[cfg(kani)]
mod proofs {
  use super::*;

  #[kani::proof]
  #[kani::unwind(4)]
  fn number_format_survives_storage() {
    let format = kani::any();
    assert_eq!(
      console_core_schema::laws::round_trip(&FormatRecord, &format),
      Ok(())
    );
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
  fn the_text_and_file_schemas_agree_on_all_formats() {
    let Ok(names) = FormatRecord.describe();

    for variant in names {
      assert_eq!(variant.encoded.parse::<Format>(), Ok(variant.value));
      assert_eq!(variant.value.name(), Ok(variant.encoded));
      assert_eq!(
        console_core_schema::laws::round_trip(&FORMAT, &variant.value),
        Ok(())
      );
      assert_eq!(
        console_core_schema::laws::round_trip(&FormatRecord, &variant.value),
        Ok(())
      );
    }

    assert_eq!(FormatRecord.encode(&Format::Decimal), Ok(*b"CALC\x01D"));
    assert_eq!(FormatRecord.encode(&Format::Scientific), Ok(*b"CALC\x01S"));
    assert_eq!(FormatRecord.decode(b"CALC\x02D"), Err(Error::InvalidData));
    assert_eq!("binary".parse::<Format>(), Err(Error::InvalidData));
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
