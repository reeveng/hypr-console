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

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::session::{Tab, View};
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_panel_user_interface::page::PagePosition;
use console_program_contract::{Effect, Event};

use crate::doing::{Holding, ProgramUse};
use crate::listing::Entry;
use crate::places::Place;
use crate::walk::{self, Walk};

pub mod search;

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
  pub(crate) searches: search::Searches,
  revision: u64,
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

impl Pane {
  fn scroll_position(&self) -> Result<ScrollPosition, Never> {
    Ok(match self {
      Self::Folder(word) => match word.as_str() {
        "" => ScrollPosition::Saved,
        _ => ScrollPosition::Temporary,
      },
      Self::Here | Self::Ways(_) | Self::Editors(_) | Self::Openers(_) => {
        ScrollPosition::Temporary
      }
    })
  }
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
      searches: search::Searches::default(),
      revision: 0,
      viewports: BTreeMap::new(),
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesEvent {
  Search(search::Request),
  Navigation(NavigationEvent),
  Listing(ListingEvent),
  Copy(Holding),
  Paste,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationEvent {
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
  Back {
    tab: u32,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingEvent {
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
  Arrived {
    tab: u32,
    names: Vec<String>,
  },
  Viewed {
    tab: u32,
    position: PagePosition,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesEffect {
  Find(search::Ticket),
  RefreshSearch,
  Replace(u32),
  WantingPictures(PathBuf),
  ForgetTyping,
  Remember { revision: u64, view: String },
}

pub(crate) fn session_updates(
  effects: Vec<Effect<FilesEffect>>,
) -> Result<impl Iterator<Item = (u64, String)>, Never> {
  Ok(effects.into_iter().flat_map(|effect| match effect {
    Effect::Custom(FilesEffect::Remember { revision, view }) => Some((revision, view)),
    Effect::Custom(
      FilesEffect::Find(_)
      | FilesEffect::RefreshSearch
      | FilesEffect::Replace(_)
      | FilesEffect::WantingPictures(_)
      | FilesEffect::ForgetTyping,
    )
    | Effect::Run(_)
    | Effect::Stream(_)
    | Effect::Fork(_)
    | Effect::Interrupt(_)
    | Effect::Prompt(_)
    | Effect::Spawn(_)
    | Effect::Subscribe(_)
    | Effect::Unsubscribe(_)
    | Effect::Write(_)
    | Effect::Notify(_)
    | Effect::Print(_)
    | Effect::Stop(_) => None,
  }))
}

impl EffectDependencies for FilesEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Find(_) => &[Service::FileSystem],
      Self::RefreshSearch => &[Service::Panels],
      Self::Remember { .. } => &[Service::Session, Service::FileSystem],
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

#[doc = "Owner = The Files actor owns the place list, navigation history and selection for each tab."]
#[doc = "Lifetime = 1 card session from the supplied opening view until the actor stops."]
#[doc = "Cost = 3 effects per navigation and at most 120 search results per tab."]
#[doc = "Failure = A refused search marks only its tab unavailable. Invalid destinations preserve selection."]
#[doc = "Recovery = A new listing or place update reconciles the stored viewports."]
#[doc = "Late events = Match tab and generation before publishing. Position writes reject superseded revisions."]
#[doc = "Authorize Initialize by the card owner -> none"]
#[doc = "Authorize Custom by the Files navigation and listing handlers -> Custom"]
#[doc = "Authorize Opened by the runtime -> none"]
#[doc = "Authorize Modified by the file monitor -> none"]
#[doc = "Authorize Tick by the clock -> none"]
#[doc = "Authorize Chosen by the prompt driver -> none"]
#[doc = "Authorize Replied by the command driver -> none"]
#[doc = "Authorize Written by the file driver -> none"]
#[doc = "Authorize Stopping by the runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
impl MultiEffectMachine for Files {
  type Input = Standing;
  type State = Standing;
  type Request = Event<FilesEvent>;
  type Effect = Effect<FilesEffect>;

  fn initialize(
    opening: &Standing,
    _previous: Option<Standing>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    Ok(opening.clone())
  }

  fn handle(
    state: Standing,
    event: Event<FilesEvent>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    let Ok(decided) = decide(state, event);

    decided.offered(effects)
  }
}

fn decide(
  state: Standing,
  event: Event<FilesEvent>,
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

  apply(state, heard)
}

fn apply(
  state: Standing,
  heard: FilesEvent,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  match heard {
    FilesEvent::Search(request) => state.search(request),
    FilesEvent::Navigation(request) => navigate(state, request),
    FilesEvent::Listing(request) => update_listing(state, request),
    FilesEvent::Copy(holding) => Transition::without_effects(Standing {
      holding: Some(holding),
      ..state
    }),
    FilesEvent::Paste => Transition::new(
      Standing {
        holding: None,
        ..state
      },
      vec![Effect::Custom(FilesEffect::Replace(LINE))],
    ),
  }
}

impl NavigationEvent {
  fn tab(&self) -> Result<u32, Never> {
    Ok(match self {
      NavigationEvent::Opened { tab, .. }
      | NavigationEvent::Entered { tab, .. }
      | NavigationEvent::Walked { tab, .. }
      | NavigationEvent::Up { tab }
      | NavigationEvent::Back { tab } => *tab,
    })
  }
}

fn navigate(
  mut state: Standing,
  request: NavigationEvent,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(owner) = request.tab();
  let Ok(()) = state.searches.invalidate(owner);

  match request {
    NavigationEvent::Opened { tab, onto, row } => {
      opened_turn(state, &onto, TabAt { tab, at: row })
    }
    NavigationEvent::Entered { tab, name, at } => entered_turn(state, &name, TabAt { tab, at }),
    NavigationEvent::Walked { tab, steps } => walked_turn(state, tab, &steps),
    NavigationEvent::Up { tab } => went_up(&state, tab),
    NavigationEvent::Back { tab } => back(&state, tab),
  }
}

fn update_listing(
  state: Standing,
  request: ListingEvent,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  match request {
    ListingEvent::Places { now, previous } => places_turn(state, &now, &previous),
    ListingEvent::Typed { tab, word } => typed_turn(state, tab, &word),
    ListingEvent::LookingFor { tab, word } => looking_turn(state, tab, &word),
    ListingEvent::Arrived { tab, names } => arrived(&state, tab, &names),
    ListingEvent::Viewed { tab, position } => viewed(state, tab, position),
  }
}

fn places_turn(
  state: Standing,
  now: &[Place],
  previous: &[Option<u32>],
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(updated) = changed_places(state, now, previous);

  Transition::without_effects(updated)
}

fn typed_turn(
  state: Standing,
  tab: u32,
  word: &str,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(typed) = search_text(&state, tab);

  match typed.as_str().cmp(word) {
    core::cmp::Ordering::Equal => Transition::without_effects(state),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      let Ok(with) = with_typed(&state, tab, word);
      Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(0))])
    }
  }
}

fn looking_turn(
  state: Standing,
  tab: u32,
  word: &str,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(with) = with_typed(&state, tab, word);

  Transition::without_effects(with)
}

struct TabAt {
  tab: u32,
  at: u32,
}

fn opened_turn(
  state: Standing,
  onto: &Destination,
  place: TabAt,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(with) = with_onto(&state, place.tab, onto.clone());

  Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(place.at))])
}

fn entered_turn(
  state: Standing,
  name: &str,
  place: TabAt,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(row) = first_thing(&state, place.tab);
  let named = name.to_string();
  let Ok(held) = walked(
    &state,
    place.tab,
    std::slice::from_ref(&named),
    Line(place.at),
  );
  opened_folder(
    held,
    TabAt {
      tab: place.tab,
      at: row,
    },
  )
}

fn walked_turn(
  state: Standing,
  tab: u32,
  steps: &[String],
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(row) = first_thing(&state, tab);
  let Ok(held) = walked(&state, tab, steps, Line(row));
  opened_folder(held, TabAt { tab, at: row })
}

fn opened_folder(
  held: Standing,
  TabAt { tab, at: row }: TabAt,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(here) = here(&held, tab);
  let mut effects = vec![
    Effect::Custom(FilesEffect::Replace(row)),
    Effect::Custom(FilesEffect::WantingPictures(here)),
  ];
  let Ok(view) = viewport(&held, tab);
  let Ok(scroll) = view.pane.scroll_position();

  match scroll {
    ScrollPosition::Temporary => return Transition::new(held, effects),
    ScrollPosition::Saved => {}
  }

  let Ok(last) = position(&held, tab);
  let at = match last {
    Some(saved) => saved,
    None => PagePosition {
      key: None,
      scroll: 0,
    },
  };
  let Ok(changed) = viewed(held, tab, at);
  effects.extend(changed.effects);
  Transition::new(changed.state, effects)
}

fn changed_places(
  state: Standing,
  places: &[Place],
  previous: &[Option<u32>],
) -> Result<Standing, Never> {
  let Ok(mut changed) = Standing::of(places.to_vec());
  changed.searches = state.searches;
  let Ok(()) = changed.searches.reset();
  let retained: BTreeMap<_, _> = previous
    .iter()
    .enumerate()
    .flat_map(|(slot, former)| {
      let Ok(next) = console_core_number_conversion::fitted::<_, u32>(slot);
      former.map(|old| (old, next))
    })
    .collect();
  let removed: BTreeSet<_> = state
    .places
    .iter()
    .enumerate()
    .flat_map(|(slot, place)| {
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
  let Ok(viewports) = kept_viewports(state.viewports, &retained);
  changed.viewports = viewports;
  changed.holding = state.holding.reject(|holding| {
    !holding
      .paths
      .iter()
      .all(|path| !path.ancestors().any(|ancestor| removed.contains(ancestor)))
  });
  changed.revision = state.revision;
  changed.recalled = state.recalled;
  changed
    .recalled
    .tabs
    .retain(|path, _| !removed.contains(path.as_path()));
  changed.recalled.active = changed
    .recalled
    .active
    .reject(|path| removed.contains(path.as_path()));

  Ok(changed)
}

fn kept_viewports(
  viewports: BTreeMap<Viewport, PagePosition>,
  retained: &BTreeMap<u32, u32>,
) -> Result<BTreeMap<Viewport, PagePosition>, Never> {
  Ok(
    viewports
      .into_iter()
      .flat_map(
        |(mut viewport, position)| match retained.get(&viewport.tab) {
          Some(next) => {
            viewport.tab = *next;

            Some((viewport, position))
          }
          None => None,
        },
      )
      .collect(),
  )
}

fn viewport(state: &Standing, tab: u32) -> Result<Viewport, Never> {
  let Ok(folder) = here(state, tab);
  let Ok(onto) = onto(state, tab);
  let Ok(pane) = pane_of(state, tab, onto);

  Ok(Viewport { tab, folder, pane })
}

fn pane_of(state: &Standing, tab: u32, onto: Destination) -> Result<Pane, Never> {
  Ok(match onto {
    Destination::Folder => {
      let Ok(word) = search_text(state, tab);

      Pane::Folder(word)
    }
    Destination::Here { .. } => Pane::Here,
    Destination::Ways { thing, .. } => Pane::Ways(thing.name),
    Destination::Programs { thing, use_, .. } => {
      let Ok(pane) = program_pane(thing.name, use_);

      pane
    }
  })
}

fn program_pane(name: String, use_: ProgramUse) -> Result<Pane, Never> {
  Ok(match use_ {
    ProgramUse::Edit => Pane::Editors(name),
    ProgramUse::Open => Pane::Openers(name),
  })
}

pub(crate) fn position(state: &Standing, tab: u32) -> Result<Option<PagePosition>, Never> {
  let Ok(current) = viewport(state, tab);

  match state.viewports.get(&current) {
    Some(position) => Ok(Some(position.clone())),
    None => remembered(state, tab, &current),
  }
}

fn remembered(
  state: &Standing,
  tab: u32,
  current: &Viewport,
) -> Result<Option<PagePosition>, Never> {
  match &current.pane {
    Pane::Folder(word) => match word.as_str() {
      "" => stored_position(state, tab, &current.folder),
      _ => Ok(None),
    },
    Pane::Here | Pane::Ways(_) | Pane::Editors(_) | Pane::Openers(_) => Ok(None),
  }
}

fn stored_position(
  state: &Standing,
  tab: u32,
  folder: &Path,
) -> Result<Option<PagePosition>, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  Ok(
    state
      .places
      .get(slot)
      .and_then(|place| state.recalled.tabs.get(&place.path))
      .reject(|saved| saved.folder != folder)
      .map(|saved| saved.position.clone()),
  )
}

fn viewed(
  state: Standing,
  tab: u32,
  position: PagePosition,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);
  let path = match state.places.get(slot) {
    Some(place) => place.path.clone(),
    None => return Transition::without_effects(state),
  };
  let Ok(current) = viewport(&state, tab);

  store_view(state, path, current, position)
}

fn store_view(
  mut state: Standing,
  path: PathBuf,
  current: Viewport,
  position: PagePosition,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let Ok(scroll) = current.pane.scroll_position();

  match scroll {
    ScrollPosition::Saved => keep_saved(state, path, current, position),
    ScrollPosition::Temporary => {
      let _ = state.viewports.insert(current, position);

      Transition::without_effects(state)
    }
  }
}

fn keep_saved(
  mut state: Standing,
  path: PathBuf,
  current: Viewport,
  position: PagePosition,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let saved = Tab {
    folder: current.folder.clone(),
    position: position.clone(),
  };
  let Ok(same) = saved_view(&state, &path, &saved);

  match same {
    SavedViewport::Current => Transition::without_effects(state),
    SavedViewport::Modified => {
      let _ = state.viewports.insert(current, position);
      state.recalled.active = Some(path.clone());
      state.recalled.tabs.insert(path, saved);
      let Ok(encoded) = state.recalled.encode();
      state.revision = state.revision.within_limits_add(1);
      let effects = encoded.map(|view| {
        Effect::Custom(FilesEffect::Remember {
          revision: state.revision,
          view,
        })
      });

      Transition::new(state, effects.into_iter().collect())
    }
  }
}

fn saved_view(state: &Standing, path: &Path, saved: &Tab) -> Result<SavedViewport, Never> {
  match state.revision {
    0 => return Ok(SavedViewport::Modified),
    1.. => {}
  }

  Ok(SavedViewport::from(
    (
      state.recalled.active.as_deref(),
      state.recalled.tabs.get(path),
    ) == (Some(path), Some(saved)),
  ))
}

enum ScrollPosition {
  Saved,
  Temporary,
}

enum SavedViewport {
  Current,
  Modified,
}

impl From<bool> for SavedViewport {
  fn from(already_saved: bool) -> Self {
    match already_saved {
      true => Self::Current,
      false => Self::Modified,
    }
  }
}

fn back(state: &Standing, tab: u32) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let word = search_text(state, tab)?;
  let onto = onto(state, tab)?;

  retreat(state, tab, onto, EmptyWord::from(word.trim().is_empty()))
}

fn retreat(
  state: &Standing,
  tab: u32,
  onto: Destination,
  word: EmptyWord,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  match (onto, word) {
    (Destination::Folder, EmptyWord::No) => clear_search(state, tab),
    (Destination::Folder, EmptyWord::Yes) => climb_or_stay(state, tab),
    (Destination::Here { from }, EmptyWord::Yes | EmptyWord::No)
    | (Destination::Ways { from, .. }, EmptyWord::Yes | EmptyWord::No) => {
      folder_from(state, TabAt { tab, at: from })
    }
    (Destination::Programs { thing, from, .. }, EmptyWord::Yes | EmptyWord::No) => {
      ways_from(state, thing, TabAt { tab, at: from })
    }
  }
}

fn clear_search(
  state: &Standing,
  tab: u32,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let with = with_typed(state, tab, "")?;

  Transition::new(
    with,
    vec![
      Effect::Custom(FilesEffect::ForgetTyping),
      Effect::Custom(FilesEffect::Replace(LINE)),
    ],
  )
}

fn climb_or_stay(
  state: &Standing,
  tab: u32,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let at_top = at_top(state, tab)?;

  match at_top {
    Top::Yes => Transition::without_effects(state.clone()),
    Top::No => went_up(state, tab),
  }
}

fn folder_from(
  state: &Standing,
  place: TabAt,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let with = with_onto(state, place.tab, Destination::Folder)?;

  Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(place.at))])
}

fn ways_from(
  state: &Standing,
  thing: Entry,
  place: TabAt,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let with = with_onto(
    state,
    place.tab,
    Destination::Ways {
      thing,
      from: place.at,
    },
  )?;

  Transition::new(with, vec![Effect::Custom(FilesEffect::Replace(WAYS_START))])
}

enum EmptyWord {
  Yes,
  No,
}

impl From<bool> for EmptyWord {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn went_up(
  state: &Standing,
  tab: u32,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let mut walks = state.walks.clone();
  let Ok(back_to) = climbed(&mut walks, tab);

  match back_to {
    Climbed::Missing => Transition::without_effects(state.clone()),
    Climbed::At(row) => risen(state, walks, tab, row),
  }
}

enum Climbed {
  Missing,
  At(Option<u32>),
}

fn climbed(walks: &mut [Walk], tab: u32) -> Result<Climbed, Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);
  let walk = match walks.get_mut(slot) {
    Some(walk) => walk,
    None => return Ok(Climbed::Missing),
  };
  let back_to = walk.up()?;

  Ok(Climbed::At(back_to))
}

fn risen(
  state: &Standing,
  walks: Vec<Walk>,
  tab: u32,
  back_to: Option<u32>,
) -> Result<Transition<Standing, Effect<FilesEffect>>, Never> {
  let held = Standing {
    walks,
    ..state.clone()
  };

  match back_to {
    Some(row) => opened_folder(held, TabAt { tab, at: row }),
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

fn replace_tab<T>(values: &mut [T], tab: u32, replacement: T) -> Result<(), Never> {
  let Ok(slot) = console_core_number_conversion::index(tab);

  match values.get_mut(slot) {
    Some(current) => *current = replacement,
    None => {}
  }

  Ok(())
}

fn with_typed(state: &Standing, tab: u32, word: &str) -> Result<Standing, Never> {
  let mut next = state.clone();
  let Ok(()) = next.searches.invalidate(tab);
  let Ok(()) = replace_tab(&mut next.typed, tab, word.to_owned());
  Ok(next)
}

fn with_onto(state: &Standing, tab: u32, onto: Destination) -> Result<Standing, Never> {
  let mut next = state.clone();
  let Ok(()) = replace_tab(&mut next.onto, tab, onto);
  Ok(next)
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
      .within_limits_add(2u32.within_limits_multiply(u32::from(below_top)))
      .within_limits_add(u32::from(state.holding.is_some())),
  )
}

pub fn row_of(state: &Standing, tab: u32, name: &str, names: &[String]) -> Result<u32, Never> {
  let first = first_thing(state, tab)?;
  let Ok(at) = match names.iter().position(|held| held == name) {
    Some(at) => console_core_number_conversion::fitted::<_, u32>(at),
    None => Ok(THE_FIRST_ROW),
  };

  Ok(first.within_limits_add(at))
}

pub fn closes(state: &Standing, tab: u32) -> Result<Closes, Never> {
  let onto = onto(state, tab)?;
  let typed = search_text(state, tab)?;

  closed(state, tab, onto, EmptyWord::from(typed.trim().is_empty()))
}

fn closed(
  state: &Standing,
  tab: u32,
  onto: Destination,
  word: EmptyWord,
) -> Result<Closes, Never> {
  match (onto, word) {
    (Destination::Folder, EmptyWord::Yes) => {
      let at_top = at_top(state, tab)?;

      Ok(match at_top {
        Top::Yes => Closes::Yes,
        Top::No => Closes::No,
      })
    }
    (Destination::Folder, EmptyWord::No)
    | (Destination::Here { .. }, EmptyWord::Yes | EmptyWord::No)
    | (Destination::Programs { .. }, EmptyWord::Yes | EmptyWord::No)
    | (Destination::Ways { .. }, EmptyWord::Yes | EmptyWord::No) => Ok(Closes::No),
  }
}

#[cfg(test)]
mod tests {

  use console_core_arithmetic::WithinLimitsAdd;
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
  fn search_progress_survives_redraws_but_never_a_replacement()
  -> Result<(), Box<dyn std::error::Error>> {
    use search::{Request, View};
    let Ok(start) = standing();
    let typed = |word: &str| {
      FilesEvent::Listing(ListingEvent::Typed {
        tab: 0,
        word: word.to_owned(),
      })
    };
    let Ok(owner) = start.searches.page(0);
    let read = FilesEvent::Search(Request::Read(owner));
    let Ok(first) = said(&start, &[typed("note"), read.clone()]);
    let Ok(pending) = first.state.searches.ticket(0);
    let ticket = pending.ok_or("no worker")?;
    let Ok(file) = thing("notes.txt");
    let found = crate::looking::Found {
      thing: file,
      within: PathBuf::new(),
    };
    let batch = FilesEvent::Search(Request::Append {
      ticket,
      offset: 0,
      rows: vec![found.clone()],
    });
    let Ok(visible) = said(&first.state, &[batch.clone(), batch.clone(), read.clone()]);
    assert!(
      matches!(visible.state.searches.view(0), Ok(View::Searching(rows)) if rows == [found.clone()])
    );
    assert_eq!(
      visible.effects(),
      Ok(vec![Effect::Custom(FilesEffect::RefreshSearch)])
    );
    let Ok(retry) = said(&visible.state, &[typed(""), typed("note"), read]);
    let Ok(retried) = retry.state.searches.ticket(0);
    let replacement = retried.ok_or("no replacement")?;
    assert_ne!(replacement, ticket);
    let late = FilesEvent::Search(Request::Finished(ticket, vec![found]));
    let Ok(ignored) = said(
      &retry.state,
      &[batch, late, FilesEvent::Search(Request::Failed(ticket))],
    );
    assert_eq!(ignored.effects(), Ok(Vec::new()));
    assert!(
      matches!(ignored.state.searches.view(0), Ok(View::Searching(rows)) if rows.is_empty())
    );
    let final_reply = FilesEvent::Search(Request::Finished(replacement, Vec::new()));
    let Ok(done) = said(&ignored.state, &[final_reply.clone(), final_reply]);
    assert_eq!(
      done.effects(),
      Ok(vec![Effect::Custom(FilesEffect::RefreshSearch)])
    );
    assert!(matches!(done.state.searches.view(0), Ok(View::Ready(rows)) if rows.is_empty()));
    Ok(())
  }

  #[test]
  fn search_refusal_and_mount_replacement_retire_their_own_tickets()
  -> Result<(), Box<dyn std::error::Error>> {
    use search::{Request, View};
    let Ok(start) = standing();
    let Ok(owner) = start.searches.page(1);
    let read = FilesEvent::Search(Request::Read(owner));
    let typed = FilesEvent::Listing(ListingEvent::Typed {
      tab: 1,
      word: "file".to_owned(),
    });
    let Ok(first) = said(&start, &[typed.clone(), read.clone()]);
    let Ok(pending) = first.state.searches.ticket(1);
    let ticket = pending.ok_or("missing search")?;
    let Ok(failed) = said(&first.state, &[FilesEvent::Search(Request::Failed(ticket))]);
    assert!(matches!(
      failed.state.searches.view(1),
      Ok(View::Unavailable)
    ));
    let Ok(now) = places();
    let mounts = FilesEvent::Listing(ListingEvent::Places {
      now,
      previous: vec![Some(0), None],
    });
    let Ok(remounted) = said(&failed.state, &[mounts, typed, read]);
    assert_eq!(remounted.state.searches.ticket(1), Ok(None));
    assert!(matches!(remounted.state.snapshot(owner), Ok(None)));
    let Ok(new_owner) = remounted.state.searches.page(1);
    let Ok(replaced) = said(
      &remounted.state,
      &[FilesEvent::Search(Request::Read(new_owner))],
    );
    let Ok(next) = replaced.state.searches.ticket(1);
    let active = next.ok_or("missing new search")?;
    assert_ne!(active, ticket);
    let Ok(stale) = said(
      &replaced.state,
      &[
        FilesEvent::Search(Request::Failed(ticket)),
        FilesEvent::Search(Request::Invalidate(owner)),
      ],
    );
    assert_eq!(stale.effects(), Ok(Vec::new()));
    assert_eq!(stale.state.searches.ticket(1), Ok(Some(active)));
    let back = FilesEvent::Navigation(NavigationEvent::Back { tab: 1 });
    let Ok(left) = said(&stale.state, &[back]);
    assert_eq!(left.state.searches.ticket(1), Ok(None));
    Ok(())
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
      Event::Custom(FilesEvent::Navigation(NavigationEvent::Walked {
        tab: 2,
        steps: vec!["Pictures".to_owned()],
      })),
    );
    opened = walked.state;
    let Ok(places) = places();
    let home = places.first().ok_or("home")?;
    let home_place = home.clone();
    let Ok(updated) = Files::transition(
      opened,
      Event::Custom(FilesEvent::Listing(ListingEvent::Places {
        now: vec![home_place, other],
        previous: vec![Some(0), Some(2)],
      })),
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
        FilesEvent::Navigation(NavigationEvent::Entered {
          tab: 0,
          name: "Music".to_string(),
          at: 3,
        }),
        FilesEvent::Navigation(NavigationEvent::Entered {
          tab: 1,
          name: "DCIM".to_string(),
          at: 3,
        }),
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
  fn navigation_and_scroll_share_one_revision_sequence_without_search_or_command_text()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(start) = standing();
    let Ok(changed) = said(
      &start,
      &[
        FilesEvent::Navigation(NavigationEvent::Entered {
          tab: 0,
          name: "Music".to_owned(),
          at: 1,
        }),
        FilesEvent::Listing(ListingEvent::Viewed {
          tab: 0,
          position: PagePosition {
            key: Some("private-command".to_owned()),
            scroll: 20,
          },
        }),
        FilesEvent::Listing(ListingEvent::Typed {
          tab: 0,
          word: "private-search".to_owned(),
        }),
        FilesEvent::Listing(ListingEvent::Viewed {
          tab: 0,
          position: PagePosition {
            key: Some("private-result".to_owned()),
            scroll: 40,
          },
        }),
      ],
    );
    let Ok(effects) = changed.effects();
    let Ok(updates) = session_updates(effects);
    let captures: Vec<_> = updates.collect();

    let (first, last) = match captures.as_slice() {
      [(1, initial), (2, latest)] => (initial, latest),
      _ => {
        return Err(Box::<dyn std::error::Error>::from(
          "unexpected recovery revisions",
        ));
      }
    };

    assert!(first.contains("Music"));
    assert!(!last.contains("private"));
    let Ok(decoded) = View::decode(last);
    let restored = decoded.ok_or("invalid recovery position")?;
    let tab = restored
      .tabs
      .get(Path::new("/home/someone"))
      .ok_or("missing tab")?;
    assert_eq!(tab.folder, Path::new("/home/someone/Music"));
    assert_eq!(tab.position.scroll, 20);
    assert_eq!(tab.position.key, None);
    Ok(())
  }

  #[test]
  fn what_is_typed_in_one_tab_is_still_there_after_the_other_one() {
    let Ok(standing) = standing();

    let Ok(after) = said(
      &standing,
      &[
        FilesEvent::Listing(ListingEvent::Typed {
          tab: 0,
          word: "beach".to_string(),
        }),
        FilesEvent::Listing(ListingEvent::Typed {
          tab: 1,
          word: "holiday".to_string(),
        }),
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
      &[FilesEvent::Navigation(NavigationEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 7,
      })],
    );
    let Ok(up) = said(
      &down.state,
      &[FilesEvent::Navigation(NavigationEvent::Up { tab: 0 })],
    );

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
      &[FilesEvent::Navigation(NavigationEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      })],
    );

    assert_eq!(closes(&down.state, 0), Ok(Closes::No));
  }

  #[test]
  fn back_out_of_a_thing_lands_on_the_row_it_was_opened_from() {
    let Ok(standing) = standing();
    let Ok(beach) = thing("beach.jpg");

    let Ok(opened) = said(
      &standing,
      &[FilesEvent::Navigation(NavigationEvent::Opened {
        tab: 0,
        onto: Destination::Ways {
          thing: beach,
          from: 5,
        },
        row: WAYS_START,
      })],
    );

    assert_eq!(
      opened.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(WAYS_START))])
    );

    let Ok(out) = said(
      &opened.state,
      &[FilesEvent::Navigation(NavigationEvent::Back { tab: 0 })],
    );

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
    let detail = FilesEvent::Navigation(NavigationEvent::Opened {
      tab: 0,
      onto: Destination::Ways {
        thing: beach,
        from: 8,
      },
      row: WAYS_START,
    });
    let Ok(out) = said(
      &initial,
      &[
        FilesEvent::Listing(ListingEvent::Viewed {
          tab: 0,
          position: folder_position.clone(),
        }),
        detail.clone(),
        FilesEvent::Listing(ListingEvent::Viewed {
          tab: 0,
          position: detail_position.clone(),
        }),
        FilesEvent::Navigation(NavigationEvent::Back { tab: 0 }),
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
      &[FilesEvent::Navigation(NavigationEvent::Opened {
        tab: 0,
        onto: Destination::Programs {
          thing: beach.clone(),
          from: 5,
          use_: ProgramUse::Edit,
        },
        row: 0,
      })],
    );

    let Ok(out) = said(
      &opened.state,
      &[FilesEvent::Navigation(NavigationEvent::Back { tab: 0 })],
    );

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
      &[FilesEvent::Navigation(NavigationEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      })],
    );

    assert_eq!(first_thing(&down.state, 0), Ok(LINE.within_limits_add(2)));

    let Ok(carrying) = said(
      &down.state,
      &[FilesEvent::Copy(Holding {
        name: "else".to_string(),
        paths: vec![PathBuf::from("/somewhere/else")],
        moving: Carrying::ToCopy,
      })],
    );

    assert_eq!(
      first_thing(&carrying.state, 0),
      Ok(LINE.within_limits_add(3))
    );
  }

  #[test]
  fn a_panel_opened_on_a_thing_stands_on_it_once_and_then_forgets() {
    let Ok(standing) = standing();
    let Ok(music) = said(
      &standing,
      &[FilesEvent::Navigation(NavigationEvent::Entered {
        tab: 0,
        name: "Music".to_string(),
        at: 3,
      })],
    );
    let asked = Standing {
      stand_on: Some((0, "song.opus".to_string())),
      ..music.state
    };
    let names = vec!["another.opus".to_string(), "song.opus".to_string()];

    let Ok(after) = said(
      &asked,
      &[FilesEvent::Listing(ListingEvent::Arrived {
        tab: 0,
        names: names.clone(),
      })],
    );

    let Ok(first) = first_thing(&asked, 0);

    assert_eq!(
      after.effects(),
      Ok(vec![Effect::Custom(FilesEffect::Replace(
        first.within_limits_add(1)
      ))])
    );
    assert_eq!(after.state.stand_on, None);

    let Ok(again) = said(
      &after.state,
      &[FilesEvent::Listing(ListingEvent::Arrived { tab: 0, names })],
    );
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
      &[FilesEvent::Listing(ListingEvent::Arrived {
        tab: 0,
        names: Vec::new(),
      })],
    );
    let Ok(effects) = after.effects();

    assert!(effects.is_empty());
    assert_eq!(after.state.stand_on, asked.stand_on);
  }
}
