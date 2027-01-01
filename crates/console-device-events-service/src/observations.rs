//! One cancellable session subscription per service. The bus matches broadcasts
//! from the current name owner. Directed signals bypass match rules and are
//! never accepted as state. A name change invalidates every prior observation.
use std::{io, os::fd::OwnedFd};

use crate::{
  serving::Publisher,
  sources::{self, Worker},
};
use console_bus_freedesktop::connection::{BUS, Bus, ConnectionError, Effect, LocalBus};
use console_bus_freedesktop::messages::{Kind, Message, Value};
use console_bus_freedesktop::properties;
use console_core_effect_hosted::LiveClock;
use console_core_never::Never;
use console_device_events_client::bus::{
  APPLICATION, INBOX_CHANGED, INBOX_PATH, NAME, NOTIFICATIONS, OBJECT, PLAYER,
  PLAYER_APPLICATION, POSITION_CHANGED, Playback, REFRESH,
};
use console_operating_system::latch::Wakeups;
use console_program_contract::EventGroup;

#[derive(Clone, Copy)]
pub(super) enum Feed {
  Player,
  Inbox,
}

impl Feed {
  pub(super) fn hold<D: Wakeups>(
    self,
    clock: LiveClock,
    say: Publisher,
  ) -> impl Effect<Worker, io::Error, D> {
    let group = match self {
      Self::Player => EventGroup::Player,
      Self::Inbox => EventGroup::Notifications,
    };
    sources::bus(
      clock,
      group,
      say,
      move |stop| self.listen(stop),
      move |message| self.event(message),
    )
  }

  fn service(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Self::Player => (NAME, OBJECT),
      Self::Inbox => (NOTIFICATIONS, INBOX_PATH),
    })
  }

  fn listen(self, stop: &OwnedFd) -> Result<Bus, ConnectionError> {
    let mut bus = LocalBus::session_until(stop).run(&mut LocalBus)?;
    let Ok((name, path)) = self.service();
    Bus::subscribe(&format!(
      "type='signal',sender='{BUS}',interface='{BUS}',member='NameOwnerChanged',arg0='{name}'"
    ))
    .run(&mut bus)?;
    let signals: &[(&str, &str)] = match self {
      Self::Player => &[
        (properties::INTERFACE, properties::CHANGED),
        (PLAYER_APPLICATION, POSITION_CHANGED),
      ],
      Self::Inbox => &[(APPLICATION, INBOX_CHANGED)],
    };
    for (interface, member) in signals {
      Bus::subscribe(&format!(
        "type='signal',sender='{name}',path='{path}',interface='{interface}',member='{member}'"
      ))
      .run(&mut bus)?;
    }
    Ok(bus)
  }

  fn event(self, message: &Message) -> Result<Option<String>, Never> {
    let Ok((name, path)) = self.service();
    let (interface, member) = match (
      message.kind,
      &message.destination,
      message.interface.as_deref(),
      message.member.as_deref(),
    ) {
      (Kind::Signal, None, Some(interface), Some(member)) => (interface, member),
      _ => return Ok(None),
    };
    if (interface, member) == (BUS, "NameOwnerChanged") {
      return Ok(
        match (message.sender.as_deref(), message.values.as_slice()) {
          (Some(BUS), [Value::Word(owner), _, _]) if owner == name => Some(REFRESH.to_owned()),
          _ => None,
        },
      );
    }
    if message.path.as_deref() != Some(path) {
      return Ok(None);
    }
    let line = match (self, interface, member) {
      (Self::Inbox, APPLICATION, INBOX_CHANGED) => inbox(&message.values),
      (Self::Player, PLAYER_APPLICATION, POSITION_CHANGED) => Ok(POSITION_CHANGED.to_owned()),
      (Self::Player, properties::INTERFACE, properties::CHANGED) => playback(&message.values),
      _ => return Ok(None),
    };
    line.map(Some)
  }
}

fn inbox(values: &[Value]) -> Result<String, Never> {
  let Ok(summary) = console_device_events_client::bus::InboxSummary::from_values(values);
  match summary {
    Some(value) => value.encoded(),
    None => Ok(REFRESH.to_owned()),
  }
}

fn playback(values: &[Value]) -> Result<String, Never> {
  let changed = match values {
    [Value::Word(interface), changed, Value::List(invalidated)]
      if interface == PLAYER && invalidated.is_empty() =>
    {
      changed
    }
    _ => return Ok(REFRESH.to_owned()),
  };
  let Ok(track) = Playback::from_properties(changed);
  match track {
    Some(value) => value.encoded(),
    None => Ok(REFRESH.to_owned()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus_freedesktop::messages::{Signal, Truth};
  use console_device_events_client::bus::{self, InboxUpdate, PlayerUpdate, Sound};

  fn property(key: &str, shape: &str, value: Value) -> Result<Value, Never> {
    let Ok(payload) = Value::variant(shape, value);
    Ok(Value::Group(vec![Value::Word(key.to_owned()), payload]))
  }

  #[test]
  fn a_whole_mpris_change_reaches_the_client_in_one_frame() -> Result<(), &'static str> {
    let Ok(title) = property("xesam:title", "s", Value::Word("a\nb".to_owned()));
    let Ok(artist) = property(
      "xesam:artist",
      "as",
      Value::List(vec![Value::Word("artist".to_owned())]),
    );
    let Ok(length) = property("mpris:length", "x", Value::Signed64(7000));
    let Ok(metadata) = property(
      "Metadata",
      "a{sv}",
      Value::List(vec![title, artist, length]),
    );
    let Ok(status) = property("PlaybackStatus", "s", Value::Word("Paused".to_owned()));
    let Ok(signal) = Message::signal(&Signal {
      at: OBJECT,
      on: properties::INTERFACE,
      name: properties::CHANGED,
    });
    let Ok(mut signal) = signal.carrying(
      "sa{sv}as",
      vec![
        Value::Word(PLAYER.to_owned()),
        Value::List(vec![status, metadata]),
        Value::List(vec![]),
      ],
    );
    let Ok(line) = Feed::Player.event(&signal);
    let Some(line) = line else {
      return Err("no frame");
    };
    let Ok(PlayerUpdate::Playback(track)) = bus::player_update(&line) else {
      return Err("missing observation");
    };
    assert_eq!(track.sound, Sound::Paused);
    assert_eq!(track.artist, "artist");
    assert_eq!(track.title, "a\nb");
    assert_eq!(track.length_micros, 7000);
    signal.values.pop();
    assert_eq!(Feed::Player.event(&signal), Ok(Some(REFRESH.to_owned())));
    signal.destination = Some(":1.57".into());
    assert_eq!(Feed::Player.event(&signal), Ok(None));
    Ok(())
  }

  #[test]
  fn the_bell_rejects_unknown_versions_and_unrelated_traffic() {
    let Ok(signal) = Message::signal(&Signal {
      at: INBOX_PATH,
      on: APPLICATION,
      name: INBOX_CHANGED,
    });
    let Ok(mut signal) = signal.carrying(
      "uubb",
      vec![
        Value::Unsigned32(1),
        Value::Unsigned32(5),
        Value::Truth(Truth::Yes),
        Value::Truth(Truth::No),
      ],
    );
    let Ok(line) = Feed::Inbox.event(&signal);
    assert!(
      matches!(line.as_deref().map(bus::inbox_update), Some(Ok(InboxUpdate::Summary(value))) if value.waiting == 5 && value.critical && !value.quiet)
    );
    assert_eq!(Feed::Player.event(&signal), Ok(None));
    if let Some(version) = signal.values.first_mut() {
      *version = Value::Unsigned32(2);
    }
    assert_eq!(Feed::Inbox.event(&signal), Ok(Some(REFRESH.to_owned())));
    signal.kind = Kind::Call;
    assert_eq!(Feed::Inbox.event(&signal), Ok(None));
  }

  #[test]
  fn only_the_bus_can_report_a_replaced_provider() {
    let mut changed = Message {
      kind: Kind::Signal,
      sender: Some(BUS.into()),
      interface: Some(BUS.into()),
      member: Some("NameOwnerChanged".into()),
      values: vec![
        Value::Word(NAME.into()),
        Value::Word(":1.2".into()),
        Value::Word(":1.3".into()),
      ],
      ..Message::default()
    };
    assert_eq!(Feed::Player.event(&changed), Ok(Some(REFRESH.to_owned())));
    assert_eq!(Feed::Inbox.event(&changed), Ok(None));
    changed.sender = Some(":1.2".into());
    assert_eq!(Feed::Player.event(&changed), Ok(None));
  }
}
