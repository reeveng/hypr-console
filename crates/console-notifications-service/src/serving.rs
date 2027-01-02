//! Being the thing that answers `org.freedesktop.Notifications`.
//!
//! mako held this name for a year and drew the card, and it was the last
//! surface on the machine drawn in someone else's colors: a second
//! stylesheet, written out of the palette by `just theme` and read only when a
//! daemon started, for a card nothing here could decide anything about. What
//! the rest of this crate already was is the other three quarters of a
//! notification daemon -- `saying` is what raises one, `reading` and `rows` are
//! what keeps and draws it afterwards -- so what was missing was the middle:
//! hearing the call, giving it a number, holding it until it goes, and saying
//! when it went.
//!
//! That is what is here, and none of it touches a socket or a screen. A
//! message goes in and what to answer, what to say afterwards and whether the
//! screen changed come out, so every rule below -- which notification replaces
//! which, how long a fault stays, what a number means when it is handed back
//! -- can be asked in a test with no bus anywhere. `console-notify` is the
//! program that carries the answers out; `console-bus-freedesktop` is the wire under it.
//!
//! **A number is never handed out twice and never handed out as zero.** Zero
//! is what the specification uses to mean *this is not a replacement*, so a
//! server that ever answered zero would be handing a caller an id that means
//! `no id` -- and the caller's next notification would silently land beside
//! the one it meant to replace rather than over it. The count starts at one
//! and only goes up.
//!
//! **What replaces what is the caller's decision and is checked all the same.**
//! A rocker held down raises a card many times a second and every one of them
//! names the id it replaces, which is what makes it one card rather than
//! twenty. An id that names nothing waiting is not a fault and is not silently
//! dropped either: it is raised as a new one, because a card that arrived while
//! the last one was going out is still a card someone asked for.
//!
//! **Five seconds, or until it is seen.** A caller that says nothing about how
//! long is answered with five seconds, which is long enough to read a sentence
//! at arm's length; a caller that asks for none at all gets none. Everything
//! `console-say` raises is critical and critical stays, because the whole point
//! of it is that a thing which broke while no one was looking is still there
//! when someone looks.
//!
//! **Quiet is not deaf.** The mode holds the card back and changes nothing
//! else: what was sent is still held, the bell still counts it and still turns
//! coral for a fault. A handheld is held in front of a game as often as it is
//! worked on, and the thing worth stopping is the interruption rather than the
//! news.
//!
//! **Where the file goes can be value, for the reason the strip's can.** A check
//! brings a desktop up in a session of its own, and a daemon inside it writing
//! into this laptop's own runtime directory would take away the reading the
//! machine it is running on already had. `CONSOLE_NOTIFICATIONS_PATH` is how a stage
//! points it somewhere else; the device is never told, and the default is the
//! one place the panel and the bell look.

mod countdown;
pub mod delivery;
pub mod posted;

use console_bus_freedesktop::connection::{BUS, BUS_PATH};
use console_bus_freedesktop::messages::{Kind, Message, Signal, Truth, ValidationError, Value};
use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_atomic_writes::filesystem::{FileSystem, create_folders};
use console_operating_system_atomic_writes::{Unwritten, Writer, whole};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_device_locations::Locations;
use console_operating_system::notification::History;

use std::collections::BTreeSet;

use crate::activation::{DesktopId, Origin};
use console_notifications_client::reading::{
  DoNotDisturb, Inbox, Notification, Urgency, Waiting,
};
use console_notifications_client::saying::{Effect, Expiry};

pub use console_notifications_client::requests::NOTIFICATIONS;
use console_notifications_client::requests::{
  APPLICATION, AT, CLEAR_ALL, CLOSE_NOTIFICATION, GET_SUMMARY, HOLD_QUIET, INBOX_CHANGED,
  INBOX_VERSION, OPEN_NOTIFICATION, QUIET_OFF, QUIET_ON, QUIETEN, inbox_path,
};

const PEER: &str = "org.freedesktop.DBus.Peer";

const LOOKING: &str = "org.freedesktop.DBus.Introspectable";

const NAME_OWNER_CHANGED: &str = "NameOwnerChanged";

pub const QUIET_OWNER_LOST: &str = "type='signal',sender='org.freedesktop.DBus',\
interface='org.freedesktop.DBus',member='NameOwnerChanged',path='/org/freedesktop/DBus',arg2=''";

const A_WHILE: u32 = 5000;

pub const EARLIER: u32 = 20;

const URGENCY: &str = "urgency";

const VALUE: &str = "value";
const TRANSIENT: &str = "transient";
const DESKTOP_ENTRY: &str = "desktop-entry";
const DEFAULT_ACTION: &str = "default";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Why {
  RanOut,
  #[default]
  Dismissed,
  Request,
}

impl Why {
  fn code(self) -> Result<u32, Never> {
    Ok(match self {
      Why::RanOut => 1,
      Why::Dismissed => 2,
      Why::Request => 3,
    })
  }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Modified {
  Yes,
  #[default]
  No,
}

impl From<bool> for Modified {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Closed {
  Yes,
  #[default]
  No,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
  pub application: String,
  pub replacing: u32,
  pub summary: String,
  pub body: String,
  pub urgency: Urgency,
  pub expiry: Expiry,
  pub history: History,
  pub value: Option<i64>,
  pub actions: Vec<Action>,
  pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
  pub key: String,
  pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveNotification {
  countdown: countdown::Countdown,
  pub notification: Notification,
  pub expiry: Expiry,
  pub history: History,
  pub value: Option<i64>,
  pub raised: u64,
  pub actions: Vec<Action>,
  origin: Origin,
}

impl ActiveNotification {
  fn inbox_entry(&self) -> Result<Notification, Never> {
    Ok(Notification {
      raised: Some(self.raised),
      ..self.notification.clone()
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
  pub id: u32,
  pub raised: u64,
  pub choice: Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
  Open,
  Invoke(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Armed {
  pub id: u32,
  pub raised: u64,
  pub expiry: Expiry,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Holding {
  #[doc = "IDs increase on append. Replacements never move a notice."]
  waiting: Vec<ActiveNotification>,
  earlier: Vec<ArchivedNotification>,
  pub do_not_disturb: DoNotDisturb,
  quiet_holders: BTreeSet<String>,
  counted: u32,
  raises: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ArchivedNotification {
  notification: Notification,
  origin: Option<Origin>,
}

impl ArchivedNotification {
  fn archive(held: ActiveNotification, why: Why) -> Result<Self, Never> {
    let mut notification = held.notification;
    notification.raised = Some(held.raised);
    let mut entry = Self {
      notification,
      origin: Some(held.origin),
    };

    match why {
      Why::RanOut => {}
      Why::Dismissed | Why::Request => {
        let Ok(_changed) = entry.withdraw();
      }
    }

    Ok(entry)
  }

  #[doc = "Ordinary window focus remains repeatable. An action never falls back to a window match."]
  fn withdraw(&mut self) -> Result<Modified, Never> {
    Ok(match &self.origin {
      Some(Origin {
        action: Some(_), ..
      }) => {
        self.origin = None;
        self.notification.raised = None;
        Modified::Yes
      }
      Some(_) | None => Modified::No,
    })
  }

  fn open(&mut self, turn: &mut Turn) -> Result<(), Never> {
    turn.open = self.origin.clone();
    let Ok(changed) = self.withdraw();
    turn.changed = changed;
    Ok(())
  }
}

impl Holding {
  pub fn waiting(&self) -> Result<&[ActiveNotification], Never> {
    Ok(&self.waiting)
  }

  fn replacement(
    waiting: &mut [ActiveNotification],
    id: u32,
  ) -> Result<Option<&mut ActiveNotification>, Never> {
    match id {
      0 => Ok(None),
      _ => Ok(
        waiting
          .get_mut(waiting.partition_point(|held| held.notification.id < id))
          .reject(|held| held.notification.id != id),
      ),
    }
  }

  pub fn raised(&mut self, asked: &Request) -> Result<Armed, Never> {
    let Ok(replaced) = Self::replacement(&mut self.waiting, asked.replacing);
    let id = match replaced.as_deref() {
      Some(held) => held.notification.id,
      None => {
        let counted = self.counted.within_limits_add(1);

        self.counted = counted;

        counted
      }
    };

    let raises = self.raises.within_limits_add(1);

    self.raises = raises;

    let Ok(countdown) = countdown::Countdown::for_expiry(asked.expiry);
    let held = ActiveNotification {
      countdown,
      notification: Notification {
        id,
        raised: None,
        application: asked.application.clone(),
        summary: asked.summary.clone(),
        body: asked.body.clone(),
        urgency: asked.urgency,
      },
      expiry: asked.expiry,
      history: asked.history,
      value: asked.value,
      raised: raises,
      actions: asked.actions.clone(),
      origin: asked.origin.clone(),
    };

    match replaced {
      Some(room) => *room = held,
      None => self.waiting.push(held),
    }

    Ok(Armed {
      id,
      raised: raises,
      expiry: asked.expiry,
    })
  }

  pub fn ran_out(&mut self, armed: &Armed) -> Result<Closed, Never> {
    let Ok(standing) = self.current(armed.id, armed.raised);

    match standing {
      Some(held) => self.archive(held.notification.id, Why::RanOut),
      None => Ok(Closed::No),
    }
  }

  pub fn current(&self, id: u32, raised: u64) -> Result<Option<&ActiveNotification>, Never> {
    Ok(
      self
        .waiting
        .get(
          self
            .waiting
            .partition_point(|held| held.notification.id < id)..,
        )
        .into_iter()
        .flatten()
        .take_while(|held| held.notification.id == id)
        .find(|held| held.raised == raised),
    )
  }

  pub fn activated(&mut self, target: Target) -> Result<Turn, Never> {
    let Ok(prepared) = self.prepare_activation(&target);

    match prepared {
      None => Ok(Turn::default()),
      Some(prepared_2) => self.finish_activation(target.id, prepared_2),
    }
  }

  fn prepare_activation(&self, target: &Target) -> Result<Option<PreparedActivation>, Never> {
    let Ok(held) = self.current(target.id, target.raised);

    let notice = match held {
      Some(held_2) => held_2,
      None => return Ok(None),
    };
    Self::prepare_notice(notice, target)
  }

  fn prepare_notice(
    notice: &ActiveNotification,
    target: &Target,
  ) -> Result<Option<PreparedActivation>, Never> {
    let Ok(selected) = chosen_action(notice, target.choice);

    match selected {
      Selected::Missing => Ok(None),
      Selected::Action(action) => {
        let Ok(signal) = action_signal(target.id, &action.key);
        let open = match (action.key.as_str(), notice.origin.reveal) {
          (DEFAULT_ACTION, crate::activation::Reveal::OnDefaultAction) => {
            Some(notice.origin.clone())
          }
          (
            _,
            crate::activation::Reveal::HandledByApplication
            | crate::activation::Reveal::OnDefaultAction,
          ) => None,
        };

        Ok(Some(PreparedActivation {
          signals: vec![signal],
          open,
        }))
      }
      Selected::OpenOrigin => Ok(Some(PreparedActivation {
        signals: Vec::new(),
        open: Some(notice.origin.clone()),
      })),
    }
  }

  fn finish_activation(
    &mut self,
    id: u32,
    mut prepared: PreparedActivation,
  ) -> Result<Turn, Never> {
    let Ok(_closed) = self.archive(id, Why::Dismissed);
    let Ok(closed) = closed_signals(&[id], Why::Dismissed);
    prepared.signals.extend(closed);

    Ok(Turn {
      signals: prepared.signals,
      open: prepared.open,
      changed: Modified::Yes,
      ..Turn::default()
    })
  }

  fn open_from_inbox(&mut self, target: Target) -> Result<Turn, Never> {
    let Ok(mut turn) = self.activated(target);

    match turn.changed {
      Modified::Yes => {}
      Modified::No => {
        let archived = self.earlier.iter_mut().find(|held| {
          (held.notification.id, held.notification.raised) == (target.id, Some(target.raised))
        });

        match archived {
          Some(entry) => {
            let Ok(()) = entry.open(&mut turn);
          }
          None => {}
        }
      }
    }

    Ok(turn)
  }

  pub fn closed(&mut self, id: u32) -> Result<Closed, Never> {
    self.close_request(id).map(|(closed, _changed)| closed)
  }

  fn close_request(&mut self, id: u32) -> Result<(Closed, Modified), Never> {
    let Ok(closed) = self.archive(id, Why::Request);

    match closed {
      Closed::Yes => return Ok((Closed::Yes, Modified::Yes)),
      Closed::No => {}
    }

    let archived = self
      .earlier
      .iter_mut()
      .find(|entry| entry.notification.id == id);
    let Ok(changed) = match archived {
      Some(entry) => entry.withdraw(),
      None => Ok(Modified::No),
    };
    Ok((Closed::No, changed))
  }

  fn archive(&mut self, id: u32, why: Why) -> Result<Closed, Never> {
    let held = match self
      .waiting
      .extract_if(
        self
          .waiting
          .partition_point(|held| held.notification.id < id)
          ..self
            .waiting
            .partition_point(|held| held.notification.id <= id),
        |_| true,
      )
      .next()
    {
      Some(held) => held,
      None => return Ok(Closed::No),
    };

    match held.history {
      History::Retain => {
        let Ok(entry) = ArchivedNotification::archive(held, why);
        self.earlier.insert(0, entry);
        let Ok(earlier) = console_core_number_conversion::index(EARLIER);
        self.earlier.truncate(earlier);
      }
      History::Transient => {}
    }

    Ok(Closed::Yes)
  }

  #[doc = "Send close signals oldest first and list history newest first."]
  pub fn cleared(&mut self) -> Result<Vec<u32>, Never> {
    let waiting = std::mem::take(&mut self.waiting);
    let every = waiting.iter().map(|held| held.notification.id).collect();
    let Ok(limit) = console_core_number_conversion::index(EARLIER);

    for entry in &mut self.earlier {
      let Ok(_changed) = entry.withdraw();
    }

    self.earlier = waiting
      .into_iter()
      .rev()
      .reject(|held| held.history != History::Retain)
      .map(|held| {
        let Ok(entry) = ArchivedNotification::archive(held, Why::Dismissed);
        entry
      })
      .chain(std::mem::take(&mut self.earlier))
      .take(limit)
      .collect();

    Ok(every)
  }

  pub fn toggled_do_not_disturb(&mut self) -> Result<DoNotDisturb, Never> {
    self.do_not_disturb = match self.do_not_disturb {
      DoNotDisturb::Off => DoNotDisturb::On,
      DoNotDisturb::On => DoNotDisturb::Off,
    };

    Ok(self.do_not_disturb)
  }

  pub fn set_do_not_disturb(&mut self, quiet: DoNotDisturb) -> Result<DoNotDisturb, Never> {
    self.do_not_disturb = quiet;

    Ok(self.do_not_disturb)
  }

  pub fn visible(&self) -> Result<Vec<&ActiveNotification>, Never> {
    let Ok(notices) = self.newest_first();
    Ok(notices.collect())
  }

  pub fn newest_first(&self) -> Result<impl Iterator<Item = &ActiveNotification>, Never> {
    let Ok(held) = self.held_quiet();
    let Ok(quiet) = self.do_not_disturb.with_hold(held);

    let shown: &[ActiveNotification] = match quiet {
      DoNotDisturb::On => &[],
      DoNotDisturb::Off => self.waiting.as_slice(),
    };

    Ok(shown.iter().rev())
  }

  fn retained(&self) -> Result<impl Iterator<Item = &ActiveNotification>, Never> {
    Ok(
      self
        .waiting
        .iter()
        .reject(|held| held.history != History::Retain),
    )
  }

  fn summary(&self) -> Result<Waiting, Never> {
    let Ok(notices) = self.retained();
    let Ok(held) = self.held_quiet();
    let Ok(quiet) = self.do_not_disturb.with_hold(held);
    Waiting::of(notices.map(|notice| &notice.notification), quiet)
  }

  fn held_quiet(&self) -> Result<DoNotDisturb, Never> {
    Ok(DoNotDisturb::from(!self.quiet_holders.is_empty()))
  }
}

#[derive(Debug, Default)]
pub struct Turn {
  pub say: Option<Message>,
  pub signals: Vec<Message>,
  pub changed: Modified,
  pub arm: Option<Armed>,
  pub open: Option<Origin>,
}

struct PreparedActivation {
  signals: Vec<Message>,
  open: Option<Origin>,
}

enum Selected<'a> {
  Action(&'a Action),
  OpenOrigin,
  Missing,
}

fn chosen_action(held: &ActiveNotification, choice: Choice) -> Result<Selected<'_>, Never> {
  match choice {
    Choice::Open => {
      match held
        .actions
        .iter()
        .find(|action| action.key == DEFAULT_ACTION)
      {
        Some(action) => Ok(Selected::Action(action)),
        None => Ok(Selected::OpenOrigin),
      }
    }
    Choice::Invoke(ordinal) => invoked_action(&held.actions, ordinal),
  }
}

fn invoked_action(actions: &[Action], ordinal: u32) -> Result<Selected<'_>, Never> {
  let Ok(index) = console_core_number_conversion::index(ordinal);

  match actions.get(index) {
    Some(action) => Ok(Selected::Action(action)),
    None => Ok(Selected::Missing),
  }
}

pub fn handle_message(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  match message.kind {
    Kind::Signal => quiet_owner_lost(holding, message),
    Kind::Call => call_message(holding, message),
    Kind::Answer | Kind::ErrorReply => Ok(Turn::default()),
  }
}

fn call_message(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  match (message.interface.as_deref(), message.member.as_deref()) {
    (Some(NOTIFICATIONS), Some(member)) => notification_method(holding, message, member),
    (Some(APPLICATION), Some(member)) => application_method(holding, message, member),
    (Some(PEER), Some("Ping")) => answered(message),
    (Some(LOOKING), Some("Introspect")) | (None, Some("Introspect")) => introspected(message),
    (Some(_), _) | (None, _) => refused(message, "this desktop answers notifications only"),
  }
}

fn application_method(
  holding: &mut Holding,
  message: &Message,
  member: &str,
) -> Result<Turn, Never> {
  match member {
    GET_SUMMARY => {
      let Ok(summary) = holding.summary();
      let Ok(answer) = message.answering();
      let Ok(reply) = with_summary(answer, summary);
      Ok(Turn {
        say: Some(reply),
        ..Turn::default()
      })
    }
    HOLD_QUIET => hold_for_caller(holding, message),
    OPEN_NOTIFICATION => opening(holding, message),
    other => notification_method(holding, message, other),
  }
}

fn notification_method(
  holding: &mut Holding,
  message: &Message,
  member: &str,
) -> Result<Turn, Never> {
  match member {
    "Notify" => notifying(holding, message, None),
    CLOSE_NOTIFICATION => closing(holding, message),
    "GetCapabilities" => capabilities(message),
    "GetServerInformation" => server_information(message),
    other => quiet_or_clear(holding, message, other),
  }
}

fn quiet_or_clear(holding: &mut Holding, message: &Message, member: &str) -> Result<Turn, Never> {
  match member {
    CLEAR_ALL => cleared_answer(holding, message),
    QUIETEN => quiet_answer(holding, message, None),
    QUIET_ON => quiet_answer(holding, message, Some(DoNotDisturb::On)),
    QUIET_OFF => quiet_answer(holding, message, Some(DoNotDisturb::Off)),
    _other => refused(message, "nothing here answers to that"),
  }
}

fn answered(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();

  Ok(Turn {
    say: Some(answer),
    ..Turn::default()
  })
}

fn introspected(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();
  let Ok(looked) = looked_at();
  let Ok(value) = Value::word(&looked);
  let Ok(answer_2) = answer.carrying("s", vec![value]);

  Ok(Turn {
    say: Some(answer_2),
    ..Turn::default()
  })
}

fn capabilities(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();
  let Ok(body) = Value::word("body");
  let Ok(persistence) = Value::word("persistence");
  let Ok(actions) = Value::word("actions");
  let Ok(answer_3) = answer.carrying("as", vec![Value::List(vec![body, persistence, actions])]);

  Ok(Turn {
    say: Some(answer_3),
    ..Turn::default()
  })
}

fn server_information(message: &Message) -> Result<Turn, Never> {
  let Ok(answer) = message.answering();
  let mut values: Vec<Value> = Vec::new();

  for word in ["console", "console", env!("CARGO_PKG_VERSION"), "1.2"] {
    let Ok(word_2) = Value::word(word);

    values.push(word_2);
  }

  let Ok(answer_4) = answer.carrying("ssss", values);

  Ok(Turn {
    say: Some(answer_4),
    ..Turn::default()
  })
}

fn cleared_answer(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  let Ok(every) = holding.cleared();
  let Ok(answer) = message.answering();
  let Ok(closed) = closed_signals(&every, Why::Dismissed);

  Ok(Turn {
    say: Some(answer),
    signals: closed,
    changed: Modified::Yes,
    ..Turn::default()
  })
}

fn refused(message: &Message, words: &str) -> Result<Turn, Never> {
  let Ok(complaint) = message.complaining(ValidationError::UnknownMethod, words);

  Ok(Turn {
    say: Some(complaint),
    ..Turn::default()
  })
}

fn quiet_answer(
  holding: &mut Holding,
  message: &Message,
  set: Option<DoNotDisturb>,
) -> Result<Turn, Never> {
  let Ok(quiet) = match set {
    Some(quiet) => holding.set_do_not_disturb(quiet),
    None => holding.toggled_do_not_disturb(),
  };
  let Ok(word) = quiet.said();
  let Ok(value) = Value::word(word);
  let Ok(answer) = message.answering();
  let Ok(answer_5) = answer.carrying("s", vec![value]);

  Ok(Turn {
    say: Some(answer_5),
    changed: Modified::Yes,
    ..Turn::default()
  })
}

fn hold_for_caller(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  let owner = message
    .sender
    .as_deref()
    .reject(|name| !name.starts_with(':'));
  let owner_name = match (owner, message.values.as_slice()) {
    (Some(name), []) => name,
    _invalid => {
      let Ok(complaint) = message.complaining(
        ValidationError::InvalidArgs,
        "a quiet hold takes no arguments and belongs to the calling connection",
      );
      return Ok(Turn {
        say: Some(complaint),
        ..Turn::default()
      });
    }
  };
  let changed = Modified::from(holding.quiet_holders.insert(owner_name.to_owned()));
  let Ok(answer) = message.answering();
  Ok(Turn {
    say: Some(answer),
    changed,
    ..Turn::default()
  })
}

fn quiet_owner_lost(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  let changed = match (
    message.sender.as_deref(),
    message.path.as_deref(),
    message.interface.as_deref(),
    message.member.as_deref(),
    message.values.as_slice(),
  ) {
    (
      Some(BUS),
      Some(BUS_PATH),
      Some(BUS),
      Some(NAME_OWNER_CHANGED),
      [Value::Word(name), Value::Word(old), Value::Word(new)],
    ) => match (new.as_str(), name.cmp(old)) {
      ("", std::cmp::Ordering::Equal) => Modified::from(holding.quiet_holders.remove(name)),
      (_, _) => Modified::No,
    },
    _unrelated => Modified::No,
  };

  Ok(Turn {
    changed,
    ..Turn::default()
  })
}

fn notifying(
  holding: &mut Holding,
  message: &Message,
  action: Option<console_notifications_client::activation::Action>,
) -> Result<Turn, Never> {
  let Ok(reading) = parse_request(&message.values);

  let mut asked = match reading {
    Some(asked) => asked,
    None => {
      let Ok(complaint) = message.complaining(
        ValidationError::InvalidArgs,
        "a notification is susssasa{sv}i and this was not",
      );

      return Ok(Turn {
        say: Some(complaint),
        ..Turn::default()
      });
    }
  };

  asked.origin.action = action;
  let Ok(()) = asked.origin.record_sender(message.sender.as_deref());

  let Ok(armed) = holding.raised(&asked);
  let Ok(answer) = message.answering();
  let Ok(answer_2) = answer.carrying("u", vec![Value::Unsigned32(armed.id)]);

  Ok(Turn {
    say: Some(answer_2),
    changed: Modified::Yes,
    arm: Some(armed),
    ..Turn::default()
  })
}

fn opening(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  let (id, raised) = match message.values.as_slice() {
    [Value::Unsigned32(id), Value::Unsigned64(raised)] => (*id, *raised),
    _invalid => {
      let Ok(complaint) = message.complaining(
        ValidationError::InvalidArgs,
        "opening a notification takes its id and raise number",
      );
      return Ok(Turn {
        say: Some(complaint),
        ..Turn::default()
      });
    }
  };
  let Ok(mut turn) = holding.open_from_inbox(Target {
    id,
    raised,
    choice: Choice::Open,
  });
  let Ok(answer) = message.answering();
  turn.say = Some(answer);

  Ok(turn)
}

fn closing(holding: &mut Holding, message: &Message) -> Result<Turn, Never> {
  let Ok(id) = closing_id(message);
  let Ok((closed, changed)) = holding.close_request(id);
  let Ok(answer) = message.answering();
  let Ok(signals) = match closed {
    Closed::Yes => closed_signals(&[id], Why::Request),
    Closed::No => Ok(Vec::new()),
  };

  Ok(Turn {
    say: Some(answer),
    signals,
    changed,
    ..Turn::default()
  })
}

fn closing_id(message: &Message) -> Result<u32, Never> {
  let counted = match message.values.first() {
    Some(value) => {
      let Ok(counted) = value.counted();

      counted
    }
    None => None,
  };
  let Ok(id) = counted_id(counted);

  Ok(id)
}

fn counted_id(counted: Option<i64>) -> Result<u32, Never> {
  Ok(match counted {
    Some(id) => match u32::try_from(id) {
      Ok(id_2) => id_2,
      Err(_too_big) => 0,
    },
    None => 0,
  })
}

pub fn closed_signals(every: &[u32], why: Why) -> Result<Vec<Message>, Never> {
  let mut value: Vec<Message> = Vec::new();

  for id in every {
    let Ok(signal) = Message::signal(&Signal {
      at: AT,
      on: NOTIFICATIONS,
      name: "NotificationClosed",
    });
    let Ok(code) = why.code();
    let Ok(signal_2) =
      signal.carrying("uu", vec![Value::Unsigned32(*id), Value::Unsigned32(code)]);

    value.push(signal_2);
  }

  Ok(value)
}

fn action_signal(id: u32, key: &str) -> Result<Message, Never> {
  let Ok(signal) = Message::signal(&Signal {
    at: AT,
    on: NOTIFICATIONS,
    name: "ActionInvoked",
  });
  let Ok(word) = Value::word(key);
  signal.carrying("us", vec![Value::Unsigned32(id), word])
}

fn actions(value: Option<&Value>) -> Result<Vec<Action>, Never> {
  let listed = match value {
    Some(present) => {
      let Ok(items) = present.listed();
      items
    }
    None => None,
  };

  Ok(
    listed
      .into_iter()
      .flat_map(|values| values.chunks_exact(2))
      .flat_map(|pair| match pair {
        [Value::Word(key), Value::Word(label)] => (!key.is_empty()).then(|| Action {
          key: key.clone(),
          label: label.clone(),
        }),
        _ => None,
      })
      .take(3)
      .collect(),
  )
}

pub fn parse_request(values: &[Value]) -> Result<Option<Request>, Never> {
  let Ok(application) = text_of(values.first());
  let Ok(summary) = text_of(values.get(3));
  let Ok(body) = text_of(values.get(4));

  match values.len() {
    0..=7 => return Ok(None),
    8.. => {}
  }

  let hints = values.get(6);
  let Ok(saying) = find_hint(hints, URGENCY);
  let Ok(valued) = find_hint(hints, VALUE);
  let Ok(transient) = find_hint(hints, TRANSIENT);
  let Ok(desktop_entry) = find_hint(hints, DESKTOP_ENTRY);
  let Ok(desktop_id) = text_of(desktop_entry);
  let Ok(mut origin) = Origin::from_notification(&application, DesktopId(&desktop_id));
  let Ok(reveal) = find_hint(hints, "x-console-reveal");

  let checked_value = numbered(reveal)?;
  origin.reveal = match checked_value {
    Some(1) => crate::activation::Reveal::OnDefaultAction,
    Some(_) | None => crate::activation::Reveal::HandledByApplication,
  };

  let Ok(numbered_hint) = numbered(transient);
  let Ok(history) = remembered(transient, numbered_hint);
  let Ok(urgency) = urgently(saying);
  let Ok(value) = numbered(valued);
  let Ok(asking) = numbered(values.get(7));
  let Ok(expiry) = lasting(asking, urgency);
  let Ok(replacing) = counted(values.get(1));
  let Ok(actions) = actions(values.get(5));

  Ok(Some(Request {
    application,
    replacing,
    summary,
    body,
    urgency,
    expiry,
    history,
    value,
    actions,
    origin,
  }))
}

fn remembered(transient: Option<&Value>, numbered_hint: Option<i64>) -> Result<History, Never> {
  Ok(match (transient, numbered_hint) {
    (Some(Value::Truth(Truth::Yes)), _) | (_, Some(1)) => History::Transient,
    _ => History::Retain,
  })
}

fn urgently(value: Option<&Value>) -> Result<Urgency, Never> {
  let Ok(counted) = numbered(value);

  Ok(match counted {
    Some(0) => Urgency::Low,
    Some(2) => Urgency::Critical,
    Some(_) | None => Urgency::Normal,
  })
}

fn numbered(value: Option<&Value>) -> Result<Option<i64>, Never> {
  match value {
    Some(value_2) => value_2.counted(),
    None => Ok(None),
  }
}

fn counted(value: Option<&Value>) -> Result<u32, Never> {
  let Ok(counted) = numbered(value);

  Ok(match counted {
    Some(counted_2) => match u32::try_from(counted_2) {
      Ok(counted_3) => counted_3,
      Err(_too_big) => 0,
    },
    None => 0,
  })
}

fn text_of(value: Option<&Value>) -> Result<String, Never> {
  let saying = match value {
    Some(value_2) => {
      let Ok(saying) = value_2.text();

      saying
    }
    None => None,
  };

  Ok(match saying {
    Some(saying_2) => saying_2.to_string(),
    None => String::new(),
  })
}

fn lasting(asking: Option<i64>, urgency: Urgency) -> Result<Expiry, Never> {
  Ok(match asking {
    Some(0) => Expiry::Stays,
    Some(asking_2) => {
      let Ok(expiry) = asked_length(asking_2, urgency);

      expiry
    }
    None => {
      let Ok(expiry) = default_length(urgency);

      expiry
    }
  })
}

fn asked_length(asking: i64, urgency: Urgency) -> Result<Expiry, Never> {
  match u32::try_from(asking) {
    Ok(asking_2) => Ok(Expiry::Milliseconds(asking_2)),
    Err(_it_is_not_a_length_of_time) => default_length(urgency),
  }
}

fn default_length(urgency: Urgency) -> Result<Expiry, Never> {
  Ok(match urgency {
    Urgency::Critical => Expiry::Stays,
    Urgency::Low | Urgency::Normal => Expiry::Milliseconds(A_WHILE),
  })
}

fn find_hint<'a>(hints: Option<&'a Value>, wanted: &str) -> Result<Option<&'a Value>, Never> {
  let listed = match hints {
    Some(hints_2) => {
      let Ok(listed) = hints_2.listed();

      listed
    }
    None => None,
  };

  let held = match listed {
    Some(held) => held,
    None => return Ok(None),
  };

  let value = held.iter().find_map(|hint| {
    let Ok(found) = hint_value(hint, wanted);

    found
  });

  Ok(value)
}

fn hint_value<'a>(hint: &'a Value, wanted: &str) -> Result<Option<&'a Value>, Never> {
  let Ok(pair) = hint.pair();

  let (name, value) = match pair {
    Some((name, value)) => (name, value),
    None => return Ok(None),
  };
  let Ok(text) = name.text();

  Ok((text == Some(wanted)).then_some(value))
}

fn looked_at() -> Result<String, Never> {
  Ok(format!(
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" \
\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">
<node>
  <interface name=\"{NOTIFICATIONS}\">
    <method name=\"Notify\">
      <arg type=\"s\" name=\"app_name\" direction=\"in\"/>
      <arg type=\"u\" name=\"replaces_id\" direction=\"in\"/>
      <arg type=\"s\" name=\"app_icon\" direction=\"in\"/>
      <arg type=\"s\" name=\"summary\" direction=\"in\"/>
      <arg type=\"s\" name=\"body\" direction=\"in\"/>
      <arg type=\"as\" name=\"actions\" direction=\"in\"/>
      <arg type=\"a{{sv}}\" name=\"hints\" direction=\"in\"/>
      <arg type=\"i\" name=\"expire_timeout\" direction=\"in\"/>
      <arg type=\"u\" name=\"id\" direction=\"out\"/>
    </method>
    <method name=\"CloseNotification\">
      <arg type=\"u\" name=\"id\" direction=\"in\"/>
    </method>
    <method name=\"GetCapabilities\">
      <arg type=\"as\" name=\"capabilities\" direction=\"out\"/>
    </method>
    <method name=\"GetServerInformation\">
      <arg type=\"s\" name=\"name\" direction=\"out\"/>
      <arg type=\"s\" name=\"vendor\" direction=\"out\"/>
      <arg type=\"s\" name=\"version\" direction=\"out\"/>
      <arg type=\"s\" name=\"spec_version\" direction=\"out\"/>
    </method>
    <signal name=\"NotificationClosed\">
      <arg type=\"u\" name=\"id\"/>
      <arg type=\"u\" name=\"reason\"/>
    </signal>
    <signal name=\"ActionInvoked\">
      <arg type=\"u\" name=\"id\"/>
      <arg type=\"s\" name=\"action_key\"/>
    </signal>
  </interface>
  <interface name=\"{APPLICATION}\">
    <method name=\"{GET_SUMMARY}\">
      <arg type=\"u\" name=\"version\" direction=\"out\"/>
      <arg type=\"u\" name=\"waiting\" direction=\"out\"/>
      <arg type=\"b\" name=\"critical\" direction=\"out\"/>
      <arg type=\"b\" name=\"quiet\" direction=\"out\"/>
    </method>
    <signal name=\"{INBOX_CHANGED}\">
      <arg type=\"u\" name=\"version\"/>
      <arg type=\"u\" name=\"waiting\"/>
      <arg type=\"b\" name=\"critical\"/>
      <arg type=\"b\" name=\"quiet\"/>
    </signal>
    <method name=\"ClearAll\"/>
    <method name=\"{OPEN_NOTIFICATION}\">
      <arg type=\"u\" name=\"id\" direction=\"in\"/>
      <arg type=\"t\" name=\"raised\" direction=\"in\"/>
    </method>
    <method name=\"{HOLD_QUIET}\"/>
    <method name=\"Quieten\">
      <arg type=\"s\" name=\"quiet\" direction=\"out\"/>
    </method>
    <method name=\"QuietOn\">
      <arg type=\"s\" name=\"quiet\" direction=\"out\"/>
    </method>
    <method name=\"QuietOff\">
      <arg type=\"s\" name=\"quiet\" direction=\"out\"/>
    </method>
  </interface>
</node>
"
  ))
}

/// Only the bell summary is broadcast. Titles, bodies and activation targets
/// stay in the service and the private snapshot.
pub fn inbox_changed(inbox: &Inbox) -> Result<Message, Never> {
  let Ok(signal) = Message::signal(&Signal {
    at: AT,
    on: APPLICATION,
    name: INBOX_CHANGED,
  });
  let Ok(summary) = inbox.summary();
  with_summary(signal, summary)
}

fn with_summary(message: Message, summary: Waiting) -> Result<Message, Never> {
  use console_notifications_client::reading::Error;
  let critical = match summary.wrong {
    Error::Yes => Truth::Yes,
    Error::No => Truth::No,
  };
  let quiet = match summary.do_not_disturb {
    DoNotDisturb::On => Truth::Yes,
    DoNotDisturb::Off => Truth::No,
  };
  message.carrying(
    "uubb",
    vec![
      Value::Unsigned32(INBOX_VERSION),
      Value::Unsigned32(summary.many),
      Value::Truth(critical),
      Value::Truth(quiet),
    ],
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn save_inbox<Places: Locations, Files: FileSystem + Writer>(
  inbox: &Inbox,
) -> impl Effect<(), Unwritten, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let Ok(at) = inbox_path().run(places);
    let Ok(said) = console_notifications_client::reading::serialize(inbox);
    let parent = match at.parent() {
      Some(parent) => parent,
      None => return Ok(()),
    };

    create_folders(parent)
      .run(files)
      .map_err(|fault| Unwritten::Making(parent.to_path_buf(), fault))?;

    whole(&at, said.as_bytes()).run(files)
  }
}

pub fn to_inbox(holding: &Holding) -> Result<Inbox, Never> {
  let Ok(retained) = holding.retained();
  let waiting: Vec<Notification> = retained
    .map(|held| {
      let Ok(entry) = held.inbox_entry();

      entry
    })
    .collect();

  let Ok(stream_quiet) = holding.held_quiet();
  Ok(Inbox {
    waiting,
    earlier: holding
      .earlier
      .iter()
      .map(|held| held.notification.clone())
      .collect(),
    do_not_disturb: holding.do_not_disturb,
    stream_quiet,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus_freedesktop::messages::{Kind, Whom};
  use console_core_arithmetic::WithinLimitsAdd;
  use console_operating_system_atomic_writes::{LocalFiles, Stored};
  use console_notifications_client::requests::{KEPT, WHERE, hold_quiet};
  use std::ffi::OsString;
  use std::path::Path;

  #[derive(Debug, PartialEq)]
  enum NotFound {
    Answer,
    Number,
    Waiting,
    Armed,
    Closed,
  }

  pub(super) fn calling(member: &str) -> Result<Message, Never> {
    Message::call(&Whom {
      to: NOTIFICATIONS,
      at: AT,
      on: NOTIFICATIONS,
      calling: member,
    })
  }

  #[test]
  fn opening_a_live_notification_prefers_its_default_action() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(message) = notify("New message", 0, Vec::new(), -1);
    let Ok(parsed) = parse_request(&message.values);
    let mut asked = parsed.ok_or(NotFound::Waiting)?;
    asked.actions.push(Action {
      key: DEFAULT_ACTION.to_owned(),
      label: String::new(),
    });
    let Ok(armed) = holding.raised(&asked);
    let Ok(turn) = holding.activated(Target {
      id: armed.id,
      raised: armed.raised,
      choice: Choice::Open,
    });
    let invoked = turn.signals.first().ok_or(NotFound::Answer)?;
    let Ok(default) = Value::word(DEFAULT_ACTION);

    assert_eq!(invoked.values, [Value::Unsigned32(armed.id), default]);
    assert_eq!(turn.open, None);
    assert_eq!(turn.changed, Modified::Yes);

    Ok(())
  }

  #[test]
  fn an_opted_in_default_action_also_reveals_its_window() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(reveal) = hint(("x-console-reveal", "i"), Value::Signed32(1));
    let Ok(message) = notify("New message", 0, vec![reveal], -1);
    let Ok(parsed) = parse_request(&message.values);
    let mut asked = parsed.ok_or(NotFound::Waiting)?;
    asked.actions.push(Action {
      key: DEFAULT_ACTION.to_owned(),
      label: String::new(),
    });
    let Ok(armed) = holding.raised(&asked);
    let Ok(turn) = holding.activated(Target {
      id: armed.id,
      raised: armed.raised,
      choice: Choice::Open,
    });
    assert_eq!(turn.open, Some(asked.origin));
    assert_eq!(turn.signals.len(), 2);

    Ok(())
  }

  #[test]
  fn the_inbox_opens_the_current_or_archived_origin_for_the_matching_raise()
  -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(desktop) = hint((DESKTOP_ENTRY, "s"), Value::Word("chat.desktop".to_owned()));
    let Ok(mut notice) = notify("New message", 0, vec![desktop], -1);
    notice.sender = Some(":1.23".to_owned());
    let Ok(raised) = handle_message(&mut holding, &notice);
    let armed = raised.arm.ok_or(NotFound::Armed)?;
    let Ok(call) = Message::call(&Whom {
      to: NOTIFICATIONS,
      at: AT,
      on: APPLICATION,
      calling: OPEN_NOTIFICATION,
    });
    let Ok(stale) = call.clone().carrying(
      "ut",
      vec![
        Value::Unsigned32(armed.id),
        Value::Unsigned64(armed.raised.within_limits_add(1)),
      ],
    );
    let Ok(opening) = call.carrying(
      "ut",
      vec![Value::Unsigned32(armed.id), Value::Unsigned64(armed.raised)],
    );
    let Ok(mut origin) = Origin::from_notification("Console", DesktopId("chat"));
    let Ok(()) = origin.record_sender(Some(":1.23"));

    let Ok(rejected) = handle_message(&mut holding, &stale);
    assert_eq!(rejected.open, None);
    assert_eq!(rejected.changed, Modified::No);

    let Ok(opened) = handle_message(&mut holding, &opening);
    assert_eq!(opened.open, Some(origin.clone()));
    assert_eq!(opened.changed, Modified::Yes);

    let Ok(archived) = handle_message(&mut holding, &opening);
    assert_eq!(archived.open, Some(origin));
    assert_eq!(archived.changed, Modified::No);
    assert!(archived.signals.is_empty());

    Ok(())
  }

  #[test]
  fn a_notification_action_is_sent_once_and_cannot_apply_to_a_replacement() -> Result<(), NotFound>
  {
    let mut holding = Holding::default();
    let Ok(message) = notify("Screenshot saved", 0, Vec::new(), -1);
    let Ok(parsed) = parse_request(&message.values);
    let mut asked = parsed.ok_or(NotFound::Waiting)?;
    asked.actions.push(Action {
      key: "send".to_owned(),
      label: "Send to device".to_owned(),
    });
    let Ok(first) = holding.raised(&asked);
    asked.replacing = first.id;
    let Ok(replaced) = holding.raised(&asked);
    let target = Target {
      id: first.id,
      raised: first.raised,
      choice: Choice::Invoke(0),
    };
    let Ok(stale) = holding.activated(target);
    assert!(stale.signals.is_empty());
    assert_eq!(stale.changed, Modified::No);

    let current = Target {
      raised: replaced.raised,
      ..target
    };
    let Ok(turn) = holding.activated(current);
    let invoked = turn.signals.first().ok_or(NotFound::Answer)?;
    assert_eq!(invoked.member.as_deref(), Some("ActionInvoked"));
    assert_eq!(
      invoked.values,
      vec![
        Value::Unsigned32(current.id),
        Value::Word("send".to_owned())
      ]
    );
    let last = turn.signals.last().ok_or(NotFound::Closed)?;
    assert_eq!(last.member.as_deref(), Some("NotificationClosed"));
    assert_eq!(turn.changed, Modified::Yes);
    let Ok(again) = holding.activated(current);
    assert!(again.signals.is_empty());
    Ok(())
  }

  pub(super) fn notify(
    summary: &str,
    replacing: u32,
    hints: Vec<Value>,
    lasting: i32,
  ) -> Result<Message, Never> {
    let Ok(call) = calling("Notify");

    call.carrying(
      "susssasa{sv}i",
      vec![
        Value::Word("Console".to_string()),
        Value::Unsigned32(replacing),
        Value::Word(String::new()),
        Value::Word(summary.to_string()),
        Value::Word("the body".to_string()),
        Value::List(Vec::new()),
        Value::List(hints),
        Value::Signed32(lasting),
      ],
    )
  }

  fn hint((named, shape): (&str, &str), value: Value) -> Result<Value, Never> {
    Ok(Value::Group(vec![
      Value::Word(named.to_string()),
      Value::Variant {
        shape: shape.to_string(),
        value: Box::new(value),
      },
    ]))
  }

  #[test]
  fn the_initial_summary_and_update_are_identical_and_exclude_bodies() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(high) = hint(("urgency", "y"), Value::Byte(2));
    let Ok(message) = notify("Private", 0, vec![high], 0);
    let Ok(_turn) = handle_message(&mut holding, &message);
    let Ok(_) = holding.set_do_not_disturb(DoNotDisturb::On);
    let Ok(inbox) = to_inbox(&holding);
    let Ok(signal) = inbox_changed(&inbox);
    let Ok(request) = Message::call(&Whom {
      to: NOTIFICATIONS,
      at: AT,
      on: APPLICATION,
      calling: GET_SUMMARY,
    });
    let Ok(turn) = handle_message(&mut holding, &request);
    assert_eq!(turn.changed, Modified::No);
    let reply = turn.say.ok_or(NotFound::Answer)?;
    assert_eq!(reply.values, signal.values);
    assert_eq!(signal.member.as_deref(), Some(INBOX_CHANGED));
    assert_eq!(
      signal.values,
      [
        Value::Unsigned32(INBOX_VERSION),
        Value::Unsigned32(1),
        Value::Truth(Truth::Yes),
        Value::Truth(Truth::Yes),
      ]
    );
    let Ok(summary) =
      console_notifications_client::requests::InboxSummary::from_values(&signal.values);
    let Ok(expected) = inbox.summary();
    assert_eq!(summary.map(Into::into), Some(expected));
    Ok(())
  }

  #[test]
  fn a_transient_notice_is_visible_without_entering_the_inbox() {
    let Ok(transient) = hint(("transient", "i"), Value::Signed32(1));
    let Ok(message) = notify("Pairing instruction", 0, vec![transient], 1000);
    let mut holding = Holding::default();
    let Ok(_turn) = handle_message(&mut holding, &message);
    let Ok(visible) = holding.visible();
    let Ok(inbox) = to_inbox(&holding);

    assert_eq!(visible.len(), 1);
    assert!(inbox.waiting.is_empty());
    assert_eq!(holding.summary(), inbox.summary());
    let id = visible.first().map(|notice| notice.notification.id);

    match id {
      Some(waiting) => assert_eq!(holding.closed(waiting), Ok(Closed::Yes)),
      None => assert!(holding.waiting.is_empty()),
    }

    let Ok(after) = to_inbox(&holding);
    assert!(after.waiting.is_empty());
    assert!(after.earlier.is_empty());
  }

  struct InboxPath(String);

  impl Locations for InboxPath {
    fn variable(&mut self, _name: &str) -> Result<Option<OsString>, Never> {
      Ok(None)
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      assert_eq!(name, WHERE);

      Ok(Some(self.0.clone()))
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(0)
    }

    fn user_directories(&mut self, _at: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  #[test]
  fn saving_the_inbox_uses_the_supplied_path_and_replaces_the_snapshot()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_operating_system_atomic_writes::read;

    let (at, mut services, mut holding, armed_id) = raised_inbox()?;
    let Ok(inbox) = to_inbox(&holding);
    let save = save_inbox(&inbox);
    let Ok(before) = read(&at).run(&mut services.1);

    assert!(matches!(before, Stored::Absent));

    save.run(&mut services)?;
    waiting_snapshot(&at, &mut services, armed_id)?;
    assert_eq!(holding.closed(armed_id), Ok(Closed::Yes));

    archived_snapshot(&holding, &at, &mut services, armed_id)
  }

  fn raised_inbox() -> Result<
    (std::path::PathBuf, (InboxPath, LocalFiles), Holding, u32),
    Box<dyn std::error::Error>,
  > {
    use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};

    let runtime = LocalTemporaryDirectories::run(fresh("notification-inbox"))?;
    let at = runtime.join("daemon").join(KEPT);
    let path = at.to_str().ok_or("the inbox path must be UTF-8")?;
    let services = (InboxPath(path.to_owned()), LocalFiles);
    let mut holding = Holding::default();
    let Ok(message) = notify("New message", 0, Vec::new(), -1);
    let Ok(raised) = handle_message(&mut holding, &message);
    let armed = raised.arm.ok_or("the notification was not raised")?;

    Ok((at, services, holding, armed.id))
  }

  fn waiting_snapshot(
    at: &Path,
    services: &mut (InboxPath, LocalFiles),
    armed_id: u32,
  ) -> Result<(), Box<dyn std::error::Error>> {
    use console_operating_system_atomic_writes::read_text;

    let waiting_snapshot = read_text(at).run(&mut services.1)?;
    let Ok(waiting_inbox) = console_notifications_client::reading::whole(&waiting_snapshot);

    assert_eq!(
      waiting_inbox.waiting.first().map(|notice| notice.id),
      Some(armed_id)
    );
    assert!(waiting_inbox.earlier.is_empty());

    Ok(())
  }

  fn archived_snapshot(
    holding: &Holding,
    at: &Path,
    services: &mut (InboxPath, LocalFiles),
    armed_id: u32,
  ) -> Result<(), Box<dyn std::error::Error>> {
    use console_operating_system_atomic_writes::read_text;

    let Ok(inbox) = to_inbox(holding);
    save_inbox(&inbox).run(services)?;
    let archived_snapshot = read_text(at).run(&mut services.1)?;
    let Ok(archived_inbox) = console_notifications_client::reading::whole(&archived_snapshot);

    assert!(archived_inbox.waiting.is_empty());
    assert_eq!(
      archived_inbox.earlier.first().map(|notice| notice.id),
      Some(armed_id)
    );

    Ok(())
  }

  fn urgently(urgency: u8) -> Result<Vec<Value>, Never> {
    let Ok(hint) = hint(("urgency", "y"), Value::Byte(urgency));

    Ok(vec![hint])
  }

  fn told(holding: &mut Holding, message: Result<Message, Never>) -> Result<Turn, Never> {
    let Ok(message_2) = message;

    handle_message(holding, &message_2)
  }

  fn raising(holding: &mut Holding, summary: &str) -> Result<u32, NotFound> {
    let Ok(turn) = told(holding, notify(summary, 0, Vec::new(), -1));
    let answer = turn.say.ok_or(NotFound::Answer)?;

    match answer.values.first() {
      Some(Value::Unsigned32(id)) => Ok(*id),
      Some(_) | None => Err(NotFound::Number),
    }
  }

  fn first(holding: &Holding) -> Result<&ActiveNotification, NotFound> {
    holding.waiting.first().ok_or(NotFound::Waiting)
  }

  #[test]
  fn clearing_mixed_history_matches_closing_each_notice() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let first = raising(&mut holding, "Archived")?;
    let Ok(_closed) = holding.closed(first);
    let Ok(message) = notify("Current", 0, Vec::new(), -1);
    let Ok(parsed) = parse_request(&message.values);
    let mut asked = parsed.ok_or(NotFound::Waiting)?;

    for history in [History::Retain, History::Transient, History::Retain] {
      asked.history = history;
      let Ok(_armed) = holding.raised(&asked);
    }

    let mut individual = holding.clone();
    let Ok(ids) = holding.cleared();
    assert_eq!(ids, [2, 3, 4]);

    for id in ids {
      assert_eq!(individual.closed(id), Ok(Closed::Yes));
    }

    assert_eq!(holding, individual);
    Ok(())
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_notifications() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(message) = notify("Queued", 0, Vec::new(), -1);
    let Ok(parsed) = parse_request(&message.values);
    let mut asked = parsed.ok_or(NotFound::Waiting)?;

    for id in 1_u32..=1_000_000 {
      asked.application = match id.wrapping_rem(2) {
        0 => "Player".to_owned(),
        _ => format!("App {id}"),
      };
      let Ok(armed) = holding.raised(&asked);
      assert_eq!(armed.id, id);
    }

    asked.replacing = 1_000_000;
    let Ok(updated) = holding.raised(&asked);
    assert_eq!(updated.id, asked.replacing);
    assert_eq!(holding.current(updated.id, 1_000_000), Ok(None));
    let Ok(active) = holding.newest_first();
    let Ok(banners) = crate::showing::banners_from(active, None, 0);
    assert_eq!(banners.len(), 3);
    assert_eq!(banners.first().map(|one| one.behind), Some(499_999));
    let Ok(expanded) = holding.newest_first();
    let Ok(last) = crate::showing::banners_from(expanded, Some("Player"), u32::MAX);
    let ids: Vec<_> = last.iter().map(|one| one.active.notification.id).collect();
    assert_eq!(ids, [6, 4, 2]);
    let Ok(closed) = holding.cleared();
    assert!(closed.into_iter().eq(1..=1_000_000));
    assert!(holding.waiting.is_empty());
    assert!(
      holding
        .earlier
        .iter()
        .map(|one| one.notification.id)
        .eq((999_981..=1_000_000).rev())
    );

    Ok(())
  }

  #[test]
  fn a_notification_is_answered_with_a_number_and_the_number_is_never_nothing() {
    let mut holding = Holding::default();

    assert_eq!(raising(&mut holding, "one"), Ok(1));
    assert_eq!(raising(&mut holding, "two"), Ok(2));
    assert_eq!(holding.waiting.len(), 2);
  }

  #[test]
  fn what_a_card_says_is_what_the_call_carried() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let _id = raising(&mut holding, "Notifications fell over")?;
    let held = first(&holding)?;

    assert_eq!(held.notification.summary, "Notifications fell over");
    assert_eq!(held.notification.body, "the body");
    assert_eq!(held.notification.application, "Console");

    Ok(())
  }

  #[test]
  fn a_notification_that_replaces_one_that_is_waiting_takes_its_place_and_its_number()
  -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let replaced = raising(&mut holding, "40%")?;
    let Ok(turn) = told(&mut holding, notify("45%", replaced, Vec::new(), -1));
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(said.values, vec![Value::Unsigned32(replaced)]);
    let held = first(&holding)?;

    assert_eq!(holding.waiting.len(), 1);
    assert_eq!(held.notification.summary, "45%");

    Ok(())
  }

  #[test]
  fn a_notification_that_replaces_one_that_has_gone_is_raised_as_a_new_one()
  -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let replaced = raising(&mut holding, "40%")?;
    let Ok(_gone) = holding.closed(replaced);
    let Ok(turn) = told(&mut holding, notify("45%", replaced, Vec::new(), -1));
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(said.values, vec![Value::Unsigned32(2)]);
    assert_eq!(holding.waiting.len(), 1);

    Ok(())
  }

  #[test]
  fn five_seconds_is_what_a_caller_that_says_nothing_gets() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let _id = raising(&mut holding, "listening")?;
    let held = first(&holding)?;

    assert_eq!(held.expiry, Expiry::Milliseconds(A_WHILE));

    Ok(())
  }

  #[test]
  fn a_fault_stays_until_someone_has_seen_it() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(urgent) = urgently(2);
    let Ok(_turn) = told(&mut holding, notify("it broke", 0, urgent, -1));
    let held = first(&holding)?;

    assert_eq!(held.expiry, Expiry::Stays);
    assert_eq!(held.notification.urgency, Urgency::Critical);

    Ok(())
  }

  #[test]
  fn a_caller_that_asks_for_a_length_is_given_the_one_it_asked_for() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(_turn) = told(&mut holding, notify("a moment", 0, Vec::new(), 1200));
    let held = first(&holding)?;

    assert_eq!(held.expiry, Expiry::Milliseconds(1200));

    Ok(())
  }

  #[test]
  fn a_caller_that_asks_for_no_length_at_all_is_asking_for_it_to_stay() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(_turn) = told(&mut holding, notify("standing", 0, Vec::new(), 0));
    let held = first(&holding)?;

    assert_eq!(held.expiry, Expiry::Stays);

    Ok(())
  }

  #[test]
  fn a_reading_carries_the_number_it_was_sent_with() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(value) = hint(("value", "i"), Value::Signed32(40));
    let Ok(_turn) = told(&mut holding, notify("Volume", 0, vec![value], -1));
    let held = first(&holding)?;

    assert_eq!(held.value, Some(40));

    Ok(())
  }

  #[test]
  fn the_length_a_card_was_given_runs_out_and_takes_that_card_down() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(turn) = told(&mut holding, notify("40%", 0, Vec::new(), 400));
    let armed = turn.arm.ok_or(NotFound::Armed)?;

    assert_eq!(armed.expiry, Expiry::Milliseconds(400));
    assert_eq!(holding.ran_out(&armed), Ok(Closed::Yes));
    assert!(holding.waiting.is_empty());

    Ok(())
  }

  #[test]
  fn a_card_replaced_before_its_length_ran_out_is_not_taken_down_by_the_old_length()
  -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(before) = told(&mut holding, notify("40%", 0, Vec::new(), 400));
    let armed = before.arm.ok_or(NotFound::Armed)?;
    let Ok(again) = told(&mut holding, notify("45%", armed.id, Vec::new(), 400));
    let armed_again = again.arm.ok_or(NotFound::Armed)?;

    assert_eq!(holding.ran_out(&armed), Ok(Closed::No));
    assert_eq!(holding.waiting.len(), 1);
    assert_eq!(holding.ran_out(&armed_again), Ok(Closed::Yes));
    assert!(holding.waiting.is_empty());

    Ok(())
  }

  #[test]
  fn a_card_that_stays_is_armed_with_nothing_to_run_out() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(urgent) = urgently(2);
    let Ok(turn) = told(&mut holding, notify("it broke", 0, urgent, -1));
    let armed = turn.arm.ok_or(NotFound::Armed)?;

    assert_eq!(armed.expiry, Expiry::Stays);

    Ok(())
  }

  #[test]
  fn closing_one_moves_it_to_earlier_and_says_which_and_why() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let id = raising(&mut holding, "one")?;
    let Ok(close) = calling("CloseNotification");
    let Ok(turn) = told(
      &mut holding,
      close.carrying("u", vec![Value::Unsigned32(id)]),
    );

    assert_eq!(turn.changed, Modified::Yes);
    assert!(holding.waiting.is_empty());
    assert_eq!(holding.earlier.len(), 1);
    assert_eq!(turn.signals.len(), 1);

    let gone = turn.signals.first().ok_or(NotFound::Closed)?;

    assert_eq!(gone.kind, Kind::Signal);
    assert_eq!(gone.member.as_deref(), Some("NotificationClosed"));
    assert_eq!(
      gone.values,
      vec![Value::Unsigned32(id), Value::Unsigned32(3)]
    );

    Ok(())
  }

  #[test]
  fn closing_one_that_is_not_there_says_nothing_and_is_not_a_fault() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(close) = calling("CloseNotification");
    let Ok(turn) = told(
      &mut holding,
      close.carrying("u", vec![Value::Unsigned32(9)]),
    );
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(turn.changed, Modified::No);
    assert!(turn.signals.is_empty());
    assert_eq!(said.kind, Kind::Answer);

    Ok(())
  }

  #[test]
  fn clearing_them_all_says_one_of_each_and_keeps_them_all() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let one = raising(&mut holding, "one")?;
    let two = raising(&mut holding, "two")?;
    let Ok(turn) = told(
      &mut holding,
      Message::call(&Whom {
        to: NOTIFICATIONS,
        at: AT,
        on: APPLICATION,
        calling: "ClearAll",
      }),
    );

    assert!(holding.waiting.is_empty());
    assert_eq!(holding.earlier.len(), 2);

    let values: Vec<Vec<Value>> = turn
      .signals
      .iter()
      .map(|gone| gone.values.clone())
      .collect();

    assert_eq!(
      values,
      [
        vec![Value::Unsigned32(one), Value::Unsigned32(2)],
        vec![Value::Unsigned32(two), Value::Unsigned32(2)]
      ]
    );

    Ok(())
  }

  #[test]
  fn what_is_cleared_is_in_earlier_a_moment_later_and_the_newest_is_first() -> Result<(), NotFound>
  {
    let mut holding = Holding::default();
    let _one = raising(&mut holding, "one")?;
    let _two = raising(&mut holding, "two")?;
    let Ok(_every) = holding.cleared();

    assert_eq!(
      holding
        .earlier
        .first()
        .map(|was| was.notification.summary.as_str()),
      Some("two")
    );

    Ok(())
  }

  #[test]
  fn earlier_holds_what_a_screenful_holds_and_lets_the_rest_go() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let last = EARLIER.within_limits_add(4);

    for many in 0..=last {
      let id = raising(&mut holding, &format!("one of {many}"))?;
      let Ok(_gone) = holding.closed(id);
    }

    let Ok(kept) = console_core_number_conversion::fitted::<_, u32>(holding.earlier.len());

    assert_eq!(kept, EARLIER);
    assert_eq!(
      holding
        .earlier
        .first()
        .map(|was| was.notification.summary.clone()),
      Some(format!("one of {last}"))
    );

    Ok(())
  }

  #[test]
  fn quiet_holds_follow_their_connections_and_preserve_the_users_choice() -> Result<(), NotFound>
  {
    let mut holding = Holding::default();
    let _id = raising(&mut holding, "one")?;

    for owner in [":1.42", ":1.43", ":1.42"] {
      let Ok(mut request) = hold_quiet(NOTIFICATIONS);
      request.sender = Some(owner.to_owned());
      let Ok(turn) = handle_message(&mut holding, &request);
      let say = turn.say.ok_or(NotFound::Answer)?;
      assert_eq!(say.kind, Kind::Answer);
    }

    assert_eq!(holding.do_not_disturb, DoNotDisturb::Off);
    let Ok(visible) = holding.visible();
    assert!(visible.is_empty());

    let Ok(_changed) = holding.toggled_do_not_disturb();
    let lost = |owner: &str| Message {
      kind: Kind::Signal,
      sender: Some(BUS.to_owned()),
      path: Some(BUS_PATH.to_owned()),
      interface: Some(BUS.to_owned()),
      member: Some(NAME_OWNER_CHANGED.to_owned()),
      values: vec![
        Value::Word(owner.to_owned()),
        Value::Word(owner.to_owned()),
        Value::Word(String::new()),
      ],
      ..Message::default()
    };
    let Ok(_first) = handle_message(&mut holding, &lost(":1.42"));
    let Ok(held) = to_inbox(&holding);
    assert_eq!(held.stream_quiet, DoNotDisturb::On);

    let Ok(last) = handle_message(&mut holding, &lost(":1.43"));
    assert_eq!(last.changed, Modified::Yes);
    assert_eq!(holding.do_not_disturb, DoNotDisturb::On);
    let Ok(held_2) = to_inbox(&holding);
    assert_eq!(held_2.stream_quiet, DoNotDisturb::Off);
    let Ok(still_hidden) = holding.visible();
    assert!(still_hidden.is_empty());
    let Ok(_changed) = holding.toggled_do_not_disturb();
    let Ok(visible_2) = holding.visible();
    assert_eq!(visible_2.len(), 1);

    Ok(())
  }

  #[test]
  fn quiet_holds_the_card_back_and_holds_nothing_else_back() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let _id = raising(&mut holding, "one")?;
    let Ok(quietening) = Message::call(&Whom {
      to: NOTIFICATIONS,
      at: AT,
      on: APPLICATION,
      calling: "Quieten",
    });
    let Ok(turn) = handle_message(&mut holding, &quietening);
    let said = turn.say.ok_or(NotFound::Answer)?;
    let Ok(held_back) = holding.visible();

    assert_eq!(said.values, vec![Value::Word("held-back".to_string())]);
    assert_eq!(holding.do_not_disturb, DoNotDisturb::On);
    assert_eq!(holding.waiting.len(), 1);
    assert!(held_back.is_empty());

    let Ok(_turn) = handle_message(&mut holding, &quietening);
    let Ok(shown) = holding.visible();

    assert_eq!(holding.do_not_disturb, DoNotDisturb::Off);
    assert_eq!(shown.len(), 1);

    Ok(())
  }

  #[test]
  fn quiet_on_stays_on_when_asked_again() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let _id = raising(&mut holding, "one")?;
    let Ok(asking) = calling("QuietOn");
    let Ok(turn) = handle_message(&mut holding, &asking);
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(said.values, vec![Value::Word("held-back".to_string())]);
    assert_eq!(holding.do_not_disturb, DoNotDisturb::On);

    let Ok(_again) = handle_message(&mut holding, &asking);

    assert_eq!(holding.do_not_disturb, DoNotDisturb::On);

    let Ok(off) = calling("QuietOff");
    let Ok(_cleared) = handle_message(&mut holding, &off);

    assert_eq!(holding.do_not_disturb, DoNotDisturb::Off);

    Ok(())
  }

  #[test]
  fn the_newest_card_is_the_one_drawn_first() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let _one = raising(&mut holding, "one")?;
    let _two = raising(&mut holding, "two")?;
    let Ok(visible) = holding.visible();

    assert_eq!(
      visible
        .first()
        .map(|held| held.notification.summary.as_str()),
      Some("two")
    );

    Ok(())
  }

  #[test]
  fn what_this_can_do_is_said_when_it_is_asked() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(turn) = told(&mut holding, calling("GetCapabilities"));
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(
      said.values,
      vec![Value::List(vec![
        Value::Word("body".to_string()),
        Value::Word("persistence".to_string()),
        Value::Word("actions".to_string()),
      ])]
    );

    Ok(())
  }

  #[test]
  fn what_this_is_is_said_when_it_is_asked() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(turn) = told(&mut holding, calling("GetServerInformation"));
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(
      said.values.first(),
      Some(&Value::Word("console".to_string()))
    );
    assert_eq!(said.values.len(), 4);

    Ok(())
  }

  #[test]
  fn a_call_nothing_here_answers_is_complained_about_rather_than_ignored() -> Result<(), NotFound>
  {
    let mut holding = Holding::default();
    let Ok(turn) = told(&mut holding, calling("Whatever"));
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(said.kind, Kind::ErrorReply);
    assert_eq!(
      said.fault.as_deref(),
      Some("org.freedesktop.DBus.Error.UnknownMethod")
    );

    Ok(())
  }

  #[test]
  fn a_notification_that_is_not_a_notification_is_complained_about() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(call) = calling("Notify");
    let Ok(turn) = told(
      &mut holding,
      call.carrying("s", vec![Value::Word("only this".to_string())]),
    );
    let said = turn.say.ok_or(NotFound::Answer)?;

    assert_eq!(said.kind, Kind::ErrorReply);
    assert!(holding.waiting.is_empty());

    Ok(())
  }

  #[test]
  fn a_hint_nothing_here_reads_is_walked_past_rather_than_stopping_the_card()
  -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let Ok(picture) = hint(
      ("image-path", "s"),
      Value::Word("/a/picture.png".to_string()),
    );
    let Ok(urgency) = hint(("urgency", "y"), Value::Byte(2));
    let Ok(_turn) = told(
      &mut holding,
      notify("it broke", 0, vec![picture, urgency], -1),
    );
    let held = first(&holding)?;

    assert_eq!(held.notification.urgency, Urgency::Critical);

    Ok(())
  }

  #[test]
  fn what_the_panel_reads_is_what_the_daemon_is_holding() -> Result<(), NotFound> {
    let mut holding = Holding::default();
    let id = raising(&mut holding, "one")?;
    let _two = raising(&mut holding, "two")?;
    let Ok(_gone) = holding.closed(id);
    let Ok(to_inbox) = to_inbox(&holding);

    assert_eq!(to_inbox.waiting.len(), 1);
    assert_eq!(to_inbox.earlier.len(), 1);
    assert_eq!(to_inbox.do_not_disturb, DoNotDisturb::Off);

    Ok(())
  }
}
