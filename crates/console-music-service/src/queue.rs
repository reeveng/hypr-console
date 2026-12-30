//! Apply validated requests to the resident playback queue.

use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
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

#[doc = "Owner = the playlist owns its cursor"]
#[doc = "Lifetime = 1 turn per queue edit"]
#[doc = "Cost = 1 playback start per edit"]
#[doc = "Failure = leave playback unchanged for an invalid position"]
#[doc = "Recovery = accept a later valid edit"]
#[doc = "Late events = serialize edits at the current cursor"]
#[doc = "Authorize Initialize by player -> none"]
#[doc = "Authorize Insert by queue controller -> Start"]
#[doc = "Authorize Jump by queue controller -> Start"]
#[doc = "Authorize Remove by queue controller -> Start"]
impl SingleEffectMachine for PlaybackQueue {
  type Input = ();
  type State = Playlist;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<Playlist>,
  ) -> Result<SingleTransition<Playlist, Effect>, Never> {
    let state = match previous {
      Some(list) => list,
      None => Playlist::default(),
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    mut list: Playlist,
    request: Request,
  ) -> Result<SingleTransition<Playlist, Effect>, Never> {
    let Ok(moved) = apply_request(&mut list, request);
    let effect = match moved {
      Moved::Yes => Some(Effect::Start),
      Moved::No => None,
    };

    Ok(SingleTransition {
      state: list,
      effect,
    })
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

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::Path;

  #[test]
  fn editing_the_queue_only_starts_playback_when_requested_by_the_playlist() {
    let Ok(initial) = PlaybackQueue::initialize(&(), None);
    let mut list = initial.state;
    let insert = |name| Request::Insert {
      path: PathBuf::from(name),
      placement: Placement::Last,
    };
    assert_eq!(
      PlaybackQueue::apply_to(&mut list, insert("first")),
      Ok(Some(Effect::Start))
    );
    assert_eq!(PlaybackQueue::apply_to(&mut list, insert("next")), Ok(None));
    assert_eq!(
      PlaybackQueue::apply_to(&mut list, Request::Jump(2)),
      Ok(None)
    );
    assert_eq!(list.song(), Ok(Some(Path::new("first"))));
    assert_eq!(
      PlaybackQueue::apply_to(&mut list, Request::Jump(1)),
      Ok(Some(Effect::Start))
    );
    assert_eq!(
      PlaybackQueue::apply_to(&mut list, Request::Remove(0)),
      Ok(None)
    );
    let Ok(restored) = PlaybackQueue::initialize(&(), Some(list));
    assert_eq!(restored.effect, None);
    assert_eq!(restored.state.song(), Ok(Some(Path::new("next"))));
  }
}
