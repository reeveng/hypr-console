//! Post on the connection that owns the application's activatable bus name.
//! Register the application action `notification` with a uint64 parameter.
//! Resolve the identifier in private storage after checking the active account.
use crate::{
  requests::{AT, NOTIFICATIONS},
  saying::Content,
};
use console_bus_freedesktop::{
  activation::{self, Application},
  connection::{Bus, ConnectionError, Effect},
  messages::{Kind, Message, Value, Whom},
};
use console_core_never::Never;
use std::num::NonZeroU64;
use std::os::fd::{AsFd, BorrowedFd};

pub use console_bus_freedesktop::activation::InvalidApplication;
pub use console_bus_freedesktop::connection::{Deferred, LocalBus};

const ACTION: &str = "notification";

pub const HINT: &str = "x-console-activation";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
  application: Application,
  pub id: NonZeroU64,
}

impl Action {
  pub fn new(application: &str, id: NonZeroU64) -> Result<Self, InvalidApplication> {
    let application = Application::new(application)?;
    Ok(Self { application, id })
  }

  pub fn application(&self) -> &str {
    self.application.name()
  }

  pub fn notification(&self, content: Content<'_>, replace: u32) -> Result<Message, Never> {
    notification(&self.application, self.id, content, replace)
  }

  #[must_use]
  pub fn post(
    &self,
    content: Content<'_>,
    replace: u32,
  ) -> impl Effect<u32, ConnectionError, Bus> {
    move |bus: &mut Bus| {
      let Ok(message) = self.notification(content, replace);
      let reply = Bus::call(&message).run(bus)?;
      posted(reply)
    }
  }

  #[doc = "org.freedesktop.Application. The bus starts the registered service"]
  #[doc = "when necessary. No display text, user-provided method or command line."]
  pub fn invocation(&self) -> Result<Message, Never> {
    let Ok(parameter) = Value::variant("t", Value::Unsigned64(self.id.get()));
    self.application.invocation(ACTION, [parameter])
  }

  #[doc = "For a short-lived background sender. Keep the name until Notify replies."]
  #[must_use]
  pub fn post_once(&self, content: Content<'_>) -> impl Effect<u32, ConnectionError, LocalBus> {
    move |host: &mut LocalBus| {
      let mut bus = self.application.claim().run(host)?;
      self.post(content, 0).run(&mut bus)
    }
  }
}

#[doc = "Accept only the notification action with a single nonzero uint64."]
pub struct Listener(activation::Listener);

impl AsFd for Listener {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

impl Listener {
  #[must_use]
  pub fn open(application: &str) -> impl Effect<Self, ConnectionError, LocalBus> {
    activation::Listener::open(application).map(Self)
  }

  #[doc = "Post or replace a notification as this listener's application."]
  #[doc = "After the call, poll deferred input before waiting on the descriptor again."]
  #[must_use]
  pub fn post(
    id: NonZeroU64,
    content: Content<'_>,
    replace: u32,
  ) -> impl Effect<u32, ConnectionError, Self> {
    move |listener: &mut Self| {
      let request =
        activation::Listener::call(|application| notification(application, id, content, replace));
      let reply = request.run(&mut listener.0)?;
      posted(reply)
    }
  }

  pub fn deferred(&self) -> Result<Deferred, Never> {
    self.0.deferred()
  }

  #[must_use]
  pub fn poll() -> impl Effect<Option<NonZeroU64>, ConnectionError, Self> {
    activation::Listener::poll(requested).requiring(|listener: &mut Self| &mut listener.0)
  }
}

fn notification(
  application: &Application,
  id: NonZeroU64,
  content: Content<'_>,
  replace: u32,
) -> Result<Message, Never> {
  let Ok(call) = Message::call(&Whom {
    to: NOTIFICATIONS,
    at: AT,
    on: NOTIFICATIONS,
    calling: "Notify",
  });
  let Ok(desktop) = Value::variant("s", Value::Word(application.name().to_owned()));
  let Ok(action) = Value::variant("t", Value::Unsigned64(id.get()));
  let hints = Value::List(vec![
    Value::Group(vec![Value::Word("desktop-entry".into()), desktop]),
    Value::Group(vec![Value::Word(HINT.into()), action]),
  ]);
  call.carrying(
    "susssasa{sv}i",
    vec![
      Value::Word(application.name().to_owned()),
      Value::Unsigned32(replace),
      Value::Word(String::new()),
      Value::Word(content.summary.to_owned()),
      Value::Word(content.body.to_owned()),
      Value::List(Vec::new()),
      hints,
      Value::Signed32(-1),
    ],
  )
}

fn posted(reply: Message) -> Result<u32, ConnectionError> {
  match (reply.kind, reply.values.as_slice()) {
    (Kind::Answer, [Value::Unsigned32(id @ 1..)]) => Ok(*id),
    _ => Err(ConnectionError::Rejected(
      "notification rejected".to_owned(),
    )),
  }
}

fn requested(action: &str, parameters: &[Value]) -> Option<NonZeroU64> {
  match (action, parameters) {
    (ACTION, [Value::Variant { shape, value }]) if shape == "t" => match value.as_ref() {
      Value::Unsigned64(token) => NonZeroU64::new(*token),
      _ => None,
    },
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_post_uses_the_claimed_application_and_requires_a_nonzero_reply()
  -> Result<(), InvalidApplication> {
    let name = "org.example.Running";
    let application = Application::new(name)?;
    let content = Content {
      summary: "Update",
      body: "",
    };
    let Ok(request) = notification(&application, NonZeroU64::MAX, content, 45);
    assert_eq!(request.values.first(), Some(&Value::Word(name.to_owned())));
    assert_eq!(request.values.get(1), Some(&Value::Unsigned32(45)));
    let Ok(answer) = request.answering();
    let Ok(reply) = answer.carrying("u", vec![Value::Unsigned32(45)]);
    assert_eq!(posted(reply), Ok(45));
    let Ok(answer) = request.answering();
    let Ok(zero) = answer.carrying("u", vec![Value::Unsigned32(0)]);
    assert!(matches!(posted(zero), Err(ConnectionError::Rejected(_))));
    Ok(())
  }

  #[test]
  fn the_receiver_rejects_other_actions_zero_and_extra_parameters() {
    let Ok(id) = Value::variant("t", Value::Unsigned64(1));
    let Ok(zero) = Value::variant("t", Value::Unsigned64(0));
    assert_eq!(requested(ACTION, &[zero]), None);
    assert_eq!(requested("open", std::slice::from_ref(&id)), None);
    assert_eq!(
      requested(ACTION, std::slice::from_ref(&id)),
      Some(NonZeroU64::MIN)
    );
    assert_eq!(requested(ACTION, &[id.clone(), id]), None);
  }

  #[test]
  fn only_the_opaque_parameter_survives_bus_activation() -> Result<(), &'static str> {
    for name in ["", ":1.1", "sh", "a.b/c", "a..b", "a.b --launch", "a.0b"] {
      assert_eq!(Action::new(name, NonZeroU64::MIN), Err(InvalidApplication));
    }

    let action =
      Action::new("org.example.Test-App", NonZeroU64::MAX).map_err(|_| "application name")?;
    let Ok(call) = action.invocation();
    let encoded = call.bytes(1).map_err(|_| "encode activation")?;
    let mut message =
      console_bus_freedesktop::messages::read(&encoded).map_err(|_| "decode activation")?;
    assert_eq!(message.destination.as_deref(), Some(action.application()));
    assert_eq!(
      message.interface.as_deref(),
      Some("org.freedesktop.Application")
    );
    assert_eq!(message.member.as_deref(), Some("ActivateAction"));
    assert_eq!(message.shape, "sava{sv}");
    assert_eq!(message.path.as_deref(), Some("/org/example/Test_App"));
    let Ok(parameter) = Value::variant("t", Value::Unsigned64(u64::MAX));
    assert_eq!(
      message.values,
      vec![
        Value::Word("notification".into()),
        Value::List(vec![parameter]),
        Value::List(Vec::new())
      ]
    );
    message.sender = Some(":1.9".into());
    let Ok((reply, token)) = action.application.answer(&message, requested);
    assert_eq!(token, Some(action.id));
    let wire = reply.bytes(2).map_err(|_| "encode reply")?;
    let answer = console_bus_freedesktop::messages::read(&wire).map_err(|_| "decode reply")?;
    assert_eq!(answer.kind, Kind::Answer);
    assert_eq!(answer.reply_to, Some(message.serial));
    assert_eq!(answer.destination, message.sender);
    assert!(answer.values.is_empty());

    message.path = Some("/org/example/Other".into());
    let Ok((error, token)) = action.application.answer(&message, requested);
    assert_eq!(token, None);
    assert_eq!(error.kind, Kind::ErrorReply);
    assert_eq!(error.reply_to, Some(message.serial));
    Ok(())
  }
}
