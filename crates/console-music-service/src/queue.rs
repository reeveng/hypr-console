//! Commands and replies for editing the session player's queue.

use std::path::{Path, PathBuf};

use console_bus::connection::{Bus, ConnectionError};
use console_bus::messages::{Kind, Message, Truth, Value, Whom};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};

use crate::playlist::{Moved, Playlist};

use crate::answers;

pub const INTERFACE: &str = "org.console.MusicPlayer.Queue";
pub const GET: &str = "Get";
pub const ENQUEUE: &str = "Enqueue";
pub const JUMP: &str = "Jump";
pub const REMOVE: &str = "Remove";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
  Next,
  Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
  pub revision: u64,
  pub position: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
  Insert { path: PathBuf, placement: Placement },
  Jump(Entry),
  Remove(Entry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
  pub entry: Entry,
  pub path: PathBuf,
}

pub(crate) fn uri(path: &Path) -> Result<Value, Never> {
  let Ok(url) = console_core_file_uniform_resource_locators::url(path);

  Value::word(&url)
}

pub(crate) fn path(value: &Value) -> Result<Option<PathBuf>, Never> {
  let Ok(text) = value.text();

  match text {
    Some(uri) => console_core_file_uniform_resource_locators::path(uri),
    None => Ok(None),
  }
}

pub fn tracks() -> Result<Vec<Track>, ConnectionError> {
  let answer = called(Call {
    method: GET,
    signature: "",
    values: Vec::new(),
  })?;

  match answer.values.as_slice() {
    [Value::Unsigned64(revision), Value::List(tracks)] => tracks
      .iter()
      .map(|track| read_track(track, *revision))
      .collect(),
    _malformed => Err(ConnectionError::Rejected("unreadable queue".to_owned())),
  }
}

fn read_track(value: &Value, revision: u64) -> Result<Track, ConnectionError> {
  let Ok(pair) = value.pair();

  match pair {
    Some((Value::Unsigned32(position), uri)) => {
      let Ok(location) = path(uri);
      let track =
        location.ok_or_else(|| ConnectionError::Rejected("invalid track URI".to_owned()))?;

      Ok(Track {
        entry: Entry {
          revision,
          position: *position,
        },
        path: track,
      })
    }
    Some(_) | None => Err(ConnectionError::Rejected(
      "unreadable queue entry".to_owned(),
    )),
  }
}

pub fn edit(change: &Edit) -> Result<(), ConnectionError> {
  let call = match change {
    Edit::Insert { path, placement } => {
      let Ok(location) = uri(path);
      let next = match placement {
        Placement::Next => Truth::Yes,
        Placement::Last => Truth::No,
      };

      Call {
        method: ENQUEUE,
        signature: "sb",
        values: vec![location, Value::Truth(next)],
      }
    }
    Edit::Jump(entry) => {
      let Ok(call) = entry_call(JUMP, entry);

      call
    }
    Edit::Remove(entry) => {
      let Ok(call) = entry_call(REMOVE, entry);

      call
    }
  };
  let _reply = called(call)?;

  Ok(())
}

fn entry_call(method: &'static str, entry: &Entry) -> Result<Call, Never> {
  Ok(Call {
    method,
    signature: "tu",
    values: vec![
      Value::Unsigned64(entry.revision),
      Value::Unsigned32(entry.position),
    ],
  })
}

struct Call {
  method: &'static str,
  signature: &'static str,
  values: Vec<Value>,
}

fn called(call: Call) -> Result<Message, ConnectionError> {
  let mut bus =
    console_bus::connection::Effect::run(Bus::session(), &mut console_bus::connection::LocalBus)?;
  let Ok(asked) = Message::call(&Whom {
    to: answers::NAME,
    at: answers::OBJECT,
    on: INTERFACE,
    calling: call.method,
  });
  let Ok(message) = asked.carrying(call.signature, call.values);
  let answer = console_bus::connection::Effect::run(Bus::call(&message), &mut bus)?;

  match answer.kind {
    Kind::Answer => Ok(answer),
    Kind::Call | Kind::ErrorReply | Kind::Signal => Err(ConnectionError::Rejected(
      "the player refused the queue request".to_owned(),
    )),
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
  Insert { path: PathBuf, placement: Placement },
  Jump(u32),
  Remove(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
  Start,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::MediaPlayer])
  }
}

pub(crate) struct PlaybackQueue;

impl Machine for PlaybackQueue {
  type Input = ();
  type State = Playlist;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<Playlist>,
    _: &mut Queue<Effect>,
  ) -> Result<Playlist, Never> {
    Ok(match previous {
      Some(list) => list,
      None => Playlist::default(),
    })
  }

  fn handle(
    mut list: Playlist,
    request: Request,
    effects: &mut Queue<Effect>,
  ) -> Result<Playlist, Never> {
    let Ok(moved) = match request {
      Request::Insert { path, placement } => list.insert(path, placement),
      Request::Jump(position) => list.jump(position),
      Request::Remove(position) => {
        let Ok(()) = list.remove(position);

        Ok(Moved::No)
      }
    };

    match moved {
      Moved::Yes => effects.offer(Effect::Start)?,
      Moved::No => {}
    }

    Ok(list)
  }
}
