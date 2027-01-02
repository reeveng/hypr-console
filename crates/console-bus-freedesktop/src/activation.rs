//! Application activation over a dedicated session bus connection.
//! The application decides which action names and parameters it accepts.
//! An accepted call is a request, never proof of access to the target.

use crate::{
  connection::{Bus, ConnectionError, Connector, Deferred, Effect, NameRequestResult},
  messages::{Kind, Message, ValidationError, Value, Whom},
};
use console_core_never::Never;
use std::os::fd::{AsFd, BorrowedFd};

const INTERFACE: &str = "org.freedesktop.Application";
const METHOD: &str = "ActivateAction";
const SIGNATURE: &str = "sava{sv}";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Application {
  name: String,
  path: String,
}

#[derive(Debug, Eq, PartialEq)]
pub struct InvalidApplication;

impl Application {
  pub fn new(name: &str) -> Result<Self, InvalidApplication> {
    Self::validate(name)?;
    Ok(Self {
      name: name.to_owned(),
      path: format!("/{}", name.replace('.', "/").replace('-', "_")),
    })
  }

  pub fn name(&self) -> &str {
    &self.name
  }

  fn validate(application: &str) -> Result<(), InvalidApplication> {
    match (application.len(), application.split_once('.')) {
      (1..=255, Some(_)) => application.split('.').try_for_each(Self::validate_part),
      _ => Err(InvalidApplication),
    }
  }

  fn validate_part(part: &str) -> Result<(), InvalidApplication> {
    let mut bytes = part.bytes();

    match bytes.next() {
      Some(b'A'..=b'Z' | b'a'..=b'z' | b'_') => {}
      _ => return Err(InvalidApplication),
    }

    for byte in bytes {
      match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' => {}
        _ => return Err(InvalidApplication),
      }
    }

    Ok(())
  }

  #[must_use]
  pub fn claim<C: Connector>(&self) -> impl Effect<Bus, ConnectionError, C> {
    move |host: &mut C| {
      let mut bus = Bus::session().run(host)?;
      let ownership = Bus::request_name(&self.name).run(&mut bus)?;

      match ownership {
        NameRequestResult::PrimaryOwner | NameRequestResult::AlreadyOwner => Ok(bus),
        NameRequestResult::InQueue | NameRequestResult::Exists => Err(ConnectionError::Rejected(
          "application is already running".into(),
        )),
      }
    }
  }

  #[doc = "Supply the action parameters as D-Bus variants."]
  pub fn invocation(
    &self,
    action: &str,
    parameters: impl IntoIterator<Item = Value>,
  ) -> Result<Message, Never> {
    let Ok(message) = Message::call(&Whom {
      to: &self.name,
      at: &self.path,
      on: INTERFACE,
      calling: METHOD,
    });
    message.carrying(
      SIGNATURE,
      vec![
        Value::Word(action.to_owned()),
        Value::List(parameters.into_iter().collect()),
        Value::List(Vec::new()),
      ],
    )
  }

  #[doc = "Build the reply before dispatch. The caller must send it successfully"]
  #[doc = "before handing the decoded request to the application."]
  pub fn answer<T>(
    &self,
    message: &Message,
    decode: impl FnOnce(&str, &[Value]) -> Option<T>,
  ) -> Result<(Message, Option<T>), Never> {
    let Ok(request) = self.request(message);
    let accepted = request.and_then(|(name, parameters)| decode(name, parameters));
    let Ok(reply) = match accepted {
      Some(_) => message.answering(),
      None => message.complaining(ValidationError::InvalidArgs, "invalid application action"),
    };
    Ok((reply, accepted))
  }

  fn request<'a>(&self, message: &'a Message) -> Result<Option<(&'a str, &'a [Value])>, Never> {
    Ok(
      match (
        message.kind,
        message.interface.as_deref(),
        message.member.as_deref(),
        message.shape.as_str(),
        message.values.as_slice(),
      ) {
        (
          Kind::Call,
          Some(INTERFACE),
          Some(METHOD),
          SIGNATURE,
          [
            Value::Word(action),
            Value::List(parameters),
            Value::List(_platform),
          ],
        ) if message.destination.as_ref() == Some(&self.name)
          && message.path.as_ref() == Some(&self.path) =>
        {
          Some((action, parameters))
        }
        _ => None,
      },
    )
  }
}

#[doc = "A dedicated bus connection. Dropping the listener releases the name."]
pub struct Listener {
  application: Application,
  bus: Bus,
}

impl AsFd for Listener {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.bus.as_fd()
  }
}

impl Listener {
  #[must_use]
  pub fn open<C: Connector>(name: &str) -> impl Effect<Self, ConnectionError, C> {
    move |host: &mut C| {
      let application = Application::new(name)
        .map_err(|_invalid| ConnectionError::Rejected("invalid application name".into()))?;
      let bus = application.claim().run(host)?;
      Ok(Self { application, bus })
    }
  }

  #[doc = "Build a call for the claimed identity and send it on its owning connection."]
  #[doc = "Check deferred input before waiting for socket readiness again."]
  #[must_use]
  pub fn call(
    build: impl FnOnce(&Application) -> Result<Message, Never>,
  ) -> impl Effect<Message, ConnectionError, Self> {
    move |listener: &mut Self| {
      let Ok(message) = build(&listener.application);
      Bus::call(&message).run(&mut listener.bus)
    }
  }

  pub fn deferred(&self) -> Result<Deferred, Never> {
    self.bus.deferred()
  }

  #[doc = "Drain at most sixteen messages per turn so other inputs remain responsive."]
  #[must_use]
  pub fn poll<T>(
    decode: impl Fn(&str, &[Value]) -> Option<T>,
  ) -> impl Effect<Option<T>, ConnectionError, Self> {
    move |listener: &mut Self| {
      for _step in 0..16 {
        let next = Bus::receive_if_ready().run(&mut listener.bus)?;
        let message = match next {
          Some(call) => call,
          None => break,
        };

        match message.kind {
          Kind::Call => {}
          Kind::Answer | Kind::ErrorReply | Kind::Signal => continue,
        }

        let Ok((reply, accepted)) = listener.application.answer(&message, &decode);
        let _serial = Bus::say(&reply).run(&mut listener.bus)?;

        match accepted {
          Some(action) => return Ok(Some(action)),
          None => continue,
        }
      }

      Ok(None)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_call_must_match_the_registered_name_path_and_signature() -> Result<(), InvalidApplication>
  {
    let app = Application::new("org.example.Test-App")?;
    let other = Application::new("org.example.Test_App")?;
    let Ok(mut call) = app.invocation("show", []);
    assert_eq!(other.request(&call), Ok(None));
    let path = call.path.take();
    assert_eq!(app.request(&call), Ok(None));
    call.path = path;
    call.values.push(Value::Word("extra".into()));
    assert_eq!(app.request(&call), Ok(None));
    let _extra = call.values.pop();
    assert_eq!(app.request(&call), Ok(Some(("show", [].as_slice()))));
    call.shape.clear();
    assert_eq!(app.request(&call), Ok(None));
    Ok(())
  }
}
