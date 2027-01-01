//! What a press on the music panel decides.
//!
//! Almost nothing about a song is worked out in this program -- the title, the
//! artist and the cover are what the player says they are -- so what is left
//! here is small and is the part that was never testable: where the thumb is
//! standing on the row of transport buttons, what is typed in the box, and
//! whether the library has already been asked to read itself.
//!
//! That last one is the rule worth having somewhere it can be pressed. Reading
//! what nine hundred songs say about themselves is minutes of work, and the
//! Music tab is arrived at every time someone turns to it. So it is asked
//! once per run of the panel and only when something is actually unread, which
//! is two conditions that used to be one `||` inside a callback.
//!
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_device_internal_programs::InternalProgram;
use std::cmp::Ordering;
use std::path::PathBuf;

use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::Command;

use console_core_never::Never;

use crate::library::Kind;
use crate::management::{self, Management, Work};
use console_music_client::player::{Order, Over};
use console_music_client::queue::Edit;

pub const PLAY: u32 = 2;

pub const LINE: u32 = 1;

pub const INDEX: InternalProgram = InternalProgram::MusicIndex;

pub const FILES: InternalProgram = InternalProgram::Files;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
  NotYet,
  Requested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
  pub typed: String,
  pub read: Read,
  pub press: u32,
  pub management: Management,
}

impl Default for Standing {
  fn default() -> Self {
    Standing {
      typed: String::new(),
      read: Read::NotYet,
      press: PLAY,
      management: Management::default(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MusicEvent {
  Typed(String),
  Back,
  Arrived { unread: u32 },
  Along { by: i32, of: u32 },
  Shuffling(Order),
  Repeating(Over),
  Chose { path: PathBuf, kind: Kind },
  Shown(PathBuf),
  Queue(Edit),
  Manage(management::Request),
}

enum Input<'a> {
  Typing(Typing<'a>),
  Navigation(Navigation<'a>),
  Transport(Transport<'a>),
  LibraryAction(LibraryAction<'a>),
}

enum Typing<'a> {
  Typed(&'a String),
  Back,
}

enum Navigation<'a> {
  Arrived { unread: &'a u32 },
  Along { by: &'a i32, of: &'a u32 },
}

enum Transport<'a> {
  Shuffling(&'a Order),
  Repeating(&'a Over),
}

enum LibraryAction<'a> {
  Chose { path: &'a PathBuf, kind: &'a Kind },
  Shown(&'a PathBuf),
  Queue(&'a Edit),
  Manage(&'a management::Request),
}

impl<'a> From<&'a MusicEvent> for Input<'a> {
  fn from(message: &'a MusicEvent) -> Self {
    match message {
      MusicEvent::Typed(word) => Self::Typing(Typing::Typed(word)),
      MusicEvent::Back => Self::Typing(Typing::Back),
      MusicEvent::Arrived { unread } => Self::Navigation(Navigation::Arrived { unread }),
      MusicEvent::Along { by, of } => Self::Navigation(Navigation::Along { by, of }),
      MusicEvent::Shuffling(order) => Self::Transport(Transport::Shuffling(order)),
      MusicEvent::Repeating(over) => Self::Transport(Transport::Repeating(over)),
      MusicEvent::Chose { path, kind } => {
        Self::LibraryAction(LibraryAction::Chose { path, kind })
      }
      MusicEvent::Shown(path) => Self::LibraryAction(LibraryAction::Shown(path)),
      MusicEvent::Queue(edit) => Self::LibraryAction(LibraryAction::Queue(edit)),
      MusicEvent::Manage(request) => Self::LibraryAction(LibraryAction::Manage(request)),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MusicEffect {
  Replace(u32),
  Notify(String),
  ForgetTyping,
  Index(Command),
  ShowInFiles(Command),
  Shuffle(Order),
  Repeat(Over),
  Manage(Work),
  Play(PathBuf),
  Queue(Edit),
}

pub(crate) enum Output<'a> {
  PanelUpdate(PanelUpdate<'a>),
  ApplicationCommand(ApplicationCommand<'a>),
  PlayerSetting(PlayerSetting<'a>),
  LibraryCommand(LibraryCommand<'a>),
}

pub(crate) enum PanelUpdate<'a> {
  Replace(&'a u32),
  Notify(&'a String),
  ForgetTyping,
}

pub(crate) enum ApplicationCommand<'a> {
  Index(&'a Command),
  ShowInFiles(&'a Command),
}

pub(crate) enum PlayerSetting<'a> {
  Shuffle(&'a Order),
  Repeat(&'a Over),
}

pub(crate) enum LibraryCommand<'a> {
  Manage(&'a Work),
  Play(&'a PathBuf),
  Queue(&'a Edit),
}

impl<'a> From<&'a MusicEffect> for Output<'a> {
  fn from(message: &'a MusicEffect) -> Self {
    match message {
      MusicEffect::Replace(row) => Self::PanelUpdate(PanelUpdate::Replace(row)),
      MusicEffect::Notify(said) => Self::PanelUpdate(PanelUpdate::Notify(said)),
      MusicEffect::ForgetTyping => Self::PanelUpdate(PanelUpdate::ForgetTyping),
      MusicEffect::Index(command) => Self::ApplicationCommand(ApplicationCommand::Index(command)),
      MusicEffect::ShowInFiles(command) => {
        Self::ApplicationCommand(ApplicationCommand::ShowInFiles(command))
      }
      MusicEffect::Shuffle(order) => Self::PlayerSetting(PlayerSetting::Shuffle(order)),
      MusicEffect::Repeat(over) => Self::PlayerSetting(PlayerSetting::Repeat(over)),
      MusicEffect::Manage(work) => Self::LibraryCommand(LibraryCommand::Manage(work)),
      MusicEffect::Play(path) => Self::LibraryCommand(LibraryCommand::Play(path)),
      MusicEffect::Queue(edit) => Self::LibraryCommand(LibraryCommand::Queue(edit)),
    }
  }
}

impl MusicEffect {
  #[doc = "Uses no services."]
  pub(crate) fn output(&self) -> Result<Output<'_>, Never> {
    Ok(Output::from(self))
  }
}

impl EffectDependencies for MusicEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    let Ok(group) = self.output();
    Ok(match group {
      Output::PanelUpdate(update) => return update.services(),
      Output::PlayerSetting(_) => &[Service::MediaPlayer, Service::Panels],
      Output::ApplicationCommand(_) => &[Service::Process],
      Output::LibraryCommand(command) => return command.services(),
    })
  }
}

impl EffectDependencies for PanelUpdate<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Notify(_) => &[Service::Notifications],
      Self::Replace(_) | Self::ForgetTyping => &[Service::Panels],
    })
  }
}

impl EffectDependencies for LibraryCommand<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Play(_) | Self::Queue(_) => &[
        Service::FileSystem,
        Service::MediaPlayer,
        Service::Panels,
        Service::Process,
        Service::Notifications,
      ],
      Self::Manage(work) => return work.services(),
    })
  }
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::FocusFirst | Work::Redraw => &[Service::Panels],
      Work::Refresh { .. } => &[Service::FileSystem, Service::Process],
      Work::Cover { .. } | Work::SearchSong { .. } => {
        &[Service::FileSystem, Service::Network, Service::Process]
      }
      Work::Select { .. } | Work::ConfirmSong { .. } => &[Service::FileSystem],
      Work::PlayAlbum(_) | Work::PlayArtist(_) => {
        &[Service::FileSystem, Service::MediaPlayer, Service::Process]
      }
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
  Yes,
  No,
}

pub struct Music;

#[doc = "Owner = Music panel actor"]
#[doc = "Lifetime = 1 open music panel"]
#[doc = "Cost = 1 ordered effect batch per request"]
#[doc = "Failure = An unavailable path leaves the current selection unchanged."]
#[doc = "Recovery = The user can choose another track or refresh the catalogue."]
#[doc = "Late events = Requests are serialized by the actor. Revisiting the panel does not request another initial scan."]
#[doc = "Authorize Initialize by panel host -> none"]
#[doc = "Authorize Typed by search field -> Replace"]
#[doc = "Authorize Back by search field -> ForgetTyping, Replace"]
#[doc = "Authorize Arrived by library tab -> Notify, Index"]
#[doc = "Authorize Along by player controls -> none"]
#[doc = "Authorize Chose by library selection -> Play"]
#[doc = "Authorize Shown by file menu -> ShowInFiles"]
#[doc = "Authorize Queue by queue controls -> Queue"]
#[doc = "Authorize Manage by library controls -> Manage"]
#[doc = "Authorize Shuffling by player controls -> Shuffle"]
#[doc = "Authorize Repeating by player controls -> Repeat"]
impl MultiEffectMachine for Music {
  type Input = ();
  type State = Standing;
  type Request = MusicEvent;
  type Effect = MusicEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Standing>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    let Ok(opening) = initial();

    opening.offered(effects)
  }

  fn handle(
    state: Standing,
    event: MusicEvent,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn initial() -> Result<Transition<Standing, MusicEffect>, Never> {
  let Ok(opening) = Transition::without_effects(Standing::default());

  Ok(opening)
}

type Decision = Transition<Standing, MusicEffect>;

fn decide(state: &Standing, event: &MusicEvent) -> Result<Decision, Never> {
  match Input::from(event) {
    Input::Typing(typing) => type_query(state, typing),
    Input::Navigation(navigation) => navigate(state, navigation),
    Input::Transport(transport) => adjust_playback(state, transport),
    Input::LibraryAction(action) => use_library(state, action),
  }
}

fn type_query(state: &Standing, typing: Typing<'_>) -> Result<Decision, Never> {
  match typing {
    Typing::Typed(word) => match state.typed.cmp(word) {
      Ordering::Equal => Transition::without_effects(state.clone()),
      Ordering::Less | Ordering::Greater => Transition::new(
        Standing {
          typed: word.clone(),
          ..state.clone()
        },
        vec![MusicEffect::Replace(0)],
      ),
    },

    Typing::Back => clear_query(state),
  }
}

fn clear_query(state: &Standing) -> Result<Decision, Never> {
  match state.typed.trim().as_bytes() {
    [] => Transition::without_effects(state.clone()),
    [_, ..] => Transition::new(
      Standing {
        typed: String::new(),
        ..state.clone()
      },
      vec![MusicEffect::ForgetTyping, MusicEffect::Replace(LINE)],
    ),
  }
}

fn navigate(state: &Standing, navigation: Navigation<'_>) -> Result<Decision, Never> {
  match navigation {
    Navigation::Arrived { unread } => match (state.read, unread) {
      (Read::Requested, _) | (Read::NotYet, 0) => Transition::without_effects(state.clone()),
      (Read::NotYet, unread_2) => {
        let Ok(note) = how_many(*unread_2);
        let Ok(index) = Command::internal(INDEX, &[]);

        Transition::new(
          Standing {
            read: Read::Requested,
            ..state.clone()
          },
          vec![MusicEffect::Notify(note), MusicEffect::Index(index)],
        )
      }
    },

    Navigation::Along { by, of } => {
      let Ok(press) = along(
        ButtonPress {
          at: state.press,
          many: *of,
        },
        *by,
      );

      Transition::without_effects(Standing {
        press,
        ..state.clone()
      })
    }
  }
}

fn adjust_playback(state: &Standing, transport: Transport<'_>) -> Result<Decision, Never> {
  let setting = match transport {
    Transport::Shuffling(order) => MusicEffect::Shuffle(match order {
      Order::Any => Order::AsListed,
      Order::AsListed => Order::Any,
    }),
    Transport::Repeating(over) => {
      let Ok(next) = next_repeat(*over);

      MusicEffect::Repeat(next)
    }
  };

  Transition::new(state.clone(), vec![setting])
}

fn next_repeat(over: Over) -> Result<Over, Never> {
  Ok(match over {
    Over::On => Over::Round,
    Over::Round => Over::Again,
    Over::Again => Over::On,
  })
}

fn use_library(state: &Standing, action: LibraryAction<'_>) -> Result<Decision, Never> {
  match action {
    LibraryAction::Chose {
      path,
      kind: _the_player_is_told_the_library_either_way,
    } => Transition::new(state.clone(), vec![MusicEffect::Play(path.clone())]),

    LibraryAction::Queue(edit) => {
      Transition::new(state.clone(), vec![MusicEffect::Queue(edit.clone())])
    }
    LibraryAction::Manage(request) => {
      let Ok((management, work)) = state.management.clone().update(request.clone());
      let effects = work.into_iter().map(MusicEffect::Manage).collect();

      Transition::new(
        Standing {
          management,
          ..state.clone()
        },
        effects,
      )
    }
    LibraryAction::Shown(path) => show_in_files(state, path),
  }
}

fn show_in_files(state: &Standing, path: &std::path::Path) -> Result<Decision, Never> {
  match path.to_str() {
    Some(text) => {
      let Ok(files) = Command::internal(FILES, &[text]);

      Transition::new(state.clone(), vec![MusicEffect::ShowInFiles(files)])
    }
    None => {
      console_core_logging::warn!("cannot send a non-UTF-8 path to Files: {path:?}");

      Transition::without_effects(state.clone())
    }
  }
}

pub fn closes(state: &Standing) -> Result<Closes, Never> {
  Ok(match state.typed.trim().as_bytes() {
    [] => Closes::Yes,
    [_, ..] => Closes::No,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ButtonPress {
  at: u32,
  many: u32,
}

fn along(presses: ButtonPress, by: i32) -> Result<u32, Never> {
  let last = presses.many.within_limits_subtract(1);
  let step = by.unsigned_abs();

  Ok(match by {
    ..0 => presses.at.within_limits_subtract(step),
    0.. => presses.at.within_limits_add(step).min(last),
  })
}

fn how_many(unread: u32) -> Result<String, Never> {
  Ok(match unread {
    1 => "Updating 1 song…".to_string(),
    many => format!("Updating {many} songs…"),
  })
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use console_core_state_machine::{Trace, run};

  use super::*;

  fn said(heard: &[MusicEvent]) -> Result<Trace<Standing, MusicEvent, MusicEffect>, Never> {
    run::<Music>(&(), heard)
  }

  fn answered(heard: &[MusicEvent]) -> Result<Vec<MusicEffect>, Never> {
    let Ok(told) = said(heard);

    told.effects()
  }

  #[test]
  fn the_library_is_read_once_a_run_however_often_the_tab_is_arrived_at() {
    let Ok(after) = said(&[
      MusicEvent::Arrived { unread: 12 },
      MusicEvent::Arrived { unread: 12 },
      MusicEvent::Arrived { unread: 12 },
    ]);

    let Ok(index) = Command::internal(INDEX, &[]);
    let Ok(effects) = after.effects();

    assert_eq!(
      effects
        .iter()
        .reject(|effect| **effect != MusicEffect::Index(index.clone()))
        .count(),
      1
    );
  }

  #[test]
  fn a_library_with_nothing_unread_is_not_asked_to_read_itself() {
    let Ok(after) = said(&[MusicEvent::Arrived { unread: 0 }]);

    let Ok(effects) = after.effects();

    assert!(effects.is_empty());
    assert_eq!(after.state.read, Read::NotYet);
  }

  #[test]
  fn one_song_is_said_in_the_singular() {
    let Ok(after) = said(&[MusicEvent::Arrived { unread: 1 }]);

    assert_eq!(
      after.effects().map(|effects| effects.first().cloned()),
      Ok(Some(MusicEffect::Notify("Updating 1 song…".to_string())))
    );
  }

  #[test]
  fn typing_the_same_word_again_does_not_redraw() {
    let Ok(after) = said(&[
      MusicEvent::Typed("blue".to_string()),
      MusicEvent::Typed("blue".to_string()),
    ]);
    let Ok(second) = after.on(1);

    assert!(second.is_some_and(<[_]>::is_empty));
  }

  #[test]
  fn back_clears_what_was_typed_before_it_closes_anything() {
    let Ok(out) = said(&[MusicEvent::Typed("blue".to_string()), MusicEvent::Back]);

    assert_eq!(out.state.typed, "");
    let Ok(effects) = out.effects();

    assert_eq!(effects.last(), Some(&MusicEffect::Replace(LINE)));

    let Ok(empty) = said(&[
      MusicEvent::Typed("blue".to_string()),
      MusicEvent::Back,
      MusicEvent::Back,
    ]);

    assert_eq!(closes(&empty.state), Ok(Closes::Yes));
  }

  #[test]
  fn the_thumb_opens_on_play_and_stops_at_both_ends_of_the_row() {
    assert_eq!(Standing::default().press, PLAY);

    let Ok(left) = said(&[
      MusicEvent::Along { by: -1, of: 5 },
      MusicEvent::Along { by: -1, of: 5 },
    ]);

    assert_eq!(left.state.press, 0);

    let Ok(again) = said(&[
      MusicEvent::Along { by: -1, of: 5 },
      MusicEvent::Along { by: -1, of: 5 },
      MusicEvent::Along { by: -1, of: 5 },
    ]);

    assert_eq!(again.state.press, 0);

    let Ok(right) = said(&[
      MusicEvent::Along { by: 1, of: 5 },
      MusicEvent::Along { by: 1, of: 5 },
      MusicEvent::Along { by: 1, of: 5 },
    ]);

    assert_eq!(right.state.press, 4);
  }

  #[test]
  fn repeat_cycles_through_off_queue_and_track() {
    assert_eq!(
      answered(&[MusicEvent::Repeating(Over::On)]),
      Ok(vec![MusicEffect::Repeat(Over::Round)])
    );
    assert_eq!(
      answered(&[MusicEvent::Repeating(Over::Again)]),
      Ok(vec![MusicEffect::Repeat(Over::On)])
    );
    assert_eq!(
      answered(&[MusicEvent::Repeating(Over::Round)]),
      Ok(vec![MusicEffect::Repeat(Over::Again)])
    );
  }

  #[test]
  fn shuffle_is_the_two_it_has() {
    assert_eq!(
      answered(&[MusicEvent::Shuffling(Order::Any)]),
      Ok(vec![MusicEffect::Shuffle(Order::AsListed)])
    );
    assert_eq!(
      answered(&[MusicEvent::Shuffling(Order::AsListed)]),
      Ok(vec![MusicEffect::Shuffle(Order::Any)])
    );
  }

  #[test]
  fn choosing_a_song_offers_playback_for_that_exact_path() {
    let path = PathBuf::from("/music/blue-monday.flac");
    let Ok(effects) = answered(&[MusicEvent::Chose {
      path: path.clone(),
      kind: Kind::ASong,
    }]);

    assert_eq!(effects, [MusicEffect::Play(path)]);
  }
}
