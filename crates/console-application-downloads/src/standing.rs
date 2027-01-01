//! Where each tab is standing, and what a press on it decides.
//!
//! Two tabs over one search, so everything here is per tab: what is typed in
//! the box, which word a search is still out for, and whether the tab is
//! showing the list or the card of ways to take one thing. A tab is not a mode
//! of the panel -- someone can type in Audio, turn to Video, and come back to
//! a box that still says what they wrote.
//!
//! Each tab numbers its searches. The reply must match the active number
//! before a result is drawn or saved. Starting a search cancels the previous
//! attempt, including when both attempts asked for the same word.
//!
//! Nothing slow is decided here. Looking and fetching are two other programs
//! and this says only when to start one, which is why a thing already in the
//! folder is a note and not a fetch: the check is cheap, and a second copy
//! arriving under a different name is the fault it prevents.

use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_operation_slots::{InsertError, LatestOperation};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::background_job::{Action, Media, Pausable, Work};

use crate::getting::Have;
use crate::looking::{Found, Looked};
use crate::rows::{LINE, WAYS_START};
use crate::store::Kind;

pub const FIND: InternalProgram = InternalProgram::DownloadsFind;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Destination {
  #[default]
  List,
  Ways {
    found: Found,
    from: u32,
  },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tab {
  pub typed: String,
  pub(crate) search: LatestOperation<Search>,
  pub result: Option<Looked>,
  pub onto: Destination,
}

impl Tab {
  pub fn asking(&self) -> Result<Option<&Search>, Never> {
    let Ok(pending) = self.search.pending();
    Ok(pending)
  }

  fn cancellation(&self, tab: u32) -> Result<Option<DownloadsEffect>, Never> {
    let Ok(pending) = self.asking();
    Ok(pending.map(|query| DownloadsEffect::Cancel { tab, id: query.id }))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SearchId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
  pub id: SearchId,
  pub word: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
  pub tabs: Vec<Tab>,
}

impl Default for Standing {
  fn default() -> Self {
    Standing {
      tabs: Kind::ALL.iter().map(|_| Tab::default()).collect(),
    }
  }
}

impl Standing {
  pub fn at(&self, tab: u32) -> Result<Tab, Never> {
    let Ok(tab_2) = console_core_number_conversion::index(tab);

    Ok(match self.tabs.get(tab_2).cloned() {
      Some(tab_3) => tab_3,
      None => Tab::default(),
    })
  }

  fn with(&self, tab: u32, held: Tab) -> Result<Self, Never> {
    let Ok(tab_2) = console_core_number_conversion::index(tab);
    let tabs = self
      .tabs
      .iter()
      .enumerate()
      .map(|(at, was)| match at.cmp(&tab_2) {
        core::cmp::Ordering::Equal => held.clone(),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => was.clone(),
      })
      .collect();

    Ok(Standing { tabs })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadsEvent {
  Typed {
    tab: u32,
    word: String,
  },
  LookFor {
    tab: u32,
    kind: Kind,
  },
  Landed {
    tab: u32,
    id: SearchId,
    result: Result<Looked, SearchFailure>,
  },
  Offered {
    tab: u32,
    found: Found,
    from: u32,
  },
  Chose {
    tab: u32,
    kind: Kind,
    found: Found,
    have: Have,
    into: String,
  },
  Back {
    tab: u32,
  },
}

enum Input<'a> {
  Query(Query<'a>),
  Browse(Browse<'a>),
}

enum Query<'a> {
  Typed {
    tab: &'a u32,
    word: &'a String,
  },
  LookFor {
    tab: &'a u32,
    kind: &'a Kind,
  },
  Landed {
    tab: &'a u32,
    id: &'a SearchId,
    result: &'a Result<Looked, SearchFailure>,
  },
}

enum Browse<'a> {
  Offered {
    tab: &'a u32,
    found: &'a Found,
    from: &'a u32,
  },
  Chose {
    tab: &'a u32,
    kind: &'a Kind,
    found: &'a Found,
    have: &'a Have,
    into: &'a String,
  },
  Back {
    tab: &'a u32,
  },
}

impl<'a> From<&'a DownloadsEvent> for Input<'a> {
  fn from(message: &'a DownloadsEvent) -> Self {
    match message {
      DownloadsEvent::Typed { tab, word } => Self::Query(Query::Typed { tab, word }),
      DownloadsEvent::LookFor { tab, kind } => Self::Query(Query::LookFor { tab, kind }),
      DownloadsEvent::Landed { tab, id, result } => {
        Self::Query(Query::Landed { tab, id, result })
      }
      DownloadsEvent::Offered { tab, found, from } => {
        Self::Browse(Browse::Offered { tab, found, from })
      }
      DownloadsEvent::Chose {
        tab,
        kind,
        found,
        have,
        into,
      } => Self::Browse(Browse::Chose {
        tab,
        kind,
        found,
        have,
        into,
      }),
      DownloadsEvent::Back { tab } => Self::Browse(Browse::Back { tab }),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadsEffect {
  Replace(u32),
  Refresh,
  Notify(String),
  ForgetTyping,
  Search { tab: u32, kind: Kind, query: Search },
  Cancel { tab: u32, id: SearchId },
  Retain(Looked),
  Background(Action),
}

pub(crate) enum Output<'a> {
  Feedback(Feedback<'a>),
  SearchWork,
  Transfer(Transfer<'a>),
}

pub(crate) enum Feedback<'a> {
  Replace(&'a u32),
  Refresh,
  Notify(&'a String),
  ForgetTyping,
}

pub(crate) enum Transfer<'a> {
  Background(&'a Action),
}

impl<'a> From<&'a DownloadsEffect> for Output<'a> {
  fn from(message: &'a DownloadsEffect) -> Self {
    match message {
      DownloadsEffect::Replace(row) => Self::Feedback(Feedback::Replace(row)),
      DownloadsEffect::Refresh => Self::Feedback(Feedback::Refresh),
      DownloadsEffect::Notify(message) => Self::Feedback(Feedback::Notify(message)),
      DownloadsEffect::ForgetTyping => Self::Feedback(Feedback::ForgetTyping),
      DownloadsEffect::Search { .. }
      | DownloadsEffect::Cancel { .. }
      | DownloadsEffect::Retain(_) => Self::SearchWork,
      DownloadsEffect::Background(action) => Self::Transfer(Transfer::Background(action)),
    }
  }
}

impl EffectDependencies for DownloadsEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Notify(_) => &[Service::Notifications],
      Self::Replace(_) | Self::Refresh | Self::ForgetTyping => &[Service::Panels],
      Self::Search { .. } => &[Service::Process, Service::Panels],
      Self::Cancel { .. } => &[Service::Process],
      Self::Retain(_) => &[Service::FileSystem],
      Self::Background(_) => &[Service::FileSystem, Service::Process],
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchFailure {
  Process(String),
  InvalidReply,
}

impl std::fmt::Display for SearchFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      SearchFailure::Process(detail) => write!(to, "Search failed: {detail}"),
      SearchFailure::InvalidReply => write!(to, "The search returned an unreadable result"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
  Yes,
  No,
}

pub struct Downloads;

#[doc = "Owner = Downloads card"]
#[doc = "Lifetime = 1 card session"]
#[doc = "Cost = 1 active search per tab"]
#[doc = "Failure = A failed current search records its message for the tab."]
#[doc = "Recovery = Retry with a fresh identifier or clear the search."]
#[doc = "Late events = A completion can retain results only after consuming the matching tab and search identifier."]
#[doc = "Authorize Initialize by card -> none"]
#[doc = "Authorize Typed by search editor -> Replace"]
#[doc = "Authorize LookFor by search control -> Refresh, Cancel, Search, Notify"]
#[doc = "Authorize Landed by search worker -> Refresh, Retain"]
#[doc = "Authorize Offered by result row -> Replace"]
#[doc = "Authorize Chose by download control -> Notify, Background, Replace"]
#[doc = "Authorize Back by tab navigation -> Cancel, ForgetTyping, Replace"]
impl MultiEffectMachine for Downloads {
  type Input = ();
  type State = Standing;
  type Request = DownloadsEvent;
  type Effect = DownloadsEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Standing>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    let Ok(opening) = Transition::without_effects(Standing::default());

    opening.offered(effects)
  }

  fn handle(
    state: Standing,
    event: DownloadsEvent,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Standing, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn decide(
  state: &Standing,
  event: &DownloadsEvent,
) -> Result<Transition<Standing, DownloadsEffect>, Never> {
  match Input::from(event) {
    Input::Query(query) => search(state, query),
    Input::Browse(selection) => browse(state, selection),
  }
}

type Turn = Transition<Standing, DownloadsEffect>;

fn search(state: &Standing, query: Query<'_>) -> Result<Turn, Never> {
  match query {
    Query::Typed { tab, word } => {
      let Ok(held) = state.at(*tab);

      match held.typed.cmp(word) {
        core::cmp::Ordering::Equal => Transition::without_effects(state.clone()),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          let Ok(with) = state.with(
            *tab,
            Tab {
              typed: word.clone(),
              ..held
            },
          );

          Transition::new(with, vec![DownloadsEffect::Replace(0)])
        }
      }
    }

    Query::LookFor { tab, kind } => turning_with_kind(state, tab, kind),

    Query::Landed { tab, id, result } => landed(state, *tab, *id, result),
  }
}

fn landed(
  state: &Standing,
  tab: u32,
  id: SearchId,
  result: &Result<Looked, SearchFailure>,
) -> Result<Turn, Never> {
  let Ok(mut held) = state.at(tab);
  let Ok(pending) = held.search.take(id.0);
  let query = match pending {
    Some(query) => query,
    None => return Transition::without_effects(state.clone()),
  };
  let Ok((looked, keep)) = turning_for_landed(result, &query);
  held.result = Some(looked);
  let Ok(with) = state.with(tab, held);

  Transition::new(
    with,
    keep.into_iter().chain([DownloadsEffect::Refresh]).collect(),
  )
}

fn browse(state: &Standing, selection: Browse<'_>) -> Result<Turn, Never> {
  match selection {
    Browse::Offered { tab, found, from } => {
      let Ok(held) = state.at(*tab);
      let onto = Destination::Ways {
        found: found.clone(),
        from: *from,
      };
      let Ok(with) = state.with(*tab, Tab { onto, ..held });

      Transition::new(with, vec![DownloadsEffect::Replace(WAYS_START)])
    }

    Browse::Chose {
      tab,
      kind,
      found,
      have,
      into,
    } => {
      let Ok(mut effects) = fetching(*kind, found, *have, into);
      let Ok(held) = state.at(*tab);

      match held.onto {
        Destination::List => Transition::new(state.clone(), effects),
        Destination::Ways { from, .. } => {
          let Ok(with) = state.with(
            *tab,
            Tab {
              onto: Destination::List,
              ..held
            },
          );

          effects.push(DownloadsEffect::Replace(from));

          Transition::new(with, effects)
        }
      }
    }

    Browse::Back { tab } => back(state, *tab),
  }
}

fn turning_with_kind(
  state: &Standing,
  tab: &u32,
  kind: &Kind,
) -> Result<Transition<Standing, DownloadsEffect>, Never> {
  let Ok(mut held) = state.at(*tab);
  let word = match held.typed.trim() {
    "" => return Transition::without_effects(state.clone()),
    word => word,
  };
  let Ok(cancel) = held.cancellation(*tab);
  let mut effects = vec![DownloadsEffect::Refresh];
  effects.extend(cancel);
  let query = |sequence| Search {
    id: SearchId(sequence),
    word: word.to_string(),
  };

  match held.search.begin_with(query) {
    Ok(sequence) => effects.push(DownloadsEffect::Search {
      tab: *tab,
      kind: *kind,
      query: query(sequence),
    }),
    Err(InsertError::Exhausted | InsertError::Occupied) => {
      effects.push(DownloadsEffect::Notify(
        "Could not start another search".to_owned(),
      ));
    }
  }

  let Ok(with) = state.with(*tab, held);
  Transition::new(with, effects)
}

fn turning_for_landed(
  result: &core::result::Result<Looked, SearchFailure>,
  query: &Search,
) -> Result<(Looked, Option<DownloadsEffect>), Never> {
  Ok(match result {
    Ok(looked) => (
      looked.clone(),
      Some(DownloadsEffect::Retain(looked.clone())),
    ),
    Err(fault) => (
      Looked {
        asked: query.word.clone(),
        fault: fault.to_string(),
        found: Vec::new(),
      },
      None,
    ),
  })
}

pub fn media(kind: Kind) -> Result<Media, Never> {
  Ok(match kind {
    Kind::Sound => Media::Audio,
    Kind::Film => Media::Video,
    Kind::Book => Media::Book,
  })
}

fn fetching(
  kind: Kind,
  found: &Found,
  have: Have,
  into: &str,
) -> Result<Vec<DownloadsEffect>, Never> {
  let Ok(media) = media(kind);
  let getting = Action::Pausable(Pausable::Schedule(Work::Download(
    console_program_contract::background_job::DownloadJob::Media {
      media,
      url: found.url.clone(),
      title: found.title.clone(),
    },
  )));

  Ok(match (kind, have) {
    (Kind::Book, Have::It) => vec![
      DownloadsEffect::Notify(format!("Downloading {} again to {into}", found.title)),
      DownloadsEffect::Background(getting),
    ],
    (Kind::Sound | Kind::Film, Have::It) => {
      vec![DownloadsEffect::Notify(format!(
        "{} is already in {into}",
        found.title
      ))]
    }
    (Kind::Sound | Kind::Film | Kind::Book, Have::Not) => vec![
      DownloadsEffect::Notify(format!("Downloading {} to {into}", found.title)),
      DownloadsEffect::Background(getting),
    ],
  })
}

fn back(state: &Standing, tab: u32) -> Result<Transition<Standing, DownloadsEffect>, Never> {
  let Ok(held) = state.at(tab);

  match (&held.onto, held.typed.trim().is_empty()) {
    (Destination::Ways { from, .. }, _) => {
      let from_2 = *from;
      let Ok(with) = state.with(
        tab,
        Tab {
          onto: Destination::List,
          ..held.clone()
        },
      );

      Transition::new(with, vec![DownloadsEffect::Replace(from_2)])
    }

    (Destination::List, false) => {
      let mut cleared = held;
      cleared.typed.clear();
      let Ok(cancel) = cleared.cancellation(tab);
      let Ok(()) = cleared.search.cancel();
      let mut effects = Vec::new();
      effects.extend(cancel);
      effects.push(DownloadsEffect::ForgetTyping);
      effects.push(DownloadsEffect::Replace(LINE));
      let Ok(with) = state.with(tab, cleared);
      Transition::new(with, effects)
    }

    (Destination::List, true) => Transition::without_effects(state.clone()),
  }
}

pub fn closes(state: &Standing, tab: u32) -> Result<Closes, Never> {
  let Ok(held) = state.at(tab);

  Ok(match (&held.onto, held.typed.trim().is_empty()) {
    (Destination::List, true) => Closes::Yes,
    (Destination::List, false) | (Destination::Ways { .. }, _) => Closes::No,
  })
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::{Trace, run};

  use super::*;

  const AUDIO: u32 = 0;

  const VIDEO: u32 = 1;

  fn found() -> Result<Found, Never> {
    Ok(Found {
      id: "abc".to_string(),
      title: "A Song".to_string(),
      url: "https://example.invalid/abc".to_string(),
      by: "Someone".to_string(),
      seconds: 200,
      views: 12,
      live: crate::looking::LiveStatus::NotLive,
      picture: String::new(),
    })
  }

  fn said(
    heard: &[DownloadsEvent],
  ) -> Result<Trace<Standing, DownloadsEvent, DownloadsEffect>, Never> {
    run::<Downloads>(&(), heard)
  }

  fn typed(tab: u32, word: &str) -> Result<DownloadsEvent, Never> {
    Ok(DownloadsEvent::Typed {
      tab,
      word: word.to_string(),
    })
  }

  #[test]
  fn what_is_typed_in_one_tab_is_still_there_after_the_other_one() {
    let Ok(song) = typed(AUDIO, "a song");
    let Ok(film) = typed(VIDEO, "a film");
    let Ok(after) = said(&[song, film]);
    let Ok(audio) = after.state.at(AUDIO);
    let Ok(video) = after.state.at(VIDEO);

    assert_eq!(audio.typed, "a song");
    assert_eq!(video.typed, "a film");
  }

  #[test]
  fn typing_the_same_word_again_does_not_redraw() {
    let Ok(song) = typed(AUDIO, "a song");
    let Ok(after) = said(&[song.clone(), song]);
    let Ok(second) = after.on(1);

    assert_eq!(second.map(<[DownloadsEffect]>::len), Some(0));
  }

  #[test]
  fn looking_for_something_asks_for_the_trimmed_word() -> Result<(), Never> {
    let song = typed(AUDIO, "  a song  ")?;
    let after = said(&[
      song,
      DownloadsEvent::LookFor {
        tab: AUDIO,
        kind: Kind::Sound,
      },
    ])?;
    let audio = after.state.at(AUDIO)?;
    let effects = after.effects()?;
    let query = Search {
      id: SearchId(1),
      word: "a song".to_string(),
    };

    assert_eq!(audio.asking(), Ok(Some(&query)));
    assert!(effects.contains(&DownloadsEffect::Search {
      tab: AUDIO,
      kind: Kind::Sound,
      query,
    }));

    Ok(())
  }

  #[test]
  fn something_already_in_the_folder_is_said_rather_than_fetched_again() {
    let Ok(found) = found();
    let Ok(after) = said(&[DownloadsEvent::Chose {
      tab: AUDIO,
      kind: Kind::Sound,
      found,
      have: Have::It,
      into: "Music".to_string(),
    }]);

    assert_eq!(
      after.effects(),
      Ok(vec![DownloadsEffect::Notify(
        "A Song is already in Music".to_string()
      )])
    );
  }

  #[test]
  fn a_book_already_in_the_folder_is_fetched_again_to_replace_it() {
    let Ok(found) = found();
    let Ok(after) = said(&[DownloadsEvent::Chose {
      tab: AUDIO,
      kind: Kind::Book,
      found,
      have: Have::It,
      into: "Books".to_string(),
    }]);
    let get = Action::Pausable(Pausable::Schedule(Work::Download(
      console_program_contract::background_job::DownloadJob::Media {
        media: Media::Book,
        url: "https://example.invalid/abc".to_string(),
        title: "A Song".to_string(),
      },
    )));

    assert_eq!(
      after.effects(),
      Ok(vec![
        DownloadsEffect::Notify("Downloading A Song again to Books".to_string()),
        DownloadsEffect::Background(get),
      ])
    );
  }

  #[test]
  fn something_that_is_not_there_is_said_and_then_fetched() {
    let Ok(found) = found();
    let Ok(after) = said(&[DownloadsEvent::Chose {
      tab: AUDIO,
      kind: Kind::Sound,
      found,
      have: Have::Not,
      into: "Music".to_string(),
    }]);
    let get = Action::Pausable(Pausable::Schedule(Work::Download(
      console_program_contract::background_job::DownloadJob::Media {
        media: Media::Audio,
        url: "https://example.invalid/abc".to_string(),
        title: "A Song".to_string(),
      },
    )));

    assert_eq!(
      after.effects(),
      Ok(vec![
        DownloadsEffect::Notify("Downloading A Song to Music".to_string()),
        DownloadsEffect::Background(get),
      ])
    );
  }

  #[test]
  fn taking_the_other_way_out_of_the_card_puts_the_list_back_where_it_was() {
    let Ok(found) = found();
    let Ok(after) = said(&[
      DownloadsEvent::Offered {
        tab: VIDEO,
        found: found.clone(),
        from: 4,
      },
      DownloadsEvent::Chose {
        tab: VIDEO,
        kind: Kind::Sound,
        found,
        have: Have::Not,
        into: "Music".to_string(),
      },
    ]);
    let Ok(video) = after.state.at(VIDEO);
    let Ok(effects) = after.effects();

    assert_eq!(video.onto, Destination::List);
    assert_eq!(effects.last(), Some(&DownloadsEffect::Replace(4)));
  }

  #[test]
  fn back_walks_out_of_the_card_then_out_of_the_typing_then_out_of_the_panel() {
    let Ok(found) = found();
    let Ok(song) = typed(AUDIO, "a song");
    let offered = DownloadsEvent::Offered {
      tab: AUDIO,
      found,
      from: 3,
    };
    let back = DownloadsEvent::Back { tab: AUDIO };
    let Ok(card) = said(&[song.clone(), offered.clone()]);

    assert_eq!(closes(&card.state, AUDIO), Ok(Closes::No));

    let Ok(out) = said(&[song.clone(), offered.clone(), back.clone()]);
    let Ok(list) = out.state.at(AUDIO);

    assert_eq!(list.onto, Destination::List);
    assert_eq!(closes(&out.state, AUDIO), Ok(Closes::No));

    let Ok(empty) = said(&[song, offered, back.clone(), back]);
    let Ok(typing) = empty.state.at(AUDIO);

    assert_eq!(typing.typed, "");
    assert_eq!(closes(&empty.state, AUDIO), Ok(Closes::Yes));
  }
}
