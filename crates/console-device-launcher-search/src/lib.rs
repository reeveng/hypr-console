//! The launcher's contract for independently searched sources.
//!
//! A provider owns its index and returns ranked entries for each source it
//! supplies. The revision identifies the snapshot that produced those entries.
//! An immutable catalogue uses zero. The menu decides which sources are enabled,
//! discards replies from old searches and renders commands on selection.

use std::collections::BTreeMap;

use console_core_effect::portable::Effect;
use console_core_effect::pull::{Pull, Take};
use console_core_never::Never;
use console_core_search::Search;
use console_core_state_machine::Service;
use console_panel_user_interface::page::Picture;

pub trait Provider: Search + Send + Sized + 'static {
  #[doc = "Maximum pulls including the final result. Each pull must do bounded work."]
  const PULLS: u16 = 1;
  const WORKER: &'static str;
  const SOURCES: &'static [Source];
  const SERVICES: &'static [Service];

  fn open() -> Result<Self, Never>;

  fn revision() -> Result<u64, Never> {
    Ok(0)
  }

  fn present(results: Self::Output) -> Result<Matches, Never>;

  #[doc = "Each preview replaces the previous ranked snapshot. Return Checkpoint"]
  #[doc = "when the next batch needs permission but has no new rows to show."]
  fn stream<'a>(
    &'a self,
    word: &'a str,
  ) -> Result<impl Pull<(), Item = Batch, Error = Self::Error> + 'a, Never> {
    Ok(Once(Some((self, word))))
  }
}

pub enum Batch {
  Checkpoint,
  Preview(Matches),
  Finished(Matches),
}

struct Once<'a, P>(Option<(&'a P, &'a str)>);

impl<P: Provider> Pull<()> for Once<'_, P> {
  type Item = Batch;
  type Error = P::Error;

  fn pull(&mut self) -> impl Effect<Take<Batch>, P::Error, ()> {
    move |_: &mut ()| {
      let (provider, text) = match self.0.take() {
        Some(query) => query,
        None => return Ok(Take::End),
      };
      let results = provider.search(text)?;
      let Ok(found) = P::present(results);
      Ok(Take::Item(Batch::Finished(found)))
    }
  }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Matches {
  pub revision: u64,
  pub sections: BTreeMap<Source, Vec<Entry>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
  pub title: String,
  pub aside: String,
  pub picture: Picture,
  pub words: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
  Apps,
  Settings,
  Files,
  Folders,
  Web,
}

impl Source {
  pub const EVERY: [Self; 5] = [
    Self::Apps,
    Self::Settings,
    Self::Files,
    Self::Folders,
    Self::Web,
  ];

  pub const fn preference(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Self::Apps => ("launcher-search-apps", "Apps"),
      Self::Settings => ("launcher-search-settings", "Settings"),
      Self::Files => ("launcher-search-files", "Files"),
      Self::Folders => ("launcher-search-folders", "Folders"),
      Self::Web => ("launcher-search-web", "Web"),
    })
  }
}
