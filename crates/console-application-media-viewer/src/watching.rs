//! What a press on the card decides, and what it forgets.
//!
//! Every piece of this was already testable on its own -- which things in a
//! folder can be shown is `reel`, how far through a film you are is `playing`,
//! whether the card has gone quiet is `waking` -- and what was not was the
//! composition. Stepping to the next thing in the folder is four of those
//! pieces moving together, and getting it wrong leaves the second film playing
//! from where the first one was, at the first one's speed, with the first
//! one's subtitles on.
//!
//! So the forgetting is one turn here and is what the tests are about. A press
//! that changes which thing is on the screen rewinds every setting that
//! belonged to the last one; a press that only moves inside the same thing
//! keeps all of it.
//!
//! Waking is the other half. The card hides everything but the picture after a
//! few quiet seconds, and any press wakes it: the first press after that is
//! spent on the waking rather than on what it landed on, which is why
//! `stirred` answers what the card was rather than what it is now.
//!
//! Y on a row of the Media page is the files panel, standing on that file.
//! Renaming a photograph, copying it to a stick and throwing it away all live
//! there already, behind the same button the music panel puts them behind, and
//! none of it is worth teaching this panel twice. The card page has its own Y
//! -- what this picture is, how fast the film runs, which words are on it --
//! so the offer is the list's alone.

use console_core_arithmetic::WithinLimitsMultiply;
use console_device_internal_programs::InternalProgram;
use console_core_time::DurationArithmetic;
use std::path::PathBuf;

use crate::units::Fraction;

use console_device_content_types::MimeType;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::Command;

use crate::kinds::Kind;
use crate::playing::{self, Along, Captions, Running};
use crate::reel::{Reel, Shot, Stood};
use crate::waking::{self, Wake};

pub const FILES: InternalProgram = InternalProgram::Files;

#[derive(Debug, Clone, PartialEq)]
pub struct Watching {
  pub reel: Reel,
  pub along: Along,
  pub running: Running,
  pub sought: Option<u64>,
  pub speed: u32,
  pub captions: Captions,
  pub tracks: u32,
  pub stirred: Since,
}

pub type Since = console_core_time::Duration;

impl Watching {
  pub fn of(reel: Reel, since: Since) -> Result<Self, Never> {
    let Ok(ordinary) = playing::ordinary();

    Ok(Watching {
      reel,
      along: Along::default(),
      running: Running::default(),
      sought: None,
      speed: ordinary,
      captions: Captions::default(),
      tracks: 0,
      stirred: since,
    })
  }

  pub fn current(&self) -> Result<&Shot, Never> {
    self.reel.current()
  }

  fn rewind(&mut self, at: Since) -> Result<(), Never> {
    self.along = Along::default();
    self.running = Running::default();
    self.sought = None;
    self.captions = Captions::default();
    self.tracks = 0;
    self.stirred = at;

    Ok(())
  }
}

impl Default for Watching {
  fn default() -> Self {
    let Ok(watching) = Self::of(Reel::default(), Since::ZERO);

    watching
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ViewerEvent {
  Stepped {
    by: i32,
    at: Since,
  },
  StoodOn {
    name: String,
    at: Since,
  },
  Listed {
    listing: Vec<(String, MimeType)>,
    at: Since,
  },
  Shown(PathBuf),
  Scrubbed {
    by: i32,
    at: Since,
  },
  SoughtTo {
    fraction: Fraction,
    at: Since,
  },
  Running(Since),
  Speed {
    which: u32,
    at: Since,
  },
  Text {
    which: u32,
    at: Since,
  },
  Tracks(u32),
  Where {
    at: u64,
    whole: u64,
  },
  WakeOutcome(Since),
}

enum Update {
  Navigation(Navigation),
  Playback(Playback),
  Report(Report),
}

enum Navigation {
  Stepped {
    by: i32,
    at: Since,
  },
  StoodOn {
    name: String,
    at: Since,
  },
  Listed {
    listing: Vec<(String, MimeType)>,
    at: Since,
  },
  Shown(PathBuf),
}

enum Playback {
  Scrubbed { by: i32, at: Since },
  SoughtTo { fraction: Fraction, at: Since },
  Running(Since),
  Speed { which: u32, at: Since },
  Text { which: u32, at: Since },
}

enum Report {
  Tracks(u32),
  Where { at: u64, whole: u64 },
  WakeOutcome(Since),
}

impl From<ViewerEvent> for Update {
  fn from(message: ViewerEvent) -> Self {
    match message {
      ViewerEvent::Stepped { by, at } => Self::Navigation(Navigation::Stepped { by, at }),
      ViewerEvent::StoodOn { name, at } => Self::Navigation(Navigation::StoodOn { name, at }),
      ViewerEvent::Listed { listing, at } => Self::Navigation(Navigation::Listed { listing, at }),
      ViewerEvent::Shown(path) => Self::Navigation(Navigation::Shown(path)),
      ViewerEvent::Scrubbed { by, at } => Self::Playback(Playback::Scrubbed { by, at }),
      ViewerEvent::SoughtTo { fraction, at } => {
        Self::Playback(Playback::SoughtTo { fraction, at })
      }
      ViewerEvent::Running(at) => Self::Playback(Playback::Running(at)),
      ViewerEvent::Speed { which, at } => Self::Playback(Playback::Speed { which, at }),
      ViewerEvent::Text { which, at } => Self::Playback(Playback::Text { which, at }),
      ViewerEvent::Tracks(count) => Self::Report(Report::Tracks(count)),
      ViewerEvent::Where { at, whole } => Self::Report(Report::Where { at, whole }),
      ViewerEvent::WakeOutcome(at) => Self::Report(Report::WakeOutcome(at)),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewerEffect {
  ShowInFiles(Command),
  Refresh,
  TurnToTheCard,
}

impl EffectDependencies for ViewerEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ShowInFiles(_) => &[Service::Process],
      Self::Refresh | Self::TurnToTheCard => &[Service::Panels],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeOutcome {
  AlreadyAwake,
  Woke,
}

pub struct Watch;

#[doc = "Owner = Media viewer"]
#[doc = "Lifetime = 1 open viewer"]
#[doc = "Cost = 1 effect per input"]
#[doc = "Failure = Unrecognized selections leave the current media in place."]
#[doc = "Recovery = The user can change the selection or refresh the listing."]
#[doc = "Late events = Position reports update the current view without scheduling new work."]
#[doc = "Authorize Initialize by viewer host -> none"]
#[doc = "Authorize Stepped by viewer navigation -> Refresh"]
#[doc = "Authorize StoodOn by media list -> TurnToTheCard"]
#[doc = "Authorize Listed by directory reader -> none"]
#[doc = "Authorize Shown by file menu -> ShowInFiles"]
#[doc = "Authorize Scrubbed by playback bar -> none"]
#[doc = "Authorize SoughtTo by playback controls -> Refresh"]
#[doc = "Authorize Running by playback controls -> Refresh"]
#[doc = "Authorize Speed by playback controls -> none"]
#[doc = "Authorize Text by playback controls -> none"]
#[doc = "Authorize Tracks by playback worker -> none"]
#[doc = "Authorize Where by playback worker -> none"]
#[doc = "Authorize WakeOutcome by viewer host -> none"]
impl SingleEffectMachine for Watch {
  type Input = ();
  type State = Watching;
  type Request = ViewerEvent;
  type Effect = ViewerEffect;

  fn initialize(
    _: &(),
    _: Option<Watching>,
  ) -> Result<SingleTransition<Watching, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Watching::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Watching,
    event: ViewerEvent,
  ) -> Result<SingleTransition<Watching, Self::Effect>, Never> {
    let Ok(effect) = state.update(Update::from(event));

    Ok(SingleTransition { state, effect })
  }
}

impl Watching {
  fn update(&mut self, update: Update) -> Result<Option<ViewerEffect>, Never> {
    match update {
      Update::Navigation(event) => self.navigate(event),
      Update::Playback(event) => self.playback(event),
      Update::Report(report) => {
        let Ok(()) = self.report(report);

        Ok(None)
      }
    }
  }

  fn navigate(&mut self, event: Navigation) -> Result<Option<ViewerEffect>, Never> {
    match event {
      Navigation::Stepped { by, at } => {
        let Ok(()) = self.reel.step(by);
        let Ok(()) = self.rewind(at);

        Ok(Some(ViewerEffect::Refresh))
      }
      Navigation::StoodOn { name, at } => {
        let Ok(_) = self.reel.stand_on(&name);
        let Ok(()) = self.rewind(at);

        Ok(Some(ViewerEffect::TurnToTheCard))
      }
      Navigation::Listed { listing, at } => {
        let Ok(()) = self.relist(&listing, at);

        Ok(None)
      }
      Navigation::Shown(path) => show_in_files(&path),
    }
  }

  fn relist(&mut self, listing: &[(String, MimeType)], at: Since) -> Result<(), Never> {
    let Ok(showing) = self.current();
    let Ok(found) = Reel::of(listing, &showing.name);

    let mut reel = match found {
      Some(updated) => updated,
      None => return Ok(()),
    };

    let Ok(stood) = reel.stand_on(&showing.name);
    self.reel = reel;

    match stood {
      Stood::OnIt => Ok(()),
      Stood::NotThere => self.rewind(at),
    }
  }

  fn playback(&mut self, event: Playback) -> Result<Option<ViewerEffect>, Never> {
    let effect = match event {
      Playback::Scrubbed { by, at } => {
        let Ok(step) = console_core_number_conversion::fitted(playing::STEP);
        let distance = i64::from(by).within_limits_multiply(step);
        let Ok(along) = self.along.moved(distance);
        let Ok(()) = self.seek(along, at);

        None
      }
      Playback::SoughtTo { fraction, at } => {
        let Ok(along) = self.along.sought(fraction);
        let Ok(()) = self.seek(along, at);

        Some(ViewerEffect::Refresh)
      }
      Playback::Running(at) => {
        let Ok(other) = self.running.other();
        self.running = other;
        self.stirred = at;

        Some(ViewerEffect::Refresh)
      }
      Playback::Speed { which, at } => {
        self.speed = which;
        self.stirred = at;

        None
      }
      Playback::Text { which, at } => {
        let Ok(chosen) = Captions::from_track(which);
        self.captions = chosen;
        self.stirred = at;

        None
      }
    };

    Ok(effect)
  }

  fn seek(&mut self, along: Along, at: Since) -> Result<(), Never> {
    self.along = along;
    self.sought = Some(along.at);
    self.stirred = at;

    Ok(())
  }

  fn report(&mut self, report: Report) -> Result<(), Never> {
    match report {
      Report::Tracks(count) => self.tracks = count,
      Report::Where { at, whole } => self.along = Along { at, whole },
      Report::WakeOutcome(at) => self.stirred = at,
    }

    Ok(())
  }
}

fn show_in_files(at: &std::path::Path) -> Result<Option<ViewerEffect>, Never> {
  match at.to_str() {
    Some(path) => {
      let Ok(files) = Command::internal(FILES, &[path]);

      Ok(Some(ViewerEffect::ShowInFiles(files)))
    }
    None => Ok(None),
  }
}

pub fn stirred(state: &Watching, now: Since) -> Result<WakeOutcome, Never> {
  let Ok(awake) = waking::awake(now.within_limits_subtract(state.stirred));

  Ok(match awake {
    Wake::Yes => WakeOutcome::AlreadyAwake,
    Wake::No => WakeOutcome::Woke,
  })
}

pub fn awake(state: &Watching, now: Since) -> Result<Wake, Never> {
  waking::awake(now.within_limits_subtract(state.stirred))
}

pub fn alone(state: &Watching) -> Result<Alone, Never> {
  let Ok(many) = state.reel.many();

  Ok(match many {
    2.. => Alone::No,
    0 | 1 => Alone::Yes,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alone {
  Yes,
  No,
}

pub fn plays(state: &Watching) -> Result<Kind, Never> {
  let Ok(showing) = state.current();

  Ok(showing.kind)
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use console_core_state_machine::{Queued, Trace, run_from};
  use console_core_time::DurationArithmetic;

  use super::*;

  type Failure = Box<dyn std::error::Error>;

  fn folder() -> Result<Vec<(String, MimeType)>, Never> {
    Ok(vec![
      (String::from("beach.jpg"), MimeType::JPEG),
      (String::from("holiday.mp4"), MimeType::VIDEO_MP4),
      (String::from("sunset.png"), MimeType::PNG),
    ])
  }

  fn sample_watching() -> Result<Watching, Failure> {
    let Ok(folder) = folder();
    let Ok(reel) = Reel::of(&folder, "holiday.mp4");
    let reel_2 = reel.ok_or("a folder with a film in it is a reel")?;
    let Ok(watching) = Watching::of(reel_2, Since::ZERO);

    Ok(watching)
  }

  fn current_name(state: &Watching) -> Result<&str, Never> {
    let Ok(shot) = state.current();

    Ok(&shot.name)
  }

  fn run_events(
    from: &Watching,
    heard: &[ViewerEvent],
  ) -> Result<Trace<Watching, ViewerEvent, ViewerEffect>, Never> {
    run_from::<Queued<Watch>>(from.clone(), heard)
  }

  fn a_film_part_way_through() -> Result<Watching, Failure> {
    let watching = sample_watching()?;
    let Ok(after) = run_events(
      &watching,
      &[
        ViewerEvent::Where {
          at: 100,
          whole: 600,
        },
        ViewerEvent::Running(Since::ZERO),
        ViewerEvent::Speed {
          which: 3,
          at: Since::ZERO,
        },
        ViewerEvent::Text {
          which: 1,
          at: Since::ZERO,
        },
        ViewerEvent::Tracks(2),
      ],
    );

    Ok(after.state)
  }

  #[test]
  fn position_reports_are_silent_and_a_seek_refreshes_the_card() -> Result<(), Failure> {
    let mut watching = sample_watching()?;
    let position = ViewerEvent::Where {
      at: 100,
      whole: 600,
    };
    assert_eq!(Watch::apply_to(&mut watching, position), Ok(None));

    let at = Since::from_secs(5);
    let seek = ViewerEvent::SoughtTo {
      fraction: Fraction(0.5),
      at,
    };
    assert_eq!(
      Watch::apply_to(&mut watching, seek),
      Ok(Some(ViewerEffect::Refresh))
    );
    assert_eq!(watching.along.at, 300);
    assert_eq!(watching.sought, Some(300));
    assert_eq!(watching.stirred, at);

    Ok(())
  }

  #[test]
  fn moving_inside_the_same_film_keeps_everything_about_it() -> Result<(), Failure> {
    let was = a_film_part_way_through()?;
    let Ok(after) = run_events(
      &was,
      &[ViewerEvent::Scrubbed {
        by: 1,
        at: Since::from_secs(9),
      }],
    );

    assert_eq!(after.state.speed, was.speed);
    assert_eq!(after.state.captions, was.captions);
    assert_eq!(after.state.running, was.running);
    assert_eq!(after.state.tracks, was.tracks);

    Ok(())
  }

  #[test]
  fn stepping_to_the_next_thing_forgets_what_belonged_to_the_last_one() -> Result<(), Failure> {
    let was = a_film_part_way_through()?;
    let Ok(after) = run_events(
      &was,
      &[ViewerEvent::Stepped {
        by: 1,
        at: Since::from_secs(9),
      }],
    );
    let Ok(name) = current_name(&after.state);

    assert_eq!(name, "sunset.png");
    assert_eq!(after.state.along, Along::default());
    assert_eq!(after.state.running, Running::default());
    assert_eq!(
      after.state.speed, was.speed,
      "the speed is the person's, not the film's"
    );
    assert_eq!(after.state.captions, Captions::default());
    assert_eq!(after.state.sought, None);
    assert_eq!(after.state.tracks, 0);

    Ok(())
  }

  #[test]
  fn standing_on_one_from_the_folder_turns_back_to_the_card() -> Result<(), Failure> {
    let watching = sample_watching()?;
    let Ok(after) = run_events(
      &watching,
      &[ViewerEvent::StoodOn {
        name: String::from("beach.jpg"),
        at: Since::from_secs(2),
      }],
    );
    let Ok(name) = current_name(&after.state);

    assert_eq!(name, "beach.jpg");
    assert_eq!(after.effects(), Ok(vec![ViewerEffect::TurnToTheCard]));

    Ok(())
  }

  #[test]
  fn a_folder_that_still_holds_it_leaves_the_card_alone() -> Result<(), Failure> {
    let was = a_film_part_way_through()?;
    let Ok(listing) = folder();
    let Ok(after) = run_events(
      &was,
      &[ViewerEvent::Listed {
        listing,
        at: Since::from_secs(9),
      }],
    );
    let Ok(name) = current_name(&after.state);

    assert_eq!(name, "holiday.mp4");
    assert_eq!(after.state.along, was.along);
    assert_eq!(after.state.captions, was.captions);

    Ok(())
  }

  #[test]
  fn a_thing_that_has_gone_leaves_nothing_of_itself_on_the_next_one() -> Result<(), Failure> {
    let was = a_film_part_way_through()?;
    let Ok(folder) = folder();
    let gone: Vec<(String, MimeType)> = folder
      .into_iter()
      .reject(|(name, _)| name == "holiday.mp4")
      .collect();

    let Ok(after) = run_events(
      &was,
      &[ViewerEvent::Listed {
        listing: gone,
        at: Since::from_secs(9),
      }],
    );
    let Ok(name) = current_name(&after.state);

    assert_ne!(name, "holiday.mp4");
    assert_eq!(after.state.along, Along::default());
    assert_eq!(after.state.captions, Captions::default());

    Ok(())
  }

  #[test]
  fn the_card_goes_quiet_and_any_press_wakes_it() -> Result<(), Failure> {
    let quiet = waking::QUIET.within_limits_add(Since::from_secs(1));
    let watching = sample_watching()?;

    assert_eq!(awake(&watching, quiet), Ok(Wake::No));
    assert_eq!(stirred(&watching, quiet), Ok(WakeOutcome::Woke));
    assert_eq!(
      stirred(&watching, Since::from_secs(1)),
      Ok(WakeOutcome::AlreadyAwake)
    );

    let Ok(after) = run_events(&watching, &[ViewerEvent::WakeOutcome(quiet)]);

    assert_eq!(awake(&after.state, quiet), Ok(Wake::Yes));

    Ok(())
  }

  #[test]
  fn one_from_the_media_page_is_handed_to_the_files_panel() -> Result<(), Failure> {
    let at = std::path::Path::new("/home/someone/Pictures/beach.jpg");
    let watching = sample_watching()?;
    let Ok(after) = run_events(&watching, &[ViewerEvent::Shown(at.to_path_buf())]);
    let path = at.to_str().ok_or("the fixture path should be text")?;
    let Ok(files) = Command::internal(FILES, &[path]);
    let Ok(name) = current_name(&after.state);

    assert_eq!(after.effects(), Ok(vec![ViewerEffect::ShowInFiles(files)]));
    assert_eq!(name, "holiday.mp4", "it stands where it stood");

    Ok(())
  }

  #[test]
  fn where_the_film_is_does_not_wake_the_card() -> Result<(), Failure> {
    let quiet = waking::QUIET.within_limits_add(Since::from_secs(1));
    let watching = sample_watching()?;
    let Ok(after) = run_events(
      &watching,
      &[ViewerEvent::Where {
        at: 100,
        whole: 600,
      }],
    );

    assert_eq!(awake(&after.state, quiet), Ok(Wake::No));

    Ok(())
  }
}
