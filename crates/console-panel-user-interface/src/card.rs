//! What a panel crate hands over, so that something else can draw it.
//!
//! Every panel's `main` was the same five lines with a different crate in the
//! middle: take the screen, build the state, hand a closure to `surface::show`,
//! and shut the state down when the loop ends. That shape is why one program
//! can hold them all -- what a panel is, is a door it comes out of and a card
//! to draw, and neither of those needs to be a process.
//!
//! The two are asked for separately because they cost differently. A door is a
//! name and a rule about opening it twice, worked out from the arguments and
//! nothing else, and it is wanted before anything is drawn, by whoever is about
//! to take the screen. A card reads the machine -- the applications, the songs,
//! the folder someone asked for -- and it is wanted only where the drawing
//! happens. Asking for both in one call would make the program that only holds
//! the screen do the work of the program that draws.
//!
//! `done` is what the old `main` ran after the loop ended, which was always
//! shutting down the actor that held the state. It is here rather than left to
//! a `Drop` because a panel that is closed has to be a panel whose thread has
//! joined before the next one opens, and a value dropped at the end of a
//! process is a thing that never had to be said out loud.

use std::process::ExitCode;

use console_core_concurrency_actors::{Actor, Booted};
use console_core_arguments::{Command, read};
use console_core_never::Never;
use console_core_state_machine::MultiEffectMachine;

use crate::page::{Aside, Page, Row, Rows};
use crate::picker::Again;

pub type Build = Box<dyn FnOnce() -> Vec<Page> + Send>;

pub type Finalizer = Box<dyn FnOnce() -> Result<(), Never>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Door {
  pub name: String,
  pub again: Again,
}

impl Door {
  pub fn new(name: &str, again: Again) -> Result<Self, Never> {
    Ok(Door {
      name: name.to_string(),
      again,
    })
  }

  pub fn closing(name: &str) -> Result<Self, Never> {
    Door::new(name, Again::Closes)
  }

  pub fn closing_at(name: &str, tab: Option<&str>) -> Result<Self, Never> {
    Door::closing(&match tab {
      Some(tab_2) => format!("{name} {tab}", tab = tab_2),
      None => name.to_string(),
    })
  }
}

pub struct Card {
  pub build: Build,
  pub column: i32,
  pub start: Option<String>,
  pub done: Finalizer,
}

impl Card {
  pub fn new(build: impl FnOnce() -> Vec<Page> + Send + 'static) -> Result<Self, Never> {
    Ok(Card {
      build: Box::new(build),
      column: 0,
      start: None,
      done: Box::new(|| Ok(())),
    })
  }

  pub fn under(mut self, column: i32) -> Result<Self, Never> {
    self.column = column;

    Ok(self)
  }

  pub fn supervised<M, P>(input: M::Input, pages: P) -> Result<Self, Never>
  where
    M: MultiEffectMachine<
        Input: Send + 'static,
        State: Send + 'static,
        Request: Send + 'static,
        Effect: Send + 'static,
      > + 'static,
    P: FnOnce(&Actor<M>) -> Result<Vec<Page>, Never> + Send + 'static,
  {
    let Booted {
      actor,
      scope,
      effects: _,
    } = match crate::background_work::PROCESS_JOBS.run(console_core_concurrency_actors::boot::<M, _>(input)) {
      Ok(booted) => booted,
      Err(fault) => return Card::unavailable(&fault),
    };

    let Ok(card) = Card::new(move || {
      let Ok(pages_2) = pages(&actor);

      pages_2
    });

    card.shutting(Box::new(move || {
      crate::background_work::PROCESS_JOBS.run(scope.close())
    }))
  }

  pub fn unavailable(fault: &impl std::fmt::Display) -> Result<Self, Never> {
    let said = fault.to_string();

    Card::new(move || {
      let Ok(row) = Row::text(&said, Aside(""));
      let Ok(page) = Page::new("Unavailable", Rows::Fixed(vec![row]));

      vec![page]
    })
  }

  pub fn opening_at(mut self, tab: Option<&str>) -> Result<Self, Never> {
    self.start = tab.map(str::to_string);

    Ok(self)
  }

  pub fn shutting(mut self, done: Finalizer) -> Result<Self, Never> {
    self.done = done;

    Ok(self)
  }
}

pub struct Panel {
  pub who: &'static str,
  pub command: Command,
  pub door: fn(&[String]) -> Result<Door, Never>,
  pub card: fn(&[String]) -> Result<Card, Never>,
}

pub struct App<Build = fn(&[String]) -> Result<Card, Never>> {
  pub who: &'static str,
  pub command: Command,
  pub card: Build,
}

pub fn refusal(command: &Command, asked: &[String]) -> Result<Option<ExitCode>, Never> {
  Ok(match read(command, asked) {
    Ok(_line) => None,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      Some(ExitCode::from(code))
    }
  })
}

pub fn open_app(
  asked: &[String],
  app: App<impl FnOnce(&[String]) -> Result<Card, Never>>,
) -> Result<ExitCode, Never> {
  let Ok(refusing) = refusal(&app.command, asked);

  match refusing {
    Some(code) => return Ok(code),
    None => {}
  }

  let Ok(alone) = crate::picker::alone_as(app.who, asked);

  match alone {
    crate::picker::Alone::No => {}
    crate::picker::Alone::Yes => {
      let Ok(card) = (app.card)(asked);
      let Ok(()) = crate::surface::app(app.who, card);
    }
  }

  Ok(ExitCode::SUCCESS)
}

pub fn opened(asked: &[String], panel: Panel) -> Result<ExitCode, Never> {
  let Ok(refusing) = refusal(&panel.command, asked);

  match refusing {
    Some(code) => return Ok(code),
    None => {}
  }

  let Ok(door) = (panel.door)(asked);
  let Ok(alone) = crate::picker::alone_once_drawn(&door.name, door.again);

  match alone {
    crate::picker::Alone::No => return Ok(ExitCode::SUCCESS),
    crate::picker::Alone::Yes => {}
  }

  open_or_forward(asked, panel)
}

fn open_or_forward(asked: &[String], panel: Panel) -> Result<ExitCode, Never> {
  let Ok(drawn) = crate::handoff::LocalHandoff::run(crate::handoff::stood_in(panel.who, asked));

  match drawn {
    crate::handoff::DrawnBy::ByTheHost => {}
    crate::handoff::DrawnBy::Here => {
      let Ok(card) = (panel.card)(asked);
      let Ok(()) = crate::surface::drawn_here(panel.who, card);
    }
  }

  Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_door_closes_unless_it_was_asked_not_to() {
    let Ok(door) = Door::closing("menu");

    assert_eq!(
      door.again,
      Again::Closes,
      "a bar icon tapped twice has to put its panel away"
    );
  }

  #[test]
  fn a_card_says_nothing_about_a_tab_until_it_is_told_one() {
    let Ok(card) = Card::new(Vec::new);

    assert_eq!(
      card.start, None,
      "opened with nothing named, a panel opens where it was left"
    );
    assert_eq!(card.column, 0);

    let Ok(card_2) = card.opening_at(Some("Sound"));

    assert_eq!(card_2.start.as_deref(), Some("Sound"));
  }

  #[test]
  fn a_door_opened_at_a_tab_is_a_door_of_its_own() {
    let Ok(wifi) = Door::closing_at("settings", Some("wifi"));
    let Ok(bare) = Door::closing_at("settings", None);

    assert_eq!(wifi.name, "settings wifi");
    assert_eq!(bare.name, "settings");
  }
}
