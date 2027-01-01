//! Translate validated input preferences for startup and live reconfiguration.
use console_core_never::Never;
use console_device_preferences::input::{Acceleration, CapsLock, Placement, Value};

use crate::{DispatchResult, Effect, Request, reload_configuration, request, socket::Connection};

pub fn option(value: Value) -> Result<Option<String>, Never> {
  Ok(match value {
    Value::CapsLock(CapsLock::Super) => Some("kb_options = \"caps:super\"".to_owned()),
    Value::Placement(Placement::New) => Some("new_workspace = true".to_owned()),
    Value::CapsLock(CapsLock::Default) | Value::Placement(Placement::Current) => None,
    Value::Speed(speed) => {
      let Ok(sensitivity) = speed.sensitivity();
      Some(format!("sensitivity = {sensitivity:.2}"))
    }
    Value::Acceleration(profile @ (Acceleration::Adaptive | Acceleration::Flat)) => {
      let Ok(name) = profile.value();
      Some(format!("accel_profile = {name:?}"))
    }
    Value::Acceleration(Acceleration::Default) | Value::Delay(_) => None,
  })
}

#[must_use = "apply a saved preference to the current session"]
pub fn apply<Session: Connection>(value: Value) -> impl Effect<DispatchResult, Never, Session> {
  move |session: &mut Session| {
    let Ok(field) = option(value);

    match field {
      Some(option) => request(
        Request::Script,
        &format!("hl.config({{ input = {{ {option} }} }})"),
      )
      .run(session),
      None => match value {
        Value::Acceleration(_) | Value::CapsLock(_) | Value::Placement(_) => {
          reload_configuration().run(session)
        }
        Value::Speed(_) | Value::Delay(_) => Ok(DispatchResult::Success),
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_preferences::input::Speed;

  #[test]
  fn pointer_fields_are_bounded_and_device_default_omits_the_profile()
  -> Result<(), console_device_preferences::input::InvalidSpeed> {
    for (entered, expected) in [
      ("-100", "-1.00"),
      ("0", "0.00"),
      (" +69 ", "0.69"),
      ("100", "1.00"),
    ] {
      let speed = Speed::parse(entered)?;
      assert_eq!(
        option(Value::Speed(speed)),
        Ok(Some(format!("sensitivity = {expected}")))
      );
    }

    assert_eq!(option(Value::Acceleration(Acceleration::Default)), Ok(None));
    assert_eq!(
      option(Value::Acceleration(Acceleration::Flat)),
      Ok(Some("accel_profile = \"flat\"".to_owned()))
    );
    Ok(())
  }
}
