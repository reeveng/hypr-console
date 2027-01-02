//! The listener verifies ownership before handing a request to the UI.
//! No untrusted display string may select a service to start.
use super::delivery::Event;
use super::{
  DESKTOP_ENTRY, Holding, Kind, Message, NOTIFICATIONS, Never, Turn, Value, find_hint, notifying,
  refused, text_of,
};
use console_bus_freedesktop::{
  connection::{BUS, BUS_PATH, Bus, ConnectionError, Connector, Effect},
  messages::Whom,
};
use console_core_time::Duration;
use console_notifications_client::activation::{Action, HINT};
use std::num::NonZeroU64;

pub struct Posted {
  message: Message,
  authorized: Option<Action>,
}

impl Posted {
  pub(super) fn receive(self, holding: &mut Holding) -> Result<Turn, Never> {
    match self.authorized {
      Some(action) => notifying(holding, &self.message, Some(action)),
      None => refused(
        &self.message,
        "activation requires an application name owned by the sender",
      ),
    }
  }
}

#[must_use]
pub fn incoming<C: Connector>(message: Message) -> impl Effect<Event, Never, C> {
  move |connector: &mut C| admit(message, |action| owner(action, connector))
}

fn admit(
  message: Message,
  lookup: impl FnOnce(&Action) -> Result<Message, ConnectionError>,
) -> Result<Event, Never> {
  match (
    message.kind,
    message.interface.as_deref(),
    message.member.as_deref(),
  ) {
    (Kind::Call, Some(NOTIFICATIONS), Some("Notify")) => {}
    _ => return Ok(Event::Bus(message)),
  }

  let hints = message.values.get(6);
  let Ok(token) = find_hint(hints, HINT);
  let token = match token {
    Some(value) => value,
    None => return Ok(Event::Bus(message)),
  };
  let Ok(desktop) = find_hint(hints, DESKTOP_ENTRY);
  let Ok(name) = text_of(desktop);
  let Ok(action) = requested_action(&name, token);
  let authorized = match (action, message.sender.as_deref(), message.shape.as_str()) {
    (Some(asked), Some(sender), "susssasa{sv}i") if sender.starts_with(':') => {
      match lookup(&asked) {
        Ok(reply) => verified(asked, sender, &reply),
        Err(fault) => {
          console_core_logging::warn!("Could not verify notification ownership: {fault}");
          None
        }
      }
    }
    _ => None,
  };

  Ok(Event::Posted(Posted {
    message,
    authorized,
  }))
}

fn requested_action(name: &str, token: &Value) -> Result<Option<Action>, Never> {
  let Ok(value) = token.inner();
  let id = match value {
    Value::Unsigned64(number) => NonZeroU64::new(*number),
    _ => None,
  };

  Ok(match id {
    Some(number) => match Action::new(name, number) {
      Ok(action) => Some(action),
      Err(_invalid_name) => None,
    },
    None => None,
  })
}

fn owner(action: &Action, connector: &mut impl Connector) -> Result<Message, ConnectionError> {
  let Ok(query) = Message::call(&Whom {
    to: BUS,
    at: BUS_PATH,
    on: BUS,
    calling: "GetNameOwner",
  });
  let Ok(name) = Value::word(action.application());
  let Ok(request) = query.carrying("s", vec![name]);
  let mut bus = Bus::session().run(connector)?;
  Bus::call_within(&request, Duration::from_millis(500)).run(&mut bus)
}

fn verified(action: Action, sender: &str, reply: &Message) -> Option<Action> {
  match (reply.kind, reply.values.as_slice()) {
    (Kind::Answer, [Value::Word(owner)]) if sender == owner => Some(action),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::serving::{Choice, Target};
  use console_bus_freedesktop::connection::{LocalBus, NameRequestResult};
  use console_notifications_client::saying::Content;

  const APP: &str = "org.example.ConsoleActivationTest";

  fn post(action: &Action, sender: &str) -> Message {
    let Ok(mut message) = action.notification(
      Content {
        summary: "Private title",
        body: "Private text",
      },
      0,
    );
    message.sender = Some(sender.to_owned());
    message.serial = 1;
    message
  }

  fn receive_post(
    holding: &mut Holding,
    message: Message,
    owner: &str,
  ) -> Result<Turn, &'static str> {
    let encoded = message.bytes(1).map_err(|_| "encode notification")?;
    let request =
      console_bus_freedesktop::messages::read(&encoded).map_err(|_| "decode notification")?;
    let Ok(answer) = request.answering();
    let Ok(reply) = answer.carrying("s", vec![Value::Word(owner.to_owned())]);
    let Ok(event) = admit(request, |action| {
      assert_eq!(action.application(), APP);
      Ok(reply)
    });

    match event {
      Event::Posted(posted) => {
        let Ok(turn) = posted.receive(holding);
        Ok(turn)
      }
      _ => Err("expected an activation request"),
    }
  }

  #[test]
  fn spoofed_entry_cannot_arm_a_route_and_an_archive_cannot_replay_it() -> Result<(), &'static str>
  {
    let action = Action::new(APP, NonZeroU64::MAX).map_err(|_| "name")?;
    let mut holding = Holding::default();
    let rejected = receive_post(&mut holding, post(&action, ":1.8"), ":1.9")?;
    assert_eq!(rejected.say.map(|reply| reply.kind), Some(Kind::ErrorReply));
    assert_eq!(rejected.arm, None);
    let turn = receive_post(&mut holding, post(&action, ":1.9"), ":1.9")?;
    let armed = turn.arm.ok_or("not armed")?;
    let target = Target {
      id: armed.id,
      raised: armed.raised,
      choice: Choice::Open,
    };
    let Ok(click) = holding.open_from_inbox(target);
    assert_eq!(click.open.and_then(|origin| origin.action), Some(action));
    let Ok(again) = holding.open_from_inbox(target);
    assert_eq!(again.open, None);
    Ok(())
  }

  #[test]
  fn a_retained_banner_has_one_private_inbox_action_until_withdrawn() -> Result<(), &'static str>
  {
    let action = Action::new(APP, NonZeroU64::MAX).map_err(|_| "name")?;
    let mut holding = Holding::default();
    let timed_out = |holding: &mut Holding| -> Result<Target, &'static str> {
      let turn = receive_post(holding, post(&action, ":1.9"), ":1.9")?;
      let armed = turn.arm.ok_or("not armed")?;
      let Ok(_closed) = holding.ran_out(&armed);
      Ok(Target {
        id: armed.id,
        raised: armed.raised,
        choice: Choice::Open,
      })
    };
    let target = timed_out(&mut holding)?;
    let Ok(inbox) = super::super::to_inbox(&holding);
    let Ok(snapshot) = console_notifications_client::reading::serialize(&inbox);
    assert!(!snapshot.contains(&action.id.to_string()));
    let Ok(stale) = holding.open_from_inbox(Target {
      raised: 0,
      ..target
    });
    assert!(stale.open.is_none());
    let Ok(first) = holding.open_from_inbox(target);
    assert_eq!(
      first.open.and_then(|origin| origin.action).as_ref(),
      Some(&action)
    );
    assert_eq!(first.changed, super::super::Modified::Yes);
    let Ok(after) = super::super::to_inbox(&holding);
    assert_eq!(after.earlier.first().and_then(|notice| notice.raised), None);
    let Ok(second) = holding.open_from_inbox(target);
    assert_eq!(second.open, None);

    let closed = timed_out(&mut holding)?;
    let Ok(_gone) = holding.closed(closed.id);
    let Ok(click) = holding.open_from_inbox(closed);
    assert_eq!(click.open, None);
    let cleared = timed_out(&mut holding)?;
    let Ok(_gone) = holding.cleared();
    let Ok(click) = holding.open_from_inbox(cleared);
    assert_eq!(click.open, None);
    Ok(())
  }

  #[test]
  #[ignore = "run with dbus-run-session and CONSOLE_TEST_PRIVATE_BUS=1"]
  fn a_running_listener_can_post_and_receive_a_click_during_the_call()
  -> Result<(), ConnectionError> {
    use console_notifications_client::activation::{Deferred, Listener};

    // Never claim the notification service on a regular desktop session.
    assert_eq!(
      std::env::var("CONSOLE_TEST_PRIVATE_BUS").as_deref(),
      Ok("1")
    );
    let mut service = Bus::session().run(&mut LocalBus)?;
    let claim = Bus::request_name(NOTIFICATIONS).run(&mut service)?;
    assert_eq!(claim, NameRequestResult::PrimaryOwner);
    let mut listener = Listener::open(APP).run(&mut LocalBus)?;
    let worker = std::thread::spawn(move || reply_after_click(&mut service));
    let content = Content {
      summary: "New message",
      body: "",
    };
    let id = Listener::post(NonZeroU64::MAX, content, 0).run(&mut listener)?;
    assert_eq!(listener.deferred(), Ok(Deferred::Ready));
    assert_eq!(Listener::poll().run(&mut listener)?, Some(NonZeroU64::MAX));
    let sent = worker.join().map_err(|_| ConnectionError::Ended)??;
    assert_eq!(sent, id);
    assert_eq!(Listener::poll().run(&mut listener)?, None);
    Ok(())
  }

  fn reply_after_click(service: &mut Bus) -> Result<u32, ConnectionError> {
    let mut holding = Holding::default();
    for _step in 0..16 {
      let message = Bus::receive().run(service)?;
      let Ok(event) = incoming(message).run(&mut LocalBus);
      let Event::Posted(posted) = event else {
        continue;
      };
      let Ok(turn) = posted.receive(&mut holding);
      let armed = turn.arm.ok_or(ConnectionError::Ended)?;
      let Ok(click) = holding.open_from_inbox(Target {
        id: armed.id,
        raised: armed.raised,
        choice: Choice::Open,
      });
      let action = click
        .open
        .and_then(|origin| origin.action)
        .ok_or(ConnectionError::Ended)?;
      let Ok(call) = action.invocation();
      let _click = Bus::say(&call).run(service)?;
      let reply = turn.say.ok_or(ConnectionError::Ended)?;
      let _answer = Bus::say(&reply).run(service)?;
      return Ok(armed.id);
    }
    Err(ConnectionError::Ended)
  }

  #[test]
  #[ignore = "requires a private session bus with a service entry for the receiver test"]
  fn cold_start() -> Result<(), ConnectionError> {
    let mut app = Bus::session().run(&mut LocalBus)?;
    let claim = Bus::request_name(APP).run(&mut app)?;
    assert!(matches!(claim, NameRequestResult::PrimaryOwner));
    let Ok(sender) = app.unique_name();
    let action =
      Action::new(APP, NonZeroU64::MAX).map_err(|_| ConnectionError::Rejected("name".into()))?;
    let Ok(event) = incoming(post(&action, sender)).run(&mut LocalBus);
    let mut state = Holding::default();
    let turn = match event {
      Event::Posted(posted) => {
        let Ok(turn) = posted.receive(&mut state);
        turn
      }
      _ => return Err(ConnectionError::Rejected("missing notification".into())),
    };
    let armed = turn.arm.ok_or(ConnectionError::Ended)?;
    drop(app);
    let Ok(_closed) = state.ran_out(&armed);
    let Ok(click) = state.open_from_inbox(Target {
      id: armed.id,
      raised: armed.raised,
      choice: Choice::Open,
    });
    let origin = click.open.ok_or(ConnectionError::Ended)?;
    let mut services = (LocalBus, console_compositor::LocalCompositor::default());
    let opened = origin.open().run(&mut services);
    assert!(matches!(opened, Ok(crate::activation::Opened::Activated)));
    Ok(())
  }

  #[test]
  #[ignore = "started on demand by the private test bus"]
  fn receiver() -> Result<(), ConnectionError> {
    use console_notifications_client::activation::Listener;
    use console_operating_system_waiting::{
      Schedule, clock::LiveClock, until_some_handed_result,
    };

    let mut listener = Listener::open(APP).run(&mut LocalBus)?;
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(3), Duration::from_millis(5));
    let token = LiveClock::run(until_some_handed_result(
      patience,
      &mut listener,
      |service| Listener::poll().run(service),
    ))?;
    assert_eq!(token, Some(NonZeroU64::MAX));
    Ok(())
  }
}
