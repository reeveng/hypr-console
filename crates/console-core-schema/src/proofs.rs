//! Use a fixed-width representation for the generic codec laws. This keeps
//! allocations, text formatting and unrelated defaults out of these proofs.

use super::*;

struct Byte;

impl Schema for Byte {
  type Value = u8;
  type Encoded = u8;
  type Error = Unknown;
  type Description = ();
  type Requirements = ();

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, _: &u8) -> Result<(), Unknown> {
    Ok(())
  }

  fn read(&self, byte: &u8, _: &mut ()) -> Result<u8, Unknown> {
    Ok(*byte)
  }

  fn write(&self, byte: &u8, _: &mut ()) -> Result<u8, Unknown> {
    Ok(*byte)
  }
}

#[kani::proof]
fn optional_and_default_preserve_all_explicit_values() {
  let value: Option<u8> = kani::any();
  let fallback: u8 = kani::any();
  let schema = WithDefault {
    schema: Byte,
    fallback,
  };
  assert!(laws::round_trip(&Optional(Byte), &value).is_ok());
  assert!(laws::idempotent(&schema, &value).is_ok());

  match value {
    None => assert_eq!(schema.decode(&value), Ok(fallback)),
    Some(explicit) => assert_eq!(schema.decode(&value), Ok(explicit)),
  }
}

#[kani::proof]
fn migration_is_idempotent_and_refuses_newer_versions() {
  let schema = Versioned {
    schema: Byte,
    version: 1,
    migrate: |_, value, _| Ok(!value),
  };
  let input = Revision {
    version: kani::any(),
    data: kani::any(),
  };
  match input.version {
    0 => assert_eq!(schema.decode(&input), Ok(!input.data)),
    1 => assert_eq!(schema.decode(&input), Ok(input.data)),
    newer => {
      assert_eq!(schema.decode(&input), Err(VersionError::Future(newer)));
      return;
    }
  }

  assert!(laws::idempotent(&schema, &input).is_ok());
}

#[kani::proof]
fn bounded_values_are_reflexive_and_invalid_values_are_refused() {
  let domain = Integer(-100..=100);
  let speed: i32 = kani::any();

  match speed {
    -100..=100 => assert_eq!(domain.equivalent(&speed, &speed), Ok(Equivalence::Equal)),
    _ => assert_eq!(domain.check(&speed), Err(InvalidInteger::OutOfRange)),
  }
}
