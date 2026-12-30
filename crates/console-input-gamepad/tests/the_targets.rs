//! What InputPlumber actually makes, held against what this desktop says it
//! will be.
//!
//! `targets.rs` names a target in the profile and, on the same line, the two
//! numbers the device arrives wearing, because those are what tell it from
//! another program's virtual pad. The numbers are InputPlumber's to choose and
//! not this tree's, so the one thing that can go wrong is that it changes them
//! and nothing here notices until a handheld comes up with no buttons.
//!
//! The capture is the device's own answer -- `just capture` writes it off the
//! machine -- so asking it here is the last moment that drift is cheap.

use console_core_never::Never;
use console_core_schema::Schema;
use console_input_gamepad::GamepadError;
use console_input_gamepad::capture::Descriptor;
use console_input_gamepad::capture::load_capture;
use console_input_gamepad::targets::{ASKED, Identity};

fn names_of<'a>(
  devices: impl Iterator<Item = &'a Descriptor>,
  expected: Identity,
) -> Result<Vec<&'a str>, Never> {
  Ok(
    devices
      .flat_map(|device| {
        let actual = Identity {
          vendor: device.vendor,
          product: device.product,
        };
        let Ok(selected) =
          console_core_schema::Identity::SCHEMA
            .when_equivalent(&actual, &expected, || device.name.as_str());
        selected
      })
      .collect(),
  )
}

#[test]
fn every_target_this_desktop_asks_for_is_on_the_device_wearing_what_it_says()
-> Result<(), GamepadError> {
  let every = load_capture()?;

  for target in ASKED {
    let Ok(identity) = target.identity();
    let Ok(asked) = target.as_str();

    let Ok(found) = names_of(every.values(), identity);

    assert!(
      !found.is_empty(),
      "the profile asks InputPlumber for {asked} and this desktop finds it by \
             {:#06x}:{:#06x}, which nothing in the capture is wearing. Either InputPlumber \
             names it differently now or it makes it differently, and the daemon will open \
             someone else's device or none at all",
      identity.vendor,
      identity.product
    );
  }

  Ok(())
}

#[test]
fn nothing_else_on_the_device_is_wearing_a_targets_numbers() -> Result<(), GamepadError> {
  let every = load_capture()?;

  for target in ASKED {
    let Ok(identity) = target.identity();
    let Ok(asked) = target.as_str();

    let Ok(wearing) = names_of(every.values(), identity);

    assert_eq!(
      wearing.len(),
      1,
      "{asked} is found by two numbers and {wearing:?} answer to them, so which device \
             the daemon opens is whichever the kernel lists first"
    );
  }

  Ok(())
}
