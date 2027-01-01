use std::io;
use console_operating_system_waiting::clock::Instant;

use console_bus_freedesktop::connection::{BUS, BUS_PATH, Bus, Connector, Effect};
use console_bus_freedesktop::messages::{Kind, Message, Value, Whom};
use console_core_computer_concepts::Equality;
use console_core_state_machine::Never;
use console_core_time::{Duration, MonotonicClock, monotonic_time};
use console_notifications_client::requests;
use console_operating_system::run_shared;

const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";
const TIMEOUT: Duration = Duration::from_millis(500);

pub struct Hold {
  bus: Bus,
  owner: String,
}

#[derive(Default)]
pub struct Holds {
  notifications: Option<Hold>,
  screen: Option<Hold>,
}

pub enum Protection {
  Protected,
  Limited,
}

impl Holds {
  #[must_use = "this effect does nothing until it is run"]
  pub fn notifications<Session: Connector>(
    &mut self,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> impl Effect<(), io::Error, Session> {
    move |session: &mut Session| {
      acquire(
        &mut self.notifications,
        requests::NOTIFICATIONS,
        session,
        clock,
        |owner| {
          let Ok(request) = requests::hold_quiet(owner);

          Ok((request, ""))
        },
      )
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn screen<Session: Connector>(
    &mut self,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> impl Effect<(), io::Error, Session> {
    move |session: &mut Session| {
      acquire(&mut self.screen, SCREENSAVER, session, clock, inhibiting)
    }
  }

  pub fn release(&mut self) -> Result<(), Never> {
    *self = Self::default();

    Ok(())
  }

  pub fn protection(&self) -> Result<Protection, Never> {
    Ok(match (&self.notifications, &self.screen) {
      (Some(_notifications), Some(_screen)) => Protection::Protected,
      (None, _) | (_, None) => Protection::Limited,
    })
  }
}

fn inhibiting(owner: &str) -> Result<(Message, &'static str), Never> {
  let Ok(request) = Message::call(&Whom {
    to: owner,
    at: "/org/freedesktop/ScreenSaver",
    on: SCREENSAVER,
    calling: "Inhibit",
  });
  let Ok(app) = Value::word("Console");
  let Ok(reason) = Value::word("OBS is streaming");
  let Ok(request_2) = request.carrying("ss", vec![app, reason]);

  Ok((request_2, "u"))
}

fn acquire(
  held: &mut Option<Hold>,
  service: &str,
  session: &mut impl Connector,
  clock: &impl MonotonicClock<Instant = Instant>,
  request: impl FnOnce(&str) -> Result<(Message, &'static str), Never>,
) -> io::Result<()> {
  let (mut bus, previous) = connection(held.take(), session)?;
  let owner = owner(&mut bus, service, clock)?;

  match Equality::from(previous.as_deref() == Some(&owner)) {
    Equality::Unequal => {
      let Ok((message, shape)) = request(&owner);
      request_hold(&mut bus, &message, shape, clock)?;
    }
    Equality::Equal => {}
  }

  *held = Some(Hold { bus, owner });
  Ok(())
}

fn request_hold(
  bus: &mut Bus,
  message: &Message,
  shape: &str,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> io::Result<()> {
  let reply = call(bus, message, clock)?;
  (reply.shape == shape)
    .then_some(())
    .ok_or_else(|| io::Error::other("invalid reply to the hold request"))
}

fn connection(
  previous: Option<Hold>,
  session: &mut impl Connector,
) -> io::Result<(Bus, Option<String>)> {
  Ok(match previous {
    Some(Hold { bus, owner }) => (bus, Some(owner)),
    None => {
      let bus = Bus::session().run(session).map_err(io::Error::other)?;

      (bus, None)
    }
  })
}

fn owner(
  bus: &mut Bus,
  service: &str,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> io::Result<String> {
  let Ok(request) = Message::call(&Whom {
    to: BUS,
    at: BUS_PATH,
    on: BUS,
    calling: "GetNameOwner",
  });
  let Ok(service_2) = Value::word(service);
  let Ok(request_2) = request.carrying("s", vec![service_2]);
  let reply = call(bus, &request_2, clock)?;

  match reply.values.as_slice() {
    [Value::Word(owner)] => match PrefixMatch::from(owner.starts_with(':')) {
      PrefixMatch::Found => Ok(owner.clone()),
      PrefixMatch::NotFound => Err(io::Error::other("invalid reply to GetNameOwner")),
    },
    _ => Err(io::Error::other("invalid reply to GetNameOwner")),
  }
}

fn call(
  bus: &mut Bus,
  request: &Message,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> io::Result<Message> {
  let Ok(now) = run_shared(monotonic_time(), clock);
  let deadline = now
    .checked_add(TIMEOUT)
    .ok_or_else(|| io::Error::other("D-Bus deadline exceeds the clock range"))?;
  let reply = Bus::call_before(request, deadline)
    .run(bus)
    .map_err(io::Error::other)?;

  call_with_reply(reply)
}

fn call_with_reply(reply: Message) -> io::Result<Message> {
  match reply.kind {
    Kind::Answer => Ok(reply),
    Kind::Call | Kind::ErrorReply | Kind::Signal => Err(io::Error::other(match reply.fault {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => "unexpected D-Bus reply".to_owned(),
    })),
  }
}

enum PrefixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for PrefixMatch {
  fn from(prefix_matches: bool) -> Self {
    match prefix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}
