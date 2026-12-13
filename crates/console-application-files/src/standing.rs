//! Where each tab is standing, what it is carrying, and what a press decides.
//!
//! One tab per place -- home, the folders under it, whatever is plugged in --
//! and each one walks on its own. Turning to another tab and back is not a
//! reset: the folder you were in, the row you were on and what you had typed
//! are all still there, which is why every field here is a list with one entry
//! to a tab.
//!
//! What is carried is not. A thing picked up in one tab is put down in another
//! -- that is most of what carrying is for -- so `holding` is one, and the row
//! offering to put it down appears in whichever folder is in front of you.
//!
//! Going up puts the thumb back on the folder you came out of, which `Walk`
//! remembers, and the row that lands on depends on what else is drawn above
//! the things: the line, the way up if there is one, and the thing being
//! carried if there is one. That arithmetic is `first_thing`, and it is the
//! reason a panel that grew a row at the top once put every thumb one row
//! wrong.
//!
//! The disk is not read here. Standing on a thing by name needs to know where
//! that name is in the folder, so the folder's names are handed in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::session::{Tab, View};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service, Transition};
use console_panel_user_interface::page::PagePosition;
use console_program_contract::{Effect, Event};

use crate::doing::{Holding, ProgramUse};
use crate::listing::Entry;
use crate::places::Place;
use crate::walk::{self, Walk};

const NOTHING_TYPED: &str = "";

const THE_FIRST_ROW: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line(pub u32);

pub const LINE: u32 = 1;

pub const HERE_START: u32 = 1;

pub const WAYS_START: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
  Folder,
  Here {
    from: u32,
  },
  Programs {
    thing: Entry,
    from: u32,
    use_: ProgramUse,
  },
  Ways {
    thing: Entry,
    from: u32,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
  pub holding: Option<Holding>,
  pub onto: Vec<Destination>,
  pub places: Vec<Place>,
  pub stand_on: Option<(u32, String)>,
  pub typed: Vec<String>,
  pub walks: Vec<Walk>,
  pub(crate) recalled: View,
  viewports: BTreeMap<Viewport, PagePosition>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Viewport {
  tab: u32,
  folder: PathBuf,
  pane: Pane,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Pane {
  Folder(String),
  Here,
  Ways(String),
  Editors(String),
  Openers(String),
}

impl Standing {
  pub fn of(places: Vec<Place>) -> Result<Self, Never> {
    let mut walks: Vec<Walk> = Vec::new();

    for place in &places {
      let walk = Walk::of(&place.path)?;

      walks.push(walk);
    }

    let onto = places.iter().map(|_| Destination::Folder).collect();
    let typed = places.iter().map(|_| String::new()).collect();

    Ok(Standing {
      holding: None,
      onto,
      places,
      stand_on: None,
      typed,
      walks,
      recalled: View::default(),
      viewports: BTreeMap::new(),
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesEvent {
  Places {
    now: Vec<Place>,
    previous: Vec<Option<u32>>,
  },
  Typed {
    tab: u32,
    word: String,
  },
  LookingFor {
    tab: u32,
    word: String,
  },
  Opened {
    tab: u32,
    onto: Destination,
    row: u32,
  },
  Entered {
    tab: u32,
    name: String,
    at: u32,
  },
  Walked {
    tab: u32,
    steps: Vec<String>,
  },
  Up {
    tab: u32,
  },
  Copy(Holding),
  Paste,
  Arrived {
    tab: u32,
    names: Vec<String>,
  },
  Back {
    tab: u32,
  },
  Viewed {
    tab: u32,
    position: PagePosition,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesEffect {
  Replace(u32),
  WantingPictures(PathBuf),
  ForgetTyping,
  Remember(String),
}

impl EffectDependencies for FilesEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Remember(_) => &[Service::Session, Service::FileSystem],
      Self::Replace(_) | Self::ForgetTyping => &[Service::Panels],
      Self::WantingPictures(_) => &[Service::FileSystem, Service::Panels],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
  Yes,
  No,
}

pub struct Files;

impl Machine for Files {
  type Input = Standing;
  type State = Standing;
  type Request = Event<FilesEvent>;
  type Effect = Effect<FilesEffect>;

  fn initialize(
    opening: &Standing,
    _previous: Option<Standing>,
    _effects: &mut Effects,
  ) -> Result<Standing, Never> {
    Ok(opening.clone())
  }

  fn handle(
    state: Standing,
    event: Event<FilesEvent>,
    effects: &mut Effects,
  ) -> Result<Standing, Never> {
    let Ok(decided) = decide(state, &event);

    decided.offered(effects)
  }
}

type Effects = Queue<Effect<FilesEffect>>;

fn decide(
  state: Standing,
  event: &Event<FilesEvent>,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let heard = match event {
    Event::Custom(heard) => heard,
    Event::Opened
    | Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping => {
      let Ok(nothing) = Transition::without_effects(state);

      return Ok(nothing);
    }
  };

  let Ok(turn) = match heard {
    FilesEvent::Places { now, previous } => {
      let Ok(updated) = changed_places(state, now, previous);
      Transition::without_effects(updated)
    }
    FilesEvent::Typed { tab, word } => {
      let Ok(typed) = search_text(&state, *tab);

      let Ok(with) = with_typed(&state, *tab, word);

      match typed.cmp(word) {
        core::cmp::Ordering::Equal => Transition::without_effects(state),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(0))])
        }
      }
    }

    FilesEvent::LookingFor { tab, word } => {
      let Ok(with) = with_typed(&state, *tab, word);

      Transition::without_effects(with)
    }

    FilesEvent::Opened { tab, onto, row } => {
      let Ok(with) = with_onto(&state, *tab, onto.clone());

      Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(*row))])
    }

    FilesEvent::Entered { tab, name, at } => {
      let Ok(row) = first_thing(&state, *tab);

      let Ok(held) = walked(&state, *tab, std::slice::from_ref(name), Line(*at));

      let Ok(here) = here(&held, *tab);

      Transition::new(
        held,
        vec![
          Effect::Custom(FilesEffect::Replace(row)),
          Effect::Custom(FilesEffect::WantingPictures(here)),
        ],
      )
    }

    FilesEvent::Walked { tab, steps } => {
      let Ok(row) = first_thing(&state, *tab);

      let Ok(held) = walked(&state, *tab, steps, Line(row));

      let Ok(here) = here(&held, *tab);

      Transition::new(
        held,
        vec![
          Effect::Custom(FilesEffect::Replace(row)),
          Effect::Custom(FilesEffect::WantingPictures(here)),
        ],
      )
    }

    FilesEvent::Up { tab } => went_up(&state, *tab),

    FilesEvent::Copy(holding) => Transition::without_effects(Standing {
      holding: Some(holding.clone()),
      ..state
    }),

    FilesEvent::Paste => Transition::new(
      Standing {
        holding: None,
        ..state
      },
      vec![Effect::Custom(FilesEffect::Replace(LINE))],
    ),

    FilesEvent::Arrived { tab, names } => arrived(&state, *tab, names),

    FilesEvent::Viewed { tab, position } => viewed(state, *tab, position.clone()),

    FilesEvent::Back { tab } => back(&state, *tab),
  };

  Ok(turn)
}

fn changed_places(
  state: Standing,
  places: &[Place],
  previous: &[Option<u32>],
) -> Result<Standing, Never> {
  let Ok(mut changed) = Standing::of(places.to_vec());
  let retained: BTreeMap<_, _> = previous
    .iter()
    .enumerate()
    .filter_map(|(slot, former)| {
      let Ok(next) = console_core_number_conversion::fitted::<_, u32>(slot);
      former.map(|old| (old, next))
    })
    .collect();
  let removed: BTreeSet<_> = state
    .places
    .iter()
    .enumerate()
    .filter_map(|(slot, place)| {
      let Ok(former) = console_core_number_conversion::fitted::<_, u32>(slot);
      (!retained.contains_key(&former)).then_some(place.path.as_path())
    })
    .collect();

  for ((walk, destination, typed), prior) in changed
    .walks
    .iter_mut()
    .zip(&mut changed.onto)
    .zip(&mut changed.typed)
    .map(|((walk, destination), typed)| (walk, destination, typed))
    .zip(previous.iter().copied())
  {
    let former = match prior {
      Some(former) => former,
      None => continue,
    };
    let Ok(slot) = console_core_number_conversion::index(former);

    match (
      state.walks.get(slot),
      state.onto.get(slot),
      state.typed.get(slot),
    ) {
      (Some(saved_walk), Some(saved_destination), Some(saved_text)) => {
        walk.clone_from(saved_walk);
        destination.clone_from(saved_destination);
        typed.clone_from(saved_text);
      }
      _ => {}
    }
  }

  changed.stand_on = state
    .stand_on
    .and_then(|(tab, name)| retained.get(&tab).map(|next| (*next, name)));
  changed.viewports = state
    .viewports
    .into_iter()
    .filter_map(|(mut viewport, position)| {
      let next = retained.get(&viewport.tab)?;
      viewport.tab = *next;

      Some((viewport, position))
    })
    .collect();
  changed.holding = state.holding.filter(|holding| {
    holding
      .paths
      .iter()
      .all(|path| !path.ancestors().any(|ancestor| removed.contains(ancestor)))
  });
  changed.recalled = state.recalled;
  changed
    .recalled
    .tabs
    .retain(|path, _| !removed.contains(path.as_path()));
  changed.recalled.active = changed
    .recalled
    .active
    .filter(|path| !removed.contains(path.as_path()));

  Ok(changed)
}

fn viewport(state: &Standing, tab: u32) -> Result<Viewport, Never> {
  let Ok(folder) = here(state, tab);
  let Ok(onto) = onto(state, tab);
  let pane = match onto {
    Destination::Folder => {
      let Ok(word) = search_text(state, tab);
      Pane::Folder(word)
    }
    Destination::Here { .. } => Pane::Here,
    Destination::Ways { thing, .. } => Pane::Ways(thing.name),
    Destination::Programs { thing, use_, .. } => match use_ {
      ProgramUse::Edit => Pane::Editors(thing.name),
      ProgramUse::Open => Pane::Openers(thing.name),
    },
  };

  Ok(Viewport { tab, folder, pane })
}

pub(crate) fn position(state: &Standing, tab: u32) -> Result<Option<PagePosition>, Never> {
  let Ok(current) = viewport(state, tab);

  match state.viewports.get(&current) {
    Some(position) => return Ok(Some(position.clone())),
    None => {}
  }

  match &current.pane {
    Pane::Folder(word) => match word.as_str() {
      "" => {}
      _ => return Ok(None),
    },
    Pane::Here | Pane::Ways(_) | Pane::Editors(_) | Pane::Openers(_) => {
      return Ok(None);
    }
  }

  let Ok(slot) = console_core_number_conversion::index(tab);
  let position = state
    .places
    .get(slot)
    .and_then(|place| state.recalled.tabs.get(&place.path))
    .filter(|saved| saved.folder == current.folder)
    .map(|saved| saved.position.clone());

  Ok(position)
}

fn viewed(
  mut state: Standing,
  tab: u32,
  position: PagePosition,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  let place = {
    let optional_place = state.places.get(slot);

    match optional_place {
      Some(matched_place) => matched_place,
      ::core::option::Option::None => return Transition::without_effects(state),
    }
  };

  let Ok(current) = viewport(&state, tab);
  let remember = matches!(&current.pane, Pane::Folder(word) if word.is_empty());

  match ScrollPosition::from(remember) {
    ScrollPosition::Persisted => {}
    ScrollPosition::Temporary => {
      let _ = state.viewports.insert(current, position);
      return Transition::without_effects(state);
    }
  }

  let saved = Tab {
    folder: current.folder.clone(),
    position: position.clone(),
  };

  match SavedViewport::from(
    state.recalled.active.as_ref() == Some(&place.path)
      && state.recalled.tabs.get(&place.path) == Some(&saved),
  ) {
    SavedViewport::Current => {
      return Transition::without_effects(state);
    }
    SavedViewport::Changed => {}
  }

  let _ = state.viewports.insert(current, position);
  state.recalled.active = Some(place.path.clone());
  state.recalled.tabs.insert(place.path.clone(), saved);
  let Ok(encoded) = state.recalled.encode();
  let effects = encoded.map(|text| Effect::Custom(FilesEffect::Remember(text)));

  Transition::new(state, effects.into_iter().collect())
}

enum ScrollPosition {
  Persisted,
  Temporary,
}

impl From<bool> for ScrollPosition {
  fn from(persist: bool) -> Self {
    match persist {
      true => Self::Persisted,
      false => Self::Temporary,
    }
  }
}

enum SavedViewport {
  Current,
  Changed,
}

impl From<bool> for SavedViewport {
  fn from(already_saved: bool) -> Self {
    match already_saved {
      true => Self::Current,
      false => Self::Changed,
    }
  }
}

fn back(state: &Standing, tab: u32) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let word = search_text(state, tab)?;
  let onto = onto(state, tab)?;

  match (onto, word.trim().is_empty()) {
    (Destination::Folder, false) => {
      let with = with_typed(state, tab, "")?;

      Transition::new(
        with,
        vec![
          Effect::Custom(FilesEffect::ForgetTyping),
          Effect::Custom(FilesEffect::Replace(LINE)),
        ],
      )
    }

    (Destination::Folder, true) => {
      let at_top = at_top(state, tab)?;

      match at_top {
        Top::Yes => Transition::without_effects(state.clone()),
        Top::No => went_up(state, tab),
      }
    }

    (Destination::Here { from }, _) | (Destination::Ways { from, .. }, _) => {
      let with = with_onto(state, tab, Destination::Folder)?;

      Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(from))])
    }

    (Destination::Programs { thing, from, .. }, _) => {
      let with = with_onto(state, tab, Destination::Ways { thing, from })?;

      Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(WAYS_START))])
    }
  }
}

fn went_up(
  state: &Standing,
  tab: u32,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let mut walks = state.walks.clone();

  let Ok(slot) = console_core_number_conversion::index(tab);

  let walk = match walks.get_mut(slot) {
    Some(walk) => walk,
    None => return Transition::without_effects(state.clone()),
  };

  let back_to = walk.up()?;
  let held = Standing {
    walks,
    ..state.clone()
  };
  let here = here(&held, tab)?;

  match back_to {
    Some(back_to_2) => Transition::new(
      held,
      vec![
        Effect::Custom(FilesEffect::Replace(back_to_2)),
        Effect::Custom(FilesEffect::WantingPictures(here)),
      ],
    ),
    None => Transition::without_effects(held),
  }
}

fn arrived(
  state: &Standing,
  tab: u32,
  names: &[String],
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let asked = state.stand_on.clone();

  match asked {
    Some((at, name)) => match at.cmp(&tab) {
      core::cmp::Ordering::Equal => {
        let row = row_of(state, tab, &name, names)?;

        Transition::new(
          Standing {
            stand_on: None,
            ..state.clone()
          },
          vec![Effect::Custom(FilesEffect::Replace(row))],
        )
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        Transition::without_effects(state.clone())
      }
    },
    None => Transition::without_effects(state.clone()),
  }
}

fn walked(state: &Standing, tab: u32, steps: &[String], from: Line) -> Result<Standing, Never> {
  let mut walks = state.walks.clone();

  let Ok(slot) = console_core_number_conversion::index(tab);

  let walk = match walks.get_mut(slot) {
    Some(walk) => walk,
    None => return Ok(state.clone()),
  };

  for step in steps {
    walk.enter(step, from.0)?;
  }

  Ok(Standing {
    walks,
    ..state.clone()
  })
}

fn with_typed(state: &Standing, tab: u32, word: &str) -> Result<Standing, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  let typed = state
    .typed
    .iter()
    .enumerate()
    .map(|(at, was)| match at.cmp(&slot) {
      core::cmp::Ordering::Equal => word.to_string(),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => was.clone(),
    })
    .collect();

  Ok(Standing {
    typed,
    ..state.clone()
  })
}

fn with_onto(state: &Standing, tab: u32, onto: Destination) -> Result<Standing, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  let every = state
    .onto
    .iter()
    .enumerate()
    .map(|(at, was)| match at.cmp(&slot) {
      core::cmp::Ordering::Equal => onto.clone(),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => was.clone(),
    })
    .collect();

  Ok(Standing {
    onto: every,
    ..state.clone()
  })
}

pub fn here(state: &Standing, tab: u32) -> Result<PathBuf, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  let walk = match state.walks.get(slot) {
    Some(walk) => walk,
    None => return Ok(PathBuf::new()),
  };

  let here = walk.here()?;

  Ok(here.to_path_buf())
}

pub fn onto(state: &Standing, tab: u32) -> Result<Destination, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  Ok(match state.onto.get(slot).cloned() {
    Some(onto) => onto,
    None => Destination::Folder,
  })
}

pub fn search_text(state: &Standing, tab: u32) -> Result<String, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  Ok(match state.typed.get(slot).cloned() {
    Some(typed) => typed,
    None => NOTHING_TYPED.to_string(),
  })
}

fn opened(state: &Standing, tab: u32) -> Result<Option<(&Walk, &Place)>, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  Ok(state.walks.get(slot).zip(state.places.get(slot)))
}

pub fn called(state: &Standing, tab: u32) -> Result<String, Never> {
  let Ok(opened) = opened(state, tab);

  match opened {
    Some((walk, place)) => walk.called(&place.title),
    None => Ok(String::new()),
  }
}

pub fn above(state: &Standing, tab: u32) -> Result<Option<String>, Never> {
  let Ok(opened) = opened(state, tab);

  match opened {
    Some((walk, place)) => walk.above(&place.title),
    None => Ok(None),
  }
}

pub fn titles(state: &Standing) -> Result<Vec<String>, Never> {
  Ok(
    state
      .places
      .iter()
      .map(|place| place.title.clone())
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
  Yes,
  No,
}

pub fn at_top(state: &Standing, tab: u32) -> Result<Top, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  let walk = match state.walks.get(slot) {
    Some(walk) => walk,
    None => return Ok(Top::Yes),
  };

  let at_top = walk.at_top()?;

  Ok(match at_top {
    walk::Top::Yes => Top::Yes,
    walk::Top::No => Top::No,
  })
}

pub fn first_thing(state: &Standing, tab: u32) -> Result<u32, Never> {
  let above = above(state, tab)?;
  let below_top = above.is_some();

  Ok(
    LINE
      .saturating_add(2u32.saturating_mul(u32::from(below_top)))
      .saturating_add(u32::from(state.holding.is_some())),
  )
}

pub fn row_of(state: &Standing, tab: u32, name: &str, names: &[String]) -> Result<u32, Never> {
  let first = first_thing(state, tab)?;
  let Ok(at) = match names.iter().position(|held| held == name) {
    Some(at) => console_core_number_conversion::fitted::<_, u32>(at),
    None => Ok(THE_FIRST_ROW),
  };

  Ok(first.saturating_add(at))
}

pub fn closes(state: &Standing, tab: u32) -> Result<Closes, Never> {
  let onto = onto(state, tab)?;
  let typed = search_text(state, tab)?;

  match (onto, typed.trim().is_empty()) {
    (Destination::Folder, true) => {
      let at_top = at_top(state, tab)?;

      Ok(match at_top {
        Top::Yes => Closes::Yes,
        Top::No => Closes::No,
      })
    }
    (Destination::Folder, false)
    | (Destination::Here { .. }, _)
    | (Destination::Programs { .. }, _)
    | (Destination::Ways { .. }, _) => Ok(Closes::No),
  }
}

#[cfg(test)]
mod tests {

  use console_core_state_machine::{Trace, run_from};

  use crate::doing::Carrying;

  use super::*;

  fn places() -> Result<Vec<Place>, Never> {
    Ok(vec![
      Place {
        title: "Home".to_string(),
        path: PathBuf::from("/home/someone"),
      },
      Place {
        title: "Stick".to_string(),
        path: PathBuf::from("/run/media/stick"),
      },
    ])
  }

  fn standing() -> Result<Standing, Never> {
    let Ok(places) = places();

    Standing::of(places)
  }

  fn said(
    from: &Standing,
    heard: &[FilesEvent],
  ) -> Result<Trace<Standing, Event<FilesEvent>, Effect<FilesEffect>>, Never> {
    let events: Vec<Event<FilesEvent>> = heard.iter().cloned().map(Event::Custom).collect();

    run_from::<Files>(from.clone(), &events)
  }

  fn thing(name: &str) -> Result<Entry, Never> {
    Entry::file(name, 0)
  }

  #[test]
  fn removing_a_mount_does_not_move_another_drives_folder()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(mut before) = places();
    let Ok(other) = Place::new("Other", PathBuf::from("/mnt/other"));
    before.push(other.clone());
    let Ok(mut opened) = Standing::of(before);
    let Ok(walked) = Files::transition(
      opened,
      Event::Custom(FilesEvent::Walked {
        tab: 2,
        steps: vec!["Pictures".to_owned()],
      }),
    );
    opened = walked.state;
    let Ok(places) = places();
    let home = places.first().ok_or("home")?;
    let home_place = home.clone();
    let Ok(updated) = Files::transition(
      opened,
      Event::Custom(FilesEvent::Places {
        now: vec![home_place, other],
        previous: vec![Some(0), Some(2)],
      }),
    );
    assert_eq!(
      here(&updated.state, 1),
      Ok(PathBuf::from("/mnt/other/Pictures"))
    );

    Ok(())
  }

  #[test]
  fn each_tab_walks_on_its_own() {
    let Ok(standing) = standing();

    let Ok(after) = said(
      &standing,
      &[
        FilesEvent::Entered {
          tab: 0,
          name: "Music".to_string(),
          at: 3,
        },
        FilesEvent::Entered {
          tab: 1,
          name: "DCIM".to_string(),
          at: 3,
        },
      ],
    );

    assert_eq!(
      here(&after.state, 0),
      Ok(PathBuf::from("/home/someone/Music"))
    );
    assert_eq!(
      here(&after.state, 1),
      Ok(PathBuf::from("/run/media/stick/DCIM"))
    );
  }

  #[test]
  fn what_is_typed_in_one_tab_is_still_there_after_the_other_one() {
    let Ok(standing) = standing();

    let Ok(after) = said(
      &standing,
      &[
        FilesEvent::Typed {
          tab: 0,
          word: "beach".to_string(),
        },
        FilesEvent::Typed {
          tab: 1,
          word: "holiday".to_string(),
        },
      ],
    );

    let Ok(word) = search_text(&after.state, 0);

    assert_eq!(word, "beach");
    let Ok(typed) = search_text(&after.state, 1);

    assert_eq!(typed, "holiday");
  }

  #[test]
  fn going_up_puts_the_thumb_back_on_the_folder_it_came_out_of() {
    let Ok(standing) = standing();

    let Ok(down) = said(
      &standing,
      &[FilesEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 7,
      }],
    );
    let Ok(up) = said(&down.state, &[FilesEvent::Up { tab: 0 }]);

    assert_eq!(here(&up.state, 0), Ok(PathBuf::from("/home/someone")));

    let Ok(effects) = up.effects();

    assert_eq!(
      effects.first(),
      Some(&Effect::Custom(FilesEffect::Replace(7)))
    );
  }

  #[test]
  fn the_top_of_a_place_is_where_back_leaves_the_panel() {
    let Ok(start) = standing();

    assert_eq!(closes(&start, 0), Ok(Closes::Yes));

    let Ok(standing) = standing();

    let Ok(down) = said(
      &standing,
      &[FilesEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      }],
    );

    assert_eq!(closes(&down.state, 0), Ok(Closes::No));
  }

  #[test]
  fn back_out_of_a_thing_lands_on_the_row_it_was_opened_from() {
    let Ok(standing) = standing();
    let Ok(beach) = thing("beach.jpg");

    let Ok(opened) = said(
      &standing,
      &[FilesEvent::Opened {
        tab: 0,
        onto: Destination::Ways {
          thing: beach,
          from: 5,
        },
        row: WAYS_START,
      }],
    );

    assert_eq!(
      opened.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(WAYS_START))])
    );

    let Ok(out) = said(&opened.state, &[FilesEvent::Back { tab: 0 }]);

    assert_eq!(onto(&out.state, 0), Ok(Destination::Folder));
    assert_eq!(
      out.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(5))])
    );
  }

  #[test]
  fn a_detail_and_its_folder_keep_independent_scroll_positions() {
    let Ok(initial) = standing();
    let Ok(beach) = thing("beach.jpg");
    let folder_position = PagePosition {
      key: Some(beach.name.clone()),
      scroll: 373,
    };
    let detail_position = PagePosition {
      key: None,
      scroll: 121,
    };
    let detail = FilesEvent::Opened {
      tab: 0,
      onto: Destination::Ways {
        thing: beach,
        from: 8,
      },
      row: WAYS_START,
    };
    let Ok(out) = said(
      &initial,
      &[
        FilesEvent::Viewed {
          tab: 0,
          position: folder_position.clone(),
        },
        detail.clone(),
        FilesEvent::Viewed {
          tab: 0,
          position: detail_position.clone(),
        },
        FilesEvent::Back { tab: 0 },
      ],
    );
    assert_eq!(position(&out.state, 0), Ok(Some(folder_position)));
    assert_eq!(position(&out.state, 1), Ok(None));

    let Ok(back_in) = said(&out.state, &[detail]);
    assert_eq!(position(&back_in.state, 0), Ok(Some(detail_position)));
  }

  #[test]
  fn back_out_of_the_programs_goes_to_the_ways_and_not_to_the_folder() {
    let Ok(standing) = standing();
    let Ok(beach) = thing("beach.jpg");

    let Ok(opened) = said(
      &standing,
      &[FilesEvent::Opened {
        tab: 0,
        onto: Destination::Programs {
          thing: beach.clone(),
          from: 5,
          use_: ProgramUse::Edit,
        },
        row: 0,
      }],
    );

    let Ok(out) = said(&opened.state, &[FilesEvent::Back { tab: 0 }]);

    assert_eq!(
      onto(&out.state, 0),
      Ok(Destination::Ways {
        thing: beach,
        from: 5
      })
    );
  }

  #[test]
  fn what_is_carried_is_carried_between_tabs() {
    let holding = Holding {
      name: "song.opus".to_string(),
      paths: vec![PathBuf::from("/home/someone/Music/song.opus")],
      moving: Carrying::ToMove,
    };
    let Ok(standing) = standing();

    let Ok(after) = said(&standing, &[FilesEvent::Copy(holding.clone())]);

    assert_eq!(after.state.holding, Some(holding));

    let Ok(down) = said(&after.state, &[FilesEvent::Paste]);

    assert_eq!(down.state.holding, None);
    assert_eq!(
      down.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(LINE))])
    );
  }

  #[test]
  fn the_first_thing_moves_down_for_the_way_up_and_for_what_is_carried() {
    let Ok(top) = standing();

    assert_eq!(first_thing(&top, 0), Ok(LINE));

    let Ok(down) = said(
      &top,
      &[FilesEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      }],
    );

    assert_eq!(first_thing(&down.state, 0), Ok(LINE.saturating_add(2)));

    let Ok(carrying) = said(
      &down.state,
      &[FilesEvent::Copy(Holding {
        name: "else".to_string(),
        paths: vec![PathBuf::from("/somewhere/else")],
        moving: Carrying::ToCopy,
      })],
    );

    assert_eq!(first_thing(&carrying.state, 0), Ok(LINE.saturating_add(3)));
  }

  #[test]
  fn a_panel_opened_on_a_thing_stands_on_it_once_and_then_forgets() {
    let Ok(standing) = standing();
    let Ok(music) = said(
      &standing,
      &[FilesEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      }],
    );
    let asked = Standing {
      stand_on: Some((0, "song.opus".to_string())),
      ..music.state
    };
    let names = vec!["another.opus".to_string(), "song.opus".to_string()];

    let Ok(after) = said(
      &asked,
      &[FilesEvent::Arrived {
        tab: 0,
        names: names.clone(),
      }],
    );

    let Ok(first) = first_thing(&asked, 0);

    assert_eq!(
      after.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(
        first.saturating_add(1)
      ))])
    );
    assert_eq!(after.state.stand_on, None);

    let Ok(again) = said(&after.state, &[FilesEvent::Arrived { tab: 0, names }]);
    let Ok(effects) = again.effects();

    assert!(effects.is_empty());
  }

  #[test]
  fn arriving_in_a_tab_no_one_asked_for_stands_nowhere_and_keeps_the_asking() {
    let Ok(standing) = standing();
    let asked = Standing {
      stand_on: Some((1, "song.opus".to_string())),
      ..standing
    };
    let Ok(after) = said(
      &asked,
      &[FilesEvent::Arrived {
        tab: 0,
        names: Vec::new(),
      }],
    );
    let Ok(effects) = after.effects();

    assert!(effects.is_empty());
    assert_eq!(after.state.stand_on, asked.stand_on);
  }
}
