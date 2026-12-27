//! Apply validated requests to the resident playback queue.

use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};
pub(crate) use console_music_client::queue::{
  ENQUEUE, GET, INTERFACE, JUMP, Placement, REMOVE, path, uri,
};

use crate::playlist::{Moved, Playlist};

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
    let Ok(moved) = apply_request(&mut list, request);

    match moved {
      Moved::Yes => effects.offer(Effect::Start)?,
      Moved::No => {}
    }

    Ok(list)
  }
}

fn apply_request(list: &mut Playlist, request: Request) -> Result<Moved, Never> {
  match request {
    Request::Insert { path, placement } => list.insert(path, placement),
    Request::Jump(position) => list.jump(position),
    Request::Remove(position) => {
      let Ok(()) = list.remove(position);

      Ok(Moved::No)
    }
  }
}
