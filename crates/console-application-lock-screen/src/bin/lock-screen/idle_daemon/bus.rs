use console_core_computer_concepts::Equality;
use std::collections::BTreeMap;
use std::io;

use console_bus_freedesktop::connection::{Bus, Connector, Effect, NameRequestResult, Receiver, Sender};
use console_bus_freedesktop::messages::{
  ErrorName, Kind, Message, Signal, Truth, ValidationError, Value, Whom,
};
use console_core_never::Never;
use console_application_lock_screen::idle::policy::{Inhibition, Inhibitor, Request, Session};
use console_operating_system_linux_logind_client::{LOGIN, LOGIN_PATH, MANAGER, SleepSignal, sleep_signal};

use super::{Failure, Result};

const SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = console_bus_freedesktop::properties::INTERFACE;
const BLOCK_INHIBITED: &str = "BlockInhibited";

pub struct Login {
  pub incoming: Receiver,
  outgoing: Sender,
  path: String,
}

impl Login {
  #[must_use = "this effect does nothing until it is run"]
  pub fn connect<Dependency: Connector>() -> impl Effect<(Self, Inhibition), Failure, Dependency>
  {
    |connector: &mut Dependency| Self::connect_with(connector)
  }

  fn connect_with(connector: &mut impl Connector) -> Result<(Self, Inhibition)> {
    let mut watch = Bus::system().run(connector)?;
    Bus::subscribe("type='signal',sender='org.freedesktop.login1'").run(&mut watch)?;
    let mut query = Bus::system().run(connector)?;
    let path = Self::session_path(&mut query)?;
    let idle_inhibition = Self::idle_inhibition(&mut query)?;
    let Ok((incoming, outgoing)) = watch.split();

    Ok((
      Self {
        incoming,
        outgoing,
        path,
      },
      idle_inhibition,
    ))
  }

  fn session_path(query: &mut Bus) -> Result<String> {
    let Ok(session) = Message::call(&Whom {
      to: LOGIN,
      at: LOGIN_PATH,
      on: MANAGER,
      calling: "GetSession",
    });
    let Ok(resolve_session) = session.carrying("s", vec![Value::Word("auto".to_owned())]);
    let resolved = Bus::call(&resolve_session).run(query)?;
    let path = match resolved.values.as_slice() {
      [Value::Path(path)] => path.clone(),
      _ => {
        return Err(Failure::from(io::Error::other(format!(
          "logind could not resolve the session: {resolved:?}"
        ))));
      }
    };
    Ok(path)
  }

  fn idle_inhibition(query: &mut Bus) -> Result<Inhibition> {
    let Ok(property) = Message::call(&Whom {
      to: LOGIN,
      at: LOGIN_PATH,
      on: PROPERTIES,
      calling: "Get",
    });
    let Ok(read_inhibitors) = property.carrying(
      "ss",
      vec![
        Value::Word(MANAGER.to_owned()),
        Value::Word(BLOCK_INHIBITED.to_owned()),
      ],
    );
    let current = Bus::call(&read_inhibitors).run(query)?;
    let Ok(reported) = Self::connect_with_reported(&current);
    let idle_inhibition = reported.ok_or_else(|| {
      io::Error::other(format!(
        "logind could not read idle inhibitors: {current:?}"
      ))
    })?;
    Ok(idle_inhibition)
  }

  fn connect_with_reported(current: &Message) -> core::result::Result<Option<Inhibition>, Never> {
    match current.values.as_slice() {
      [value] => inhibition(value),
      _ => Ok(None),
    }
  }

  pub fn next(&mut self) -> Result<Option<Request>> {
    let received = Receiver::receive_if_ready().run(&mut self.incoming)?;
    let Ok(request) = match received.as_ref() {
      Some(message) => self.request(message),
      None => Ok(None),
    };

    Ok(request)
  }

  fn request(&self, message: &Message) -> core::result::Result<Option<Request>, Never> {
    let Ok(sleep) = sleep_signal(message);

    match sleep {
      Some(SleepSignal::Preparing) => return Ok(Some(Request::PreparingForSleep)),
      Some(SleepSignal::Resumed) => return Ok(Some(Request::ResumedFromSleep)),
      None => {}
    }

    self.session_signal(message)
  }

  fn session_signal(&self, message: &Message) -> core::result::Result<Option<Request>, Never> {
    Ok(
      match (
        message.kind,
        message.path.as_deref(),
        message.interface.as_deref(),
        message.member.as_deref(),
        message.values.as_slice(),
      ) {
        (
          Kind::Signal,
          Some(LOGIN_PATH),
          Some(PROPERTIES),
          Some("PropertiesChanged"),
          [Value::Word(interface), changed, _],
        ) => match Equality::from(interface == MANAGER) {
          Equality::Equal => {
            let Ok(value) = changed.keyed(BLOCK_INHIBITED);
            let Ok(now) = value.map(inhibition).transpose();
            now
              .flatten()
              .map(|state| Request::Inhibit(Inhibitor::Logind, state))
          }
          Equality::Unequal => None,
        },
        (Kind::Signal, Some(path), Some(SESSION), Some("Lock"), []) => {
          (path == self.path).then_some(Request::LockRequested)
        }
        _ => None,
      },
    )
  }

  pub fn report(&self, session: Session) -> Result<()> {
    let Ok(call) = Message::call(&Whom {
      to: LOGIN,
      at: &self.path,
      on: SESSION,
      calling: "SetLockedHint",
    });
    let Ok(active) = truth(session);
    let Ok(hint) = call.carrying("b", vec![Value::Truth(active)]);
    let _serial = Sender::say(&hint).run(&mut &self.outgoing)?;

    Ok(())
  }
}

fn inhibition(value: &Value) -> core::result::Result<Option<Inhibition>, Never> {
  let Ok(word) = value.text();

  Ok(word.map(|inhibited| Inhibition::from(inhibited.split(':').any(|entry| entry == "idle"))))
}

fn truth(session: Session) -> core::result::Result<Truth, Never> {
  Ok(match session {
    Session::Locked => Truth::Yes,
    Session::Unlocked | Session::Securing => Truth::No,
  })
}

const SCREEN_SAVER: &str = "org.freedesktop.ScreenSaver";
const SCREEN_PATH: &str = "/org/freedesktop/ScreenSaver";
const DBUS: &str = "org.freedesktop.DBus";

pub struct ScreenSaver {
  pub incoming: Receiver,
  outgoing: Sender,
  state: Inhibitors,
}

impl ScreenSaver {
  #[must_use = "this effect does nothing until it is run"]
  pub fn connect<Dependency: Connector>() -> impl Effect<Option<Self>, Failure, Dependency> {
    |connector: &mut Dependency| Self::connect_with(connector)
  }

  fn connect_with(connector: &mut impl Connector) -> Result<Option<Self>> {
    let mut bus = Bus::session().run(connector)?;
    Bus::subscribe("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg2=''").run(&mut bus)?;

    let named = Bus::request_name(SCREEN_SAVER).run(&mut bus)?;

    match named {
      NameRequestResult::PrimaryOwner | NameRequestResult::AlreadyOwner => {
        let Ok((incoming, outgoing)) = bus.split();

        Ok(Some(Self {
          incoming,
          outgoing,
          state: Inhibitors::default(),
        }))
      }
      NameRequestResult::InQueue | NameRequestResult::Exists => {
        console_core_logging::warn!("The session already has a ScreenSaver service");

        Ok(None)
      }
    }
  }

  pub fn next(&mut self, session: Session) -> Result<Option<Request>> {
    let received = Receiver::receive_if_ready().run(&mut self.incoming)?;

    let message = match received {
      Some(message) => message,
      None => return Ok(None),
    };
    self.next_with_message(session, &message)
  }

  fn next_with_message(
    &mut self,
    session: Session,
    message: &Message,
  ) -> Result<Option<Request>> {
    let Ok(turn) = self.state.handle(message, session);

    match turn.reply {
      Some(reply) => {
        let _serial = Sender::say(&reply).run(&mut &self.outgoing)?;
      }
      None => {}
    }

    Ok(turn.request)
  }

  pub fn report(&self, session: Session) -> Result<()> {
    let Ok(signal) = Message::signal(&Signal {
      at: SCREEN_PATH,
      on: SCREEN_SAVER,
      name: "ActiveChanged",
    });
    let Ok(active) = truth(session);
    let Ok(changed) = signal.carrying("b", vec![Value::Truth(active)]);
    let _serial = Sender::say(&changed).run(&mut &self.outgoing)?;

    Ok(())
  }
}

#[derive(Default)]
struct Inhibitors {
  cookies: BTreeMap<u32, String>,
  last_cookie: u32,
}

struct Turn {
  reply: Option<Message>,
  request: Option<Request>,
}

impl Inhibitors {
  fn handle(&mut self, message: &Message, session: Session) -> core::result::Result<Turn, Never> {
    let before = self.cookies.is_empty();
    let Ok(reply) = self.reply(message, session);
    let request = match (before, self.cookies.is_empty()) {
      (true, false) => Some(Request::Inhibit(
        Inhibitor::ScreenSaver,
        Inhibition::Acquired,
      )),
      (false, true) => Some(Request::Inhibit(Inhibitor::ScreenSaver, Inhibition::Clear)),
      (false, false) | (true, true) => None,
    };

    Ok(Turn { reply, request })
  }

  fn reply(
    &mut self,
    message: &Message,
    session: Session,
  ) -> core::result::Result<Option<Message>, Never> {
    match message.kind {
      Kind::Signal => {
        let Ok(()) = self.owner_changed(message);
        Ok(None)
      }
      Kind::Answer | Kind::ErrorReply => Ok(None),
      Kind::Call => self.call(message, session).map(Some),
    }
  }

  fn owner_changed(&mut self, message: &Message) -> core::result::Result<(), Never> {
    match (
      message.path.as_deref(),
      message.interface.as_deref(),
      message.member.as_deref(),
      message.values.as_slice(),
      message.sender.as_deref(),
    ) {
      (
        Some("/org/freedesktop/DBus"),
        Some(DBUS),
        Some("NameOwnerChanged"),
        [_, Value::Word(owner), Value::Word(replacement)],
        Some(DBUS),
      ) => match replacement.as_str() {
        "" => self.cookies.retain(|_, client| client != owner),
        _ => {}
      },
      _ => {}
    }

    Ok(())
  }

  fn call(
    &mut self,
    message: &Message,
    session: Session,
  ) -> core::result::Result<Message, Never> {
    match (
      message.path.as_deref(),
      message.interface.as_deref(),
      message.member.as_deref(),
      message.values.as_slice(),
    ) {
      (
        Some(SCREEN_PATH | "/ScreenSaver"),
        Some(SCREEN_SAVER),
        Some("Inhibit" | "UnInhibit" | "GetActive"),
        _,
      ) => self.screen_call(message, session),
      (
        Some(SCREEN_PATH | "/ScreenSaver"),
        Some("org.freedesktop.DBus.Introspectable"),
        Some("Introspect"),
        [],
      ) => {
        let Ok(answer) = message.answering();
        let Ok(xml) = Value::word(INTROSPECTION);
        answer.carrying("s", vec![xml])
      }
      _ => message.complaining(ValidationError::UnknownMethod, "Unknown ScreenSaver method"),
    }
  }

  fn screen_call(
    &mut self,
    message: &Message,
    session: Session,
  ) -> core::result::Result<Message, Never> {
    match (
      message.member.as_deref(),
      message.values.as_slice(),
      message.sender.as_deref(),
    ) {
      (Some("Inhibit"), [Value::Word(_app), Value::Word(_reason)], Some(client)) => {
        self.inhibit(message, client)
      }
      (Some("UnInhibit"), [Value::Unsigned32(cookie)], Some(client)) => {
        let Ok(()) = self.reply_for_client(cookie, client);
        message.answering()
      }
      (Some("GetActive"), [], _) => {
        let Ok(answer) = message.answering();
        let Ok(active) = truth(session);
        answer.carrying("b", vec![Value::Truth(active)])
      }
      _ => message.complaining(
        ValidationError::InvalidArgs,
        "Invalid ScreenSaver arguments",
      ),
    }
  }

  fn inhibit(&mut self, message: &Message, client: &str) -> core::result::Result<Message, Never> {
    match self.last_cookie.checked_add(1) {
      Some(cookie) => {
        self.last_cookie = cookie;
        let _vacant = self.cookies.insert(cookie, client.to_owned());
        let Ok(answer) = message.answering();
        answer.carrying("u", vec![Value::Unsigned32(cookie)])
      }
      None => message.failing(
        ErrorName("org.freedesktop.DBus.Error.LimitsExceeded"),
        "No more inhibitor cookies are available",
      ),
    }
  }

  fn reply_for_client(&mut self, cookie: &u32, client: &str) -> core::result::Result<(), Never> {
    match Equality::from(self.cookies.get(cookie).map(String::as_str) == Some(client)) {
      Equality::Equal => {
        let _removed = self.cookies.remove(cookie);
      }
      Equality::Unequal => {}
    }

    Ok(())
  }
}

const INTROSPECTION: &str = r#"<node>
  <interface name="org.freedesktop.ScreenSaver">
    <method name="Inhibit">
      <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="u" direction="out"/>
    </method>
    <method name="UnInhibit"><arg type="u" direction="in"/></method>
    <method name="GetActive"><arg type="b" direction="out"/></method>
    <signal name="ActiveChanged"><arg type="b"/></signal>
  </interface>
</node>"#;

#[cfg(test)]
mod tests {
  use super::*;

  enum Call {
    Inhibit,
    UnInhibit(u32),
  }

  fn call(sender: &str, request: Call) -> core::result::Result<Message, Never> {
    let (member, signature, values) = match request {
      Call::Inhibit => (
        "Inhibit",
        "ss",
        vec![
          Value::Word("app".to_owned()),
          Value::Word("reason".to_owned()),
        ],
      ),
      Call::UnInhibit(cookie) => ("UnInhibit", "u", vec![Value::Unsigned32(cookie)]),
    };
    let Ok(mut message) = Message::call(&Whom {
      to: SCREEN_SAVER,
      at: SCREEN_PATH,
      on: SCREEN_SAVER,
      calling: member,
    });
    message.sender = Some(sender.to_owned());

    message.carrying(signature, values)
  }

  #[test]
  fn inhibition_changes_only_when_the_first_owner_arrives_or_the_last_leaves() {
    let mut state = Inhibitors::default();
    let Ok(first) = call(":1.1", Call::Inhibit);
    let Ok(second) = call(":1.2", Call::Inhibit);
    let Ok(opened) = state.handle(&first, Session::Unlocked);
    let Ok(added) = state.handle(&second, Session::Unlocked);
    assert!(matches!(
      opened.request,
      Some(Request::Inhibit(
        Inhibitor::ScreenSaver,
        Inhibition::Acquired
      ))
    ));
    assert_eq!(
      opened.reply.map(|message| message.values),
      Some(vec![Value::Unsigned32(1)])
    );
    assert!(added.request.is_none());

    let Ok(foreign_cookie) = call(":1.2", Call::UnInhibit(1));
    let Ok(ignored) = state.handle(&foreign_cookie, Session::Unlocked);
    let Ok(own_cookie) = call(":1.2", Call::UnInhibit(2));
    let Ok(removed) = state.handle(&own_cookie, Session::Unlocked);
    assert!(ignored.request.is_none());
    assert!(removed.request.is_none());

    let Ok(mut signal) = Message::signal(&Signal {
      at: "/org/freedesktop/DBus",
      on: DBUS,
      name: "NameOwnerChanged",
    });
    signal.sender = Some(DBUS.to_owned());
    let Ok(disconnected) = signal.carrying(
      "sss",
      vec![
        Value::Word(":1.1".to_owned()),
        Value::Word(":1.1".to_owned()),
        Value::Word(String::new()),
      ],
    );
    let Ok(closed) = state.handle(&disconnected, Session::Unlocked);
    assert!(closed.reply.is_none());
    assert!(matches!(
      closed.request,
      Some(Request::Inhibit(Inhibitor::ScreenSaver, Inhibition::Clear))
    ));
  }
}
