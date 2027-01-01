//! A card that is open when something changes in a folder she keeps things in.
//!
//! The music, the films, the files and the downloads are cards whose rows are
//! a folder read again each time they are asked for, so what a change needs
//! from them is only to be asked. The pool watches every folder
//! `console_device_locations::user_folders` names -- Music, Videos, Books and the rest --
//! and this listens for the whole life of the card and wakes the rows at each
//! change. A song fetched, a screenshot taken, a book unzipped or a film thrown
//! away by some other program all arrive the same way, because it is the
//! kernel saying so rather than whichever program did it.
//!
//! It does not ask which folder changed: which folder a card shows is the
//! card's business and changes as someone walks it, and a folder read that
//! finds nothing new costs less than the arithmetic that would have avoided it.
//!
//! It is started where every card is drawn rather than by the cards that care,
//! because a card may be drawn by the host that stays up between openings as
//! well as by its own program. Started once per process, so a host that opens
//! the music fifty times holds one listener rather than fifty, and every card
//! it draws is asked again -- which for a card with no folder in it is one
//! reading of rows nobody sees change.

use console_device_locations::LocalPlaces;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use console_core_never::Never;
use console_device_events_client::subscription::{
  self, Delivery, Endpoint, Received, Subscriptions,
};
use console_program_contract::EventGroup;

use crate::frames::{self, Notice};

static FOLLOWING: OnceLock<Subscriptions> = OnceLock::new();

pub fn follow() -> Result<(), Never> {
  let _following = FOLLOWING.get_or_init(|| {
    let Ok(kept) = LocalPlaces::run(console_device_locations::user_folders());
    let Ok(folders) = event_groups_for(&kept);
    let Ok(listening) = following(Endpoint::Default, &folders);
    listening
  });

  Ok(())
}

pub fn follow_at(socket: &Path, kept: &[PathBuf]) -> Result<Subscriptions, Never> {
  let Ok(folders) = event_groups_for(kept);
  following(Endpoint::Path(socket), &folders)
}

fn event_groups_for(kept: &[PathBuf]) -> Result<Vec<EventGroup>, Never> {
  Ok(
    kept
      .iter()
      .map(|folder| {
        let Ok(path) = console_operating_system::files::file_paths::encode(folder);
        EventGroup::Path(path)
      })
      .collect(),
  )
}

fn following(endpoint: Endpoint<'_>, folders: &[EventGroup]) -> Result<Subscriptions, Never> {
  subscription::LocalSubscriptions::run(subscription::connect_with(endpoint, folders, |event| {
    match event {
      Received::Event(_changed) => {
        let Ok(()) = frames::tell(Notice::Rows);
      }
      Received::Connected => {}
    }

    Delivery::Sent
  }))
}
