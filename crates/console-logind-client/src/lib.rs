//! System bus signals from systemd-logind. Each subscriber owns its sleep policy.

use console_bus::messages::{Kind, Message, Truth, Value};
use console_core_never::Never;

pub const LOGIN: &str = "org.freedesktop.login1";
pub const LOGIN_PATH: &str = "/org/freedesktop/login1";
pub const MANAGER: &str = "org.freedesktop.login1.Manager";
const MEMBER: &str = "PrepareForSleep";

pub fn sleep_match() -> Result<String, Never> {
  Ok(format!(
    "type='signal',sender='{LOGIN}',path='{LOGIN_PATH}',interface='{MANAGER}',member='{MEMBER}'"
  ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SleepSignal {
  Preparing,
  Resumed,
}

/// The bus filters the sender through the subscription rule.
pub fn sleep_signal(message: &Message) -> Result<Option<SleepSignal>, Never> {
  Ok(
    match (
      message.kind,
      message.path.as_deref(),
      message.interface.as_deref(),
      message.member.as_deref(),
      message.values.as_slice(),
    ) {
      (Kind::Signal, Some(LOGIN_PATH), Some(MANAGER), Some(MEMBER), [Value::Truth(value)]) => {
        Some(match value {
          Truth::Yes => SleepSignal::Preparing,
          Truth::No => SleepSignal::Resumed,
        })
      }
      _ => None,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus::messages::Signal;

  #[test]
  fn only_the_manager_signal_with_one_boolean_describes_sleep() {
    let Ok(mut message) = Message::signal(&Signal {
      at: LOGIN_PATH,
      on: MANAGER,
      name: MEMBER,
    });
    assert_eq!(sleep_signal(&message), Ok(None));
    message.values = vec![Value::Unsigned32(1)];
    assert_eq!(sleep_signal(&message), Ok(None));
    message.values = vec![Value::Truth(Truth::Yes), Value::Truth(Truth::No)];
    assert_eq!(sleep_signal(&message), Ok(None));
    message.values = vec![Value::Truth(Truth::Yes)];
    assert_eq!(sleep_signal(&message), Ok(Some(SleepSignal::Preparing)));
    message.values = vec![Value::Truth(Truth::No)];
    assert_eq!(sleep_signal(&message), Ok(Some(SleepSignal::Resumed)));

    message.kind = Kind::Call;
    assert_eq!(sleep_signal(&message), Ok(None));
    message.kind = Kind::Signal;
    message.member = Some("PrepareForShutdown".to_owned());
    assert_eq!(sleep_signal(&message), Ok(None));
    message.member = Some(MEMBER.to_owned());
    message.interface = None;
    assert_eq!(sleep_signal(&message), Ok(None));
    message.interface = Some(MANAGER.to_owned());
    message.path = Some("/other".to_owned());
    assert_eq!(sleep_signal(&message), Ok(None));
  }
}
