//! The files, drawn.
//!
//! What is here is the reading of the disk and the wiring of it to the panel.
//! What a listing comes to once it has been read is `console_application_files`, where it can
//! be asked without a disk to ask.
//!
//! Every tab is a place, stands somewhere inside it, and is looking either at
//! that folder or at a question about one thing in it. That is the one thing
//! this holds between one drawing and the next, and it is held behind a lock
//! because the panel reads its rows on a thread of its own: a folder on a stick
//! over USB takes long enough that reading it where the drawing happens would
//! stop the panel answering the buttons.
//!
//! The way back is the first row of every list, under the line to type in where
//! there is one. B does the same thing and a finger has no B: the panel's own
//! way out is the ×, which closes the whole thing, so without that row a
//! question opened by touch could only be left by putting the device down and
//! picking up the controller.
//!
//! Copying, moving, extraction, wallpaper rendering and folder conversion go
//! through Background Jobs so closing the panel leaves the work recoverable.
//! The panel still uses short tasks to keep disk access off the drawing thread.

use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::LocalPrograms;
use console_core_external_programs::Program;
use console_core_never::Never;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, TryLockError, Weak};

use crate::doing::{self, Carrying, FileAction, Holding, ProgramUse};
use crate::listing::{self, Entry, Room, Worth};
use crate::looking::{self, Found};
use crate::mount_watch;
use crate::paths::{self, ChildName, InvalidName, NonTextPath};
use crate::places::{self, Mount, MountChange, Place, WANTED};
use crate::standing::{
  self, Closes, Destination, Files, FilesEffect, FilesEvent, HERE_START, LINE, Line, Standing,
  WAYS_START, closes, first_thing,
};
use crate::thumbnails;
use console_panel_user_interface::background_job::{self, schedule};
use console_program_contract::background_job::{FileOperation, Work};
const FILES_APP: console_notifications::Application = console_notifications::Application("Files");
use console_actor::Actor;
use console_concurrency::{LatestValue, Unsubmitted};
use console_core_internal_programs::InternalProgram;
use console_core_places::Folder;
use console_core_places::LocalPlaces;
use console_core_places::session::LocalSessions;
use console_default_applications::editors::{self, Application};
use console_panel_user_interface::card::Card;
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{
  ActionOutcome, Answer, Aside, Confirmation, Handler, Heading, Initial, Page, Picture, Row,
  Rows, Showing, Subject, TabUpdate,
};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;
use console_program_contract::{Effect, Event};

type ActorAddress = Actor<Files>;

fn standing_of(held: &ActorAddress) -> Result<Standing, Never> {
  match held.get() {
    Ok(standing) => Ok(standing),
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!("the panel's own state is missing, so it drew nothing");

      Standing::of(Vec::new())
    }
  }
}

fn decided(held: &ActorAddress, heard: FilesEvent) -> Result<Vec<Effect<FilesEffect>>, Never> {
  Ok(match held.send(Event::Custom(heard)) {
    Ok(effects) => effects,
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!("the panel's own state is missing, so the press did nothing");

      Vec::new()
    }
  })
}

fn press(held: &ActorAddress, heard: FilesEvent, showing: &dyn Showing) -> Result<(), Never> {
  let effects = decided(held, heard)?;

  for effect in effects {
    match effect {
      Effect::Custom(FilesEffect::Replace(row)) => {
        let Ok(row_2) = console_core_number_conversion::fitted(row);

        showing.replace(row_2)
      }
      Effect::Custom(FilesEffect::ForgetTyping) => showing.forget_typing(),
      Effect::Custom(FilesEffect::WantingPictures(here)) => wanting_pictures(showing, &here)?,
      Effect::Custom(FilesEffect::Remember(view)) => remember(&view)?,

      Effect::Run(_)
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
      | Effect::Stop(_) => {}
    }
  }

  Ok(())
}

fn quietly(held: &ActorAddress, heard: FilesEvent) -> Result<(), Never> {
  let _ = decided(held, heard)?;

  Ok(())
}

fn here_of(held: &ActorAddress, tab: u32) -> Result<PathBuf, Never> {
  let standing = standing_of(held)?;

  standing::here(&standing, tab)
}

fn called(held: &ActorAddress, tab: u32) -> Result<String, Never> {
  let standing = standing_of(held)?;

  standing::called(&standing, tab)
}

fn typed_in(held: &ActorAddress, tab: u32) -> Result<String, Never> {
  let standing = standing_of(held)?;

  standing::search_text(&standing, tab)
}

fn remember(view: &str) -> Result<(), Never> {
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(view.len());

  match length.cmp(&65_536) {
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => return Ok(()),
    std::cmp::Ordering::Less => {}
  }

  match LocalSessions::run(console_core_places::session::publish(
    crate::COMMAND.name,
    &[crate::session::RESUME.spelling, view],
  )) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("files: saving the open folders: {fault}"),
  }

  Ok(())
}

struct PositionWriter {
  worker: Mutex<Option<LatestValue<String>>>,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "page callbacks do not retain the position writer; the card finalizer owns and closes it"
  )
)]
type PositionUpdates = Weak<PositionWriter>;

impl PositionWriter {
  fn start() -> Result<Self, Never> {
    let worker = match console_concurrency::HostWorkers::run(LatestValue::<String>::start(
      "Files scroll position".to_owned(),
      |view| remember(&view),
    )) {
      Ok(worker) => Some(worker),
      Err(fault) => {
        console_core_logging::warn!("files: starting the scroll position writer: {fault}");
        None
      }
    };

    Ok(Self {
      worker: Mutex::new(worker),
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the guard protects submission and shutdown; storage and joining occur after release"
    )
  )]
  fn locked(&self) -> Result<std::sync::MutexGuard<'_, Option<LatestValue<String>>>, Never> {
    Ok(match self.worker.lock() {
      Ok(guard) => guard,
      Err(poisoned) => {
        console_core_logging::warn!("files: recovering the scroll position writer after a panic");

        poisoned.into_inner()
      }
    })
  }

  fn save(&self, view: String) -> Result<(), Never> {
    let Ok(mut slot) = self.locked();
    let submitted = match slot.as_mut() {
      Some(worker) => worker.try_submit(view),
      None => {
        drop(slot);
        return remember(&view);
      }
    };
    drop(slot);

    match submitted {
      Ok(()) => Ok(()),
      Err(Unsubmitted(returned)) => {
        console_core_logging::warn!("files: the scroll position writer stopped");
        remember(&returned)
      }
    }
  }

  fn close(&self) -> Result<(), Never> {
    let worker = {
      let Ok(mut slot) = self.locked();
      slot.take()
    };

    match worker.map(LatestValue::close) {
      Some(Err(_panicked)) => {
        console_core_logging::warn!("files: the scroll position writer failed")
      }
      Some(Ok(())) | None => {}
    }

    Ok(())
  }
}

fn stand_where_asked(held: &ActorAddress, tab: u32, showing: &dyn Showing) -> Result<(), Never> {
  let here = here_of(held, tab)?;
  let Ok(things) = LocalFiles::run(listing::read(&here, None));
  let names = things.into_iter().map(|thing| thing.name).collect();

  press(held, FilesEvent::Arrived { tab, names }, showing)
}

fn look(
  held: &ActorAddress,
  tab: u32,
  onto: Destination,
  showing: &dyn Showing,
  row: Line,
) -> Result<(), Never> {
  press(
    held,
    FilesEvent::Opened {
      tab,
      onto,
      row: row.0,
    },
    showing,
  )
}

fn home() -> Result<Vec<Place>, Never> {
  let each = [
    Folder::Documents,
    Folder::Downloads,
    Folder::Music,
    Folder::Pictures,
    Folder::Videos,
  ];

  let Ok(hers) = LocalPlaces::run(console_core_places::home());

  let home = match hers {
    Some(home) => home,
    None => return Ok(Vec::new()),
  };

  let (home_title, rest) = match WANTED.split_first() {
    Some((home_title, rest)) => (home_title, rest),
    None => return Ok(Vec::new()),
  };

  let mut said: Vec<(&str, Option<PathBuf>)> = vec![(*home_title, Some(home.clone()))];

  said.extend(rest.iter().copied().zip(each.map(|folder| {
    let Ok(at) = LocalPlaces::run(folder.under(&home));

    Some(at)
  })));

  let wanted = places::wanted_at(&home, &said)?;

  places::existing(wanted, |path| {
    match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(&path)) {
      Ok(metadata) => metadata.is_dir(),
      Err(_unavailable) => false,
    }
  })
}

fn cache_store() -> Result<PathBuf, Never> {
  let Ok(cache) = LocalPlaces::run(console_core_places::Base::Cache.user());

  match cache {
    Some(cache_2) => thumbnails::store(&cache_2),
    None => Ok(PathBuf::new()),
  }
}

fn wanting_pictures(showing: &dyn Showing, here: &Path) -> Result<(), Never> {
  let said = match paths::text(here) {
    Ok(said) => said,
    Err(_unavailable) => return Ok(()),
  };
  let Ok(making) = Command::internal(InternalProgram::FilesThumbnails, &[said]);
  let Ok(task) = Task::of(making);

  showing.run(task);

  Ok(())
}

fn extraction(path: &Path) -> Result<Option<Work>, Never> {
  let (folder, name, source) = match (
    path.parent(),
    path.file_name().and_then(std::ffi::OsStr::to_str),
    path.to_str(),
  ) {
    (Some(folder), Some(name), Some(source)) => (folder, name, source),
    _ => return Ok(None),
  };
  let Ok(stem) = crate::unzipping::named_for(name);
  let Ok(names) = crate::unzipping::candidates(&stem);

  for proposed in names {
    let child = match ChildName::new(&proposed) {
      Ok(child) => child,
      Err(InvalidName) => continue,
    };
    let destination = folder.join(child);

    match LocalFiles::run(console_core_atomic_writes::filesystem::link_metadata(
      &destination,
    )) {
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {
          return Ok(destination.to_str().map(|into| Work::File {
            path: source.to_owned(),
            operation: FileOperation::Extract {
              folder: into.to_owned(),
            },
          }));
        }
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          console_core_logging::warn!("choosing extraction destination: {fault}");
          return Ok(None);
        }
      },
      Ok(_) => {}
    }
  }

  Ok(None)
}

enum FolderRows {
  Actions,
  HeadingsOnly,
}

impl From<bool> for FolderRows {
  fn from(actionable: bool) -> Self {
    match actionable {
      true => Self::Actions,
      false => Self::HeadingsOnly,
    }
  }
}

fn folder_rows(held: &ActorAddress, tab: u32, here: &Path) -> Result<Vec<Row>, Never> {
  let word = typed_in(held, tab)?;

  match word.trim().as_bytes() {
    [] => {}
    [_, ..] => return found_rows(held, tab, here, &word),
  }

  let mut rows = Vec::new();
  let held_now = standing_of(held)?;
  let above = standing::above(&held_now, tab)?;
  let called = standing::called(&held_now, tab)?;
  let holding = held_now.holding.clone();

  match above {
    Some(above_2) => {
      let leaving = held.clone();

      let Ok(back) = Row::back(&above_2, move |showing| {
        let Ok(()) = went_up(&leaving, tab, showing);
      });

      let row = here_too(held, tab, back)?;
      let Ok(naming) = Row::naming(&called, Aside(""));

      rows.push(row);
      rows.push(naming);
    }
    None => {}
  }

  match holding {
    Some(holding_2) => {
      let put_down = put_down_row(held, &holding_2, here)?;
      let row = here_too(held, tab, put_down)?;

      rows.push(row);
    }
    None => {}
  }

  let Ok(jobs) =
    console_panel_user_interface::background_job::LocalJobs::run(background_job::scheduled());

  for job in &jobs {
    match &job.work {
      Work::File { path, operation } => {
        let source = Path::new(path);
        let visible = match operation {
          FileOperation::ConvertFolder => source == here,
          FileOperation::Copy { into } | FileOperation::Move { into } => Path::new(into) == here,
          FileOperation::RenderWallpaper | FileOperation::Extract { .. } => {
            source.parent() == Some(here)
          }
        };
        rows.extend(visible.then(|| {
          let Ok(row) = background_job::job_row(job);
          row
        }));
      }
      Work::Download { .. }
      | Work::Install { .. }
      | Work::AnalyzeMusic
      | Work::Artwork { .. }
      | Work::ConvertMusic
      | Work::DictationModel
      | Work::DictationEngine
      | Work::BrowserDownload { .. } => {}
    }
  }

  let Ok(things) = LocalFiles::run(listing::read(here, None));
  let room = listing::wants_room(&things)?;
  let Ok(store) = cache_store();

  for thing in things {
    let Ok(many) = console_core_number_conversion::fitted::<_, u32>(rows.len());
    let at = many.saturating_add(LINE);
    let picture = picture(&store, here, &thing, room)?;
    let row = thing_row(held, tab, here, &thing, Line(at), &picture)?;

    rows.push(row);
  }

  match FolderRows::from(rows.iter().any(|row| {
    let Ok(heading) = row.heading();

    heading == Heading::No
  })) {
    FolderRows::Actions => {}
    FolderRows::HeadingsOnly => {
      let row = new_folder_row(held, tab, here, Line(LINE))?;

      rows.push(row);
    }
  }

  with_the_room(rows, room)
}

const ABOUT: &str = "Search this folder";

fn with_the_room(rows: Vec<Row>, room: Room) -> Result<Vec<Row>, Never> {
  match room {
    Room::Spared => return Ok(rows),
    Room::Retained => {}
  }

  let mut kept: Vec<Row> = Vec::new();

  for row in rows {
    let row_2 = with_room(row)?;

    kept.push(row_2);
  }

  Ok(kept)
}

fn found_rows(held: &ActorAddress, tab: u32, here: &Path, word: &str) -> Result<Vec<Row>, Never> {
  use console_core_time::MonotonicClock;
  use console_response_times::{LocalTiming, Wait, Waiting, observation};

  let folder = called(held, tab)?;
  let leaving = held.clone();

  let Ok(way_back) = Row::back(&folder, move |showing| {
    let Ok(()) = stopped_looking(&leaving, tab, showing);
  });
  let mut rows = vec![way_back];

  let Ok(context) = LocalTiming::run(observation::here());
  let Ok(mut timing) = LocalTiming::run(Waiting::here(Wait {
    who: "files",
    what: "search",
  }));
  let Ok(()) = timing.observed(context);
  let Ok(searched) = LocalFiles::run(looking::search(here, word));
  let Ok(()) = LocalTiming::run(timing.mark("search"));
  let Ok(()) = search_notes(&mut timing, &searched);
  let found = searched.found;

  match found.len() {
    0 => {
      let Ok(row) = Row::placeholder("No Results");

      rows.push(row);
      let Ok(()) = finish_search_timing(timing);

      return Ok(rows);
    }
    1.. => {}
  }

  let Ok(store) = cache_store();
  let things: Vec<Entry> = found.iter().map(|one| one.thing.clone()).collect();
  let room = listing::wants_room(&things)?;
  let mut thumbnails = console_core_time::Duration::ZERO;

  for one in found {
    let at = match one.at(here) {
      Ok(at) => at,
      Err(InvalidName) => continue,
    };
    let holding = match at.parent() {
      Some(holding) => holding.to_path_buf(),
      None => here.to_path_buf(),
    };
    let Ok(started) = LocalTiming.now();
    let picture = picture(&store, &holding, &one.thing, room)?;
    let Ok(finished) = LocalTiming.now();
    thumbnails = thumbnails.saturating_add(finished.saturating_duration_since(started));
    let row = found_row(held, tab, &one, &at, &picture)?;

    rows.push(row);
  }

  let Ok(adjusted) = with_the_room(rows, room);
  let Ok(()) = LocalTiming::run(timing.mark("result rows"));
  let Ok(thumbnail_us) = console_core_number_conversion::fitted::<_, u64>(thumbnails.as_micros());
  let Ok(()) = timing.counted("thumbnail_lookup_us", thumbnail_us);
  let Ok(()) = finish_search_timing(timing);

  Ok(adjusted)
}

fn finish_search_timing(mut timing: console_response_times::Waiting) -> Result<(), Never> {
  use console_response_times::{LocalTiming, monotonic_now};

  let Ok(finished) = LocalTiming::run(monotonic_now());

  match finished {
    Some(at) => {
      let Ok(nanoseconds) = console_core_number_conversion::fitted::<_, u64>(at.as_nanos());
      let Ok(()) = timing.counted("finished_monotonic_ns", nanoseconds);
    }
    None => {}
  }

  LocalTiming::run(timing.finish())
}

fn search_notes(
  timing: &mut console_response_times::Waiting,
  searched: &looking::Searched,
) -> Result<(), Never> {
  use console_core_number_conversion::fitted;

  let Ok(matches) = fitted::<_, u64>(searched.found.len());
  let Ok(types) = fitted::<_, u64>(searched.types.as_micros());
  let Ok(read) = fitted::<_, u64>(searched.directory_work.as_micros());
  let Ok(sort) = fitted::<_, u64>(searched.sort_work.as_micros());

  for (name, value) in [
    ("directories", searched.directories),
    ("entries", searched.entries),
    ("matches", matches),
    ("parallel_batches", searched.parallel_batches),
    ("worker_limit", searched.worker_limit),
    ("file_types_us", types),
    ("directory_read_work_us", read),
    ("sort_work_us", sort),
  ] {
    let Ok(()) = timing.counted(name, value);
  }

  let said = match searched.limit {
    looking::Limit::None => "none",
    looking::Limit::Directories => "directories",
    looking::Limit::Matches => "matches",
    looking::Limit::Both => "both",
  };

  timing.add_note(console_response_times::Note {
    name: "limit",
    said,
  })
}

fn found_row(
  held: &ActorAddress,
  tab: u32,
  one: &Found,
  path: &Path,
  picture: &Picture,
) -> Result<Row, Never> {
  let aside = one.aside()?;

  let Ok(location) = one.thing.kind();
  let row = match location {
    places::Is::AFolder => {
      let held_2 = held.clone();
      let steps = match one.steps() {
        Ok(steps) => steps,
        Err(InvalidName) => return Row::placeholder("This folder name cannot be opened"),
      };

      let Ok(walks) = Handler::and_stay(move |showing| {
        showing.forget_typing();

        let steps_2 = steps.clone();

        let Ok(()) = press(
          &held_2,
          FilesEvent::Walked {
            tab,
            steps: steps_2,
          },
          showing,
        );
      });
      let Ok(row) = Row::new(&one.thing.name, Aside(&aside), walks);
      let Ok(opens) = row.opening();

      opens
    }
    places::Is::AFile => {
      let said = match paths::text(path) {
        Ok(said) => said,
        Err(_unavailable) => return Row::placeholder("This file name cannot be opened"),
      };
      let Ok(opens) = console_default_applications::opening::arguments(said);
      let Ok(row) = Row::new(&one.thing.name, Aside(&aside), Handler::Run(opens));

      row
    }
  };

  row.picturing(picture.clone())
}

fn stopped_looking(held: &ActorAddress, tab: u32, showing: &dyn Showing) -> Result<(), Never> {
  press(held, FilesEvent::Back { tab }, showing)
}

fn picture(store: &Path, here: &Path, thing: &Entry, room: Room) -> Result<Picture, Never> {
  match room {
    Room::Spared => return Ok(Picture::None),
    Room::Retained => {}
  }

  let Ok(location) = thing.kind();

  match location {
    places::Is::AFolder => return Ok(Picture::Named(Icon::Folder)),
    places::Is::AFile => {}
  }

  let worth = thing.worth_a_picture()?;

  let found = match worth {
    Worth::APicture => {
      let name = match ChildName::new(&thing.name) {
        Ok(name) => name,
        Err(InvalidName) => return Ok(Picture::Space),
      };

      let Ok(found) = LocalFiles::run(thumbnails::find_thumbnail(store, &here.join(name)));

      found
    }
    Worth::ItsNameAlone => None,
  };

  Ok(match found {
    None => Picture::Space,
    Some(at) => Picture::At(at),
  })
}

fn with_room(row: Row) -> Result<Row, Never> {
  Ok(match row.picture {
    Picture::None => {
      let Ok(spared) = row.picturing(Picture::Space);

      spared
    }
    Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => row,
  })
}

fn thing_row(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  thing: &Entry,
  at: Line,
  picture: &Picture,
) -> Result<Row, Never> {
  let aside = listing::aside(thing)?;
  let child = match ChildName::new(&thing.name) {
    Ok(child) => child,
    Err(InvalidName) => return Row::placeholder("Invalid file name"),
  };
  let path = here.join(child);
  let key = match paths::text(&path) {
    Ok(key) => key,
    Err(_unavailable) => return Row::placeholder("This path cannot be passed to a file action"),
  };

  let Ok(location) = thing.kind();
  let row = match location {
    places::Is::AFolder => {
      let held_2 = held.clone();
      let name = thing.name.clone();

      let Ok(enters) = Handler::and_stay(move |showing| {
        let name_2 = name.clone();

        let Ok(()) = press(
          &held_2,
          FilesEvent::Entered {
            tab,
            name: name_2,
            at: at.0,
          },
          showing,
        );
      });
      let Ok(row) = Row::new(&thing.name, Aside(&aside), enters);
      let Ok(opens) = row.opening();

      opens
    }
    places::Is::AFile => {
      let Ok(opens) = console_default_applications::opening::arguments(key);
      let Ok(row) = Row::new(&thing.name, Aside(&aside), Handler::Run(opens));
      row
    }
  };

  let held_3 = held.clone();
  let thing_2 = thing.clone();
  let Ok(pictured) = row.picturing(picture.clone());
  let Ok(pictured_2) = pictured.selectable(key);

  pictured_2.offering(move |showing| {
    let onto = Destination::Ways {
      thing: thing_2.clone(),
      from: at.0,
    };

    let Ok(()) = look(&held_3, tab, onto, showing, Line(WAYS_START));

    ActionOutcome::Stay
  })
}

fn paste_jobs<'a>(holding: &'a Holding, here: &'a Path) -> Result<Vec<Work>, NonTextPath<'a>> {
  let into = paths::text(here)?;
  holding
    .paths
    .iter()
    .map(|source| {
      let path = paths::text(source)?;
      let operation = match holding.moving {
        Carrying::ToMove => FileOperation::Move {
          into: into.to_owned(),
        },
        Carrying::ToCopy => FileOperation::Copy {
          into: into.to_owned(),
        },
      };
      Ok(Work::File {
        path: path.to_owned(),
        operation,
      })
    })
    .collect()
}

fn put_down_row(held: &ActorAddress, holding: &Holding, here: &Path) -> Result<Row, Never> {
  let putting = match paste_jobs(holding, here) {
    Ok(putting) => putting,
    Err(_unavailable) => return Row::placeholder("These paths cannot be pasted"),
  };
  let held_2 = held.clone();
  let says = holding.says()?;

  let Ok(puts) = Handler::and_stay(move |showing| {
    let Ok(()) = press(&held_2, FilesEvent::Paste, showing);
    let Ok(()) = background_job::batch(showing, FILES_APP, putting.clone());
  });

  Row::new(&says, Aside(""), puts)
}

fn ask_for_a_folder(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  from: Line,
  showing: &dyn Showing,
) -> Result<(), Never> {
  let here_2 = here.to_path_buf();
  let held_2 = held.clone();

  let answer = answer(move |showing_2, word| {
    let Ok(name) = console_core_file_names::a_name(word);

    let name_3 = match name {
      Some(name_2) => name_2,
      None => return,
    };

    let child = match ChildName::new(&name_3) {
      Ok(child) => child,
      Err(InvalidName) => return,
    };
    let at = here_2.join(child);
    let made = match paths::text(&at) {
      Ok(made) => made,
      Err(fault) => {
        let Ok(()) =
          console_notifications::LocalNotifications::run(console_notifications::notify(
            console_notifications::Application("Files"),
            "Could not create folder",
            Some(&fault.to_string()),
          ));
        return;
      }
    };
    let Ok(()) = back_to_the_folder(&held_2, tab, showing_2, from);
    let Ok(making) = Command::external(Program::Mkdir, &["--", made]);
    let Ok(task) = Task::of(making);

    showing_2.run(task);
  })?;

  showing.ask_aloud(NEW_FOLDER, Initial(""), answer);

  Ok(())
}

const NEW_FOLDER: &str = "New Folder";

fn new_folder_row(held: &ActorAddress, tab: u32, here: &Path, from: Line) -> Result<Row, Never> {
  let here_2 = here.to_path_buf();
  let held_2 = held.clone();

  let Ok(asks) = Handler::and_stay(move |showing| {
    let Ok(()) = ask_for_a_folder(&held_2, tab, &here_2, from, showing);
  });

  Row::new(NEW_FOLDER, Aside(""), asks)
}

fn here_too(held: &ActorAddress, tab: u32, row: Row) -> Result<Row, Never> {
  let held_2 = held.clone();

  row.offering(move |showing| {
    let Ok(()) = look(
      &held_2,
      tab,
      Destination::Here { from: LINE },
      showing,
      Line(HERE_START),
    );

    ActionOutcome::Stay
  })
}

fn here_rows(held: &ActorAddress, tab: u32, here: &Path, from: Line) -> Result<Vec<Row>, Never> {
  let folder = called(held, tab)?;
  let leaving = held.clone();
  let new_folder = new_folder_row(held, tab, here, from)?;
  let downloads_format = one_format_row(held, tab, here, from)?;

  let Ok(way_back) = Row::back(&folder, move |showing| {
    let Ok(()) = back_to_the_folder(&leaving, tab, showing, from);
  });

  Ok(vec![way_back, new_folder, downloads_format])
}

const ONE_FORMAT: &str = "Convert All Media";
const UNZIPPING: &str = "Unzipping";
const SETTING: &str = "Setting";
const AS_WALLPAPER: &str = "as Wallpaper";
const ONE_FORMAT_ASKS: &str = "Convert everything here? Songs become Opus, videos MKV.";
const ONE_FORMAT_DOES: &str = "Convert";

fn one_format_row(held: &ActorAddress, tab: u32, here: &Path, from: Line) -> Result<Row, Never> {
  let path = match paths::text(here) {
    Ok(path) => path,
    Err(_unavailable) => return Row::placeholder("This path cannot be converted"),
  };
  let waiting = Work::File {
    path: path.to_owned(),
    operation: FileOperation::ConvertFolder,
  };
  let Ok(folder) = paths::display_name(here);
  let held_2 = held.clone();

  let Ok(asks) = Handler::and_stay(move |showing| {
    let held_3 = held_2.clone();
    let named = folder.clone();
    let changing_now = waiting.clone();

    let Ok(then) = on_chosen(move |showing_2, _| {
      let Ok(()) = back_to_the_folder(&held_3, tab, showing_2, from);

      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Files"),
        &format!("Converting {named}…"),
        None,
      ));

      let Ok(()) = schedule(showing_2, FILES_APP, changing_now);
    });

    showing.sure(ONE_FORMAT_ASKS, Subject(&folder), &[ONE_FORMAT_DOES], then);
  });
  Row::new(ONE_FORMAT, Aside(""), asks)
}

fn way_rows(
  held: &ActorAddress,
  tab: u32,
  thing: &Entry,
  from: Line,
  here: &Path,
) -> Result<Vec<Row>, Never> {
  let folder = called(held, tab)?;
  let leaving = held.clone();
  let aside = listing::aside(thing)?;

  let Ok(way_back) = Row::back(&folder, move |showing| {
    let Ok(()) = back_to_the_folder(&leaving, tab, showing, from);
  });
  let Ok(naming) = Row::naming(&thing.name, Aside(&aside));
  let mut rows = vec![way_back, naming];

  let name = match ChildName::new(&thing.name) {
    Ok(name) => name,
    Err(InvalidName) => return Ok(rows),
  };
  let path = here.join(name);
  let ways = doing::ways(thing)?;
  let Ok(detected) = thing.mime();
  let editors = match detected {
    Some(mime) => {
      console_default_applications::LocalDesktopPreferences::run(editors::choices(mime))?
    }
    None => Vec::new(),
  };
  let preferred = match detected {
    Some(mime) => match editors::Kind::of(mime) {
      Ok(Some(kind)) => editors::LocalDefaults::run(kind.preferred(mime, &editors))?,
      Ok(None) => None,
    },
    None => None,
  };

  for deed in ways {
    let row = match (deed, editors.as_slice()) {
      (FileAction::Edit, _) => {
        let editor = match preferred {
          Some(matched_editor) => matched_editor,
          ::core::option::Option::None => continue,
        };

        let says = deed.says()?;
        let launch = launch_with(editor, &path)?;

        Row::new(says, Aside(&editor.says), launch)?
      }
      (FileAction::EditWith, []) => continue,
      _ => deed_row(held, tab, thing, from, &path, deed)?,
    };

    rows.push(row);
  }

  let new_folder = new_folder_row(held, tab, here, from)?;
  let downloads_format = one_format_row(held, tab, here, from)?;

  let Ok(naming_2) = Row::naming(&format!("In {folder}"), Aside(""));

  rows.push(naming_2);
  rows.push(new_folder);
  rows.push(downloads_format);

  Ok(rows)
}

fn program_rows(
  held: &ActorAddress,
  tab: u32,
  thing: &Entry,
  from: Line,
  here: &Path,
  use_: ProgramUse,
) -> Result<Vec<Row>, Never> {
  let name = match ChildName::new(&thing.name) {
    Ok(name) => name,
    Err(InvalidName) => return Ok(Vec::new()),
  };
  let path = here.join(name);
  let leaving = held.clone();
  let going_back = thing.clone();
  let deed = match use_ {
    ProgramUse::Open => FileAction::OpenWith,
    ProgramUse::Edit => FileAction::EditWith,
  };
  let opens = deed.says()?;

  let Ok(way_back) = Row::back(&thing.name, move |showing| {
    let onto = Destination::Ways {
      thing: going_back.clone(),
      from: from.0,
    };

    let Ok(()) = look(&leaving, tab, onto, showing, Line(WAYS_START));
  });
  let Ok(naming) = Row::naming(opens, Aside(""));
  let mut rows = vec![way_back, naming];

  let Ok(detected) = thing.mime();
  let found = match (use_, detected) {
    (ProgramUse::Open, Some(mime)) => crate::open_with::programs(mime)?,
    (ProgramUse::Edit, Some(mime)) => {
      console_default_applications::LocalDesktopPreferences::run(editors::choices(mime))?
    }
    (_, None) => Vec::new(),
  };

  match found.len() {
    0 => {
      let Ok(row) = Row::placeholder(match use_ {
        ProgramUse::Open => "No App Opens This",
        ProgramUse::Edit => "No editor installed for this file",
      });

      rows.push(row);

      return Ok(rows);
    }
    1.. => {}
  }

  for app in found {
    let starts = launch_with(&app, &path)?;
    let row = Row::new(&app.says, Aside(""), starts)?;

    rows.push(row);
  }

  Ok(rows)
}

fn launch_with(app: &Application, path: &Path) -> Result<Handler, Never> {
  let desktop = app.path.clone();
  let path_2 = path.to_path_buf();

  Handler::after_close(move || crate::open_with::started(&desktop, &path_2))
}

fn deed_row(
  held: &ActorAddress,
  tab: u32,
  thing: &Entry,
  from: Line,
  path: &Path,
  deed: FileAction,
) -> Result<Row, Never> {
  let says = deed.says()?;

  match deed {
    FileAction::Open => {
      let target = match paths::text(path) {
        Ok(target) => target,
        Err(_unavailable) => return Row::placeholder("This file name cannot be opened"),
      };
      let Ok(opens) = console_default_applications::opening::arguments(target);

      return Row::new(says, Aside(""), Handler::Run(opens));
    }
    FileAction::SendToDevice => {
      let target = match paths::text(path) {
        Ok(target) => target,
        Err(fault) => return Row::placeholder(&fault.to_string()),
      };
      let Ok(program) = Program::LocalSend.name();
      let Ok(installed) = LocalPrograms::run(console_core_external_programs::installed(program));
      let Ok(arguments) = Program::LocalSend.arguments(&[target]);

      return match installed {
        console_core_external_programs::Installed::Yes => {
          Row::new(says, Aside("LocalSend"), Handler::Run(arguments))
        }
        console_core_external_programs::Installed::No => {
          Row::naming(says, Aside("LocalSend unavailable"))
        }
      };
    }
    FileAction::Copy
    | FileAction::Delete
    | FileAction::Edit
    | FileAction::EditWith
    | FileAction::Move
    | FileAction::OpenWith
    | FileAction::Rename
    | FileAction::Select
    | FileAction::Unzip
    | FileAction::Wallpaper => {}
  }

  let held_2 = held.clone();
  let thing_2 = thing.clone();
  let path_2 = path.to_path_buf();

  let Ok(does) = Handler::and_stay(move |showing| {
    let Ok(()) = perform(&held_2, tab, &thing_2, from, &path_2, deed, showing);
  });
  let Ok(row) = Row::new(says, Aside(""), does);

  Ok(match deed {
    FileAction::OpenWith | FileAction::EditWith => {
      let Ok(opens) = row.opening();

      opens
    }
    FileAction::Copy
    | FileAction::Delete
    | FileAction::Edit
    | FileAction::Move
    | FileAction::Open
    | FileAction::Rename
    | FileAction::Select
    | FileAction::SendToDevice
    | FileAction::Unzip
    | FileAction::Wallpaper => row,
  })
}

fn perform(
  held: &ActorAddress,
  tab: u32,
  thing: &Entry,
  from: Line,
  path: &Path,
  deed: FileAction,
  showing: &dyn Showing,
) -> Result<(), Never> {
  let target = match paths::text(path) {
    Ok(target) => target,
    Err(unavailable) => {
      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Files"),
        "Could not use that path",
        Some(&unavailable.to_string()),
      ));
      return Ok(());
    }
  };

  match deed {
    FileAction::Open | FileAction::Edit | FileAction::SendToDevice => (),
    FileAction::OpenWith | FileAction::EditWith => {
      let use_ = ProgramUse::from(deed == FileAction::EditWith);
      let onto = Destination::Programs {
        thing: thing.clone(),
        from: from.0,
        use_,
      };

      look(held, tab, onto, showing, Line(WAYS_START))?;
    }
    FileAction::Delete => {
      let held_2 = held.clone();
      let at = target.to_owned();
      let says = deed.says()?;

      let then = on_chosen(move |showing_2, _| {
        let Ok(()) = back_to_the_folder(&held_2, tab, showing_2, from);

        let Ok(trashing) = console_operating_system_linux::gio::trash_command(&[at]);
        let Ok(task) = Task::of(trashing);

        showing_2.run(task);
      })?;

      showing.sure(doing::SURE, Subject(&thing.name), &[says], then);
    }
    FileAction::Copy | FileAction::Move => {
      let carrying = Carrying::from(deed == FileAction::Move);
      let holding = Holding::of(thing, path.to_path_buf(), carrying)?;

      quietly(held, FilesEvent::Copy(holding))?;
      back_to_the_folder(held, tab, showing, from)?;
    }
    FileAction::Select => {
      back_to_the_folder(held, tab, showing, from)?;

      showing.select(vec![target.to_owned()]);
    }
    FileAction::Unzip => {
      back_to_the_folder(held, tab, showing, from)?;

      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Files"),
        &format!("{UNZIPPING} {}…", thing.name),
        None,
      ));

      let Ok(work) = extraction(path);

      match work {
        Some(work_2) => schedule(showing, FILES_APP, work_2)?,
        None => {
          let Ok(()) =
            console_notifications::LocalNotifications::run(console_notifications::notify(
              FILES_APP,
              "No available folder for this archive",
              None,
            ));
        }
      }
    }
    FileAction::Wallpaper => {
      back_to_the_folder(held, tab, showing, from)?;

      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Files"),
        &format!("{SETTING} {} {AS_WALLPAPER}…", thing.name),
        None,
      ));

      schedule(
        showing,
        FILES_APP,
        Work::File {
          path: target.to_owned(),
          operation: FileOperation::RenderWallpaper,
        },
      )?;
    }
    FileAction::Rename => {
      let held_3 = held.clone();
      let path_3 = path.to_path_buf();
      let was = target.to_owned();

      let answer = answer(move |showing_3, word| {
        let Ok(name) = console_core_file_names::a_name(word);

        let name_3 = match name {
          Some(name_2) => name_2,
          None => return,
        };

        let child = match ChildName::new(&name_3) {
          Ok(child) => child,
          Err(InvalidName) => return,
        };
        let beside = path_3.with_file_name(child.as_ref().as_os_str());
        let now = match paths::text(&beside) {
          Ok(now) => now,
          Err(fault) => {
            let Ok(()) =
              console_notifications::LocalNotifications::run(console_notifications::notify(
                console_notifications::Application("Files"),
                "Could not rename the item",
                Some(&fault.to_string()),
              ));
            return;
          }
        };
        let Ok(()) = back_to_the_folder(&held_3, tab, showing_3, from);
        let Ok(renaming) = Command::external(Program::Mv, &["--", &was, now]);
        let Ok(task) = Task::of(renaming);

        showing_3.run(task);
      })?;

      showing.ask_aloud(&format!("Rename {}", thing.name), Initial(""), answer);
    }
  }

  Ok(())
}

fn back_to_the_folder(
  held: &ActorAddress,
  tab: u32,
  showing: &dyn Showing,
  from: Line,
) -> Result<(), Never> {
  look(held, tab, Destination::Folder, showing, from)
}

fn went_up(held: &ActorAddress, tab: u32, showing: &dyn Showing) -> Result<(), Never> {
  press(held, FilesEvent::Up { tab }, showing)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the panel owns the Answer callback and its API requires a shareable handler for redrawing the prompt"
  )
)]
fn answer(then: impl Fn(&dyn Showing, &str) + Send + Sync + 'static) -> Result<Answer, Never> {
  Ok(Arc::new(then))
}

fn on_chosen(
  then: impl FnOnce(&dyn Showing, u32) + Send + Sync + 'static,
) -> Result<Confirmation, Never> {
  Ok(Box::new(then))
}

fn rows(held: &ActorAddress, tab: u32) -> Result<Vec<Row>, Never> {
  let held_now = standing_of(held)?;
  let here = standing::here(&held_now, tab)?;
  let onto = standing::onto(&held_now, tab)?;

  match onto {
    Destination::Folder => folder_rows(held, tab, &here),
    Destination::Here { from } => here_rows(held, tab, &here, Line(from)),
    Destination::Programs { thing, from, use_ } => {
      program_rows(held, tab, &thing, Line(from), &here, use_)
    }
    Destination::Ways { thing, from } => way_rows(held, tab, &thing, Line(from), &here),
  }
}

fn pages(held: &ActorAddress, writer: &PositionUpdates) -> Result<Vec<Page>, Never> {
  let standing = standing_of(held)?;
  let titles = standing::titles(&standing)?;
  let mut pages: Vec<Page> = Vec::new();

  for (tab, title) in titles.iter().enumerate() {
    let Ok(tab_2) = console_core_number_conversion::fitted::<_, u32>(tab);
    #[cfg_attr(
      dylint_lib = "explicit081_no_shared_ownership",
      expect(
        explicit081_no_shared_ownership,
        reason = "each page copies a weak reference; the card finalizer remains the position writer's owner"
      )
    )]
    let page = page(held, tab_2, title, Weak::clone(writer))?;

    pages.push(page);
  }

  match pages.len() {
    0 => {
      let Ok(empty) = Row::placeholder("No folders are available");
      let Ok(page) = Page::new("Files", Rows::Fixed(vec![empty]));
      pages.push(page);
    }
    1.. => {}
  }

  Ok(pages)
}

fn update_mount_tabs(
  held: &ActorAddress,
  writer: &PositionUpdates,
  home: &[Place],
  previous: &mut Vec<Mount>,
  mounted: Vec<Mount>,
) -> Result<Option<TabUpdate>, Never> {
  match MountChange::from(*previous != mounted) {
    MountChange::Unchanged => return Ok(None),
    MountChange::Modified => {}
  }

  let indices: std::collections::BTreeMap<_, _> = previous
    .iter()
    .enumerate()
    .map(|(slot, mount)| {
      let Ok(index) =
        console_core_number_conversion::fitted::<_, u32>(home.len().saturating_add(slot));
      ((mount.id, &mount.place.path), index)
    })
    .collect();
  let mut old_tabs: Vec<_> = (0..home.len())
    .map(|slot| {
      let Ok(index) = console_core_number_conversion::fitted::<_, u32>(slot);
      Some(index)
    })
    .collect();
  old_tabs.extend(
    mounted
      .iter()
      .map(|mount| indices.get(&(mount.id, &mount.place.path)).copied()),
  );
  let mut now = home.to_vec();
  now.extend(mounted.iter().map(|mount| mount.place.clone()));
  let event = FilesEvent::Places {
    now,
    previous: old_tabs.clone(),
  };
  let Ok(()) = quietly(held, event);
  *previous = mounted;

  let Ok(next_pages) = pages(held, writer);
  old_tabs.resize(next_pages.len(), None);

  Ok(Some(TabUpdate {
    pages: next_pages.into_iter().zip(old_tabs).collect(),
  }))
}

fn carried_many(
  page: Page,
  held: &ActorAddress,
  deed: FileAction,
  moving: Carrying,
) -> Result<Page, Never> {
  let held_2 = held.clone();
  let Ok(says) = deed.says();

  page.selecting(says, move |_, keys| {
    let paths = keys.iter().map(PathBuf::from).collect();
    let Ok(holding) = Holding::many(paths, moving);
    let Ok(()) = quietly(&held_2, FilesEvent::Copy(holding));
  })
}

fn page(
  held: &ActorAddress,
  tab: u32,
  title: &str,
  writer: PositionUpdates,
) -> Result<Page, Never> {
  let reading = held.clone();
  let backing = held.clone();
  let arriving = held.clone();

  let Ok(asking) = Rows::computed(move || {
    let Ok(rows) = rows(&reading, tab);

    rows
  });

  let Ok(page) = Page::new(title, asking);
  let Ok(page_7) =
    console_panel_user_interface::background_job::LocalJobs::run(background_job::watch(page));
  let Ok(page_2) = page_7.on_arriving(move |showing| {
    let Ok(here) = here_of(&arriving, tab);

    let Ok(()) = wanting_pictures(showing, &here);

    let Ok(()) = stand_where_asked(&arriving, tab, showing);
  });
  let Ok(page_3) = carried_many(page_2, held, FileAction::Copy, Carrying::ToCopy);
  let Ok(page_4) = carried_many(page_3, held, FileAction::Move, Carrying::ToMove);
  let Ok(page_5) = page_4.trashing_selected();
  let Ok(page_6) = page_5.on_back(move |showing| {
    let Ok(was) = standing_of(&backing);

    let Ok(()) = press(&backing, FilesEvent::Back { tab }, showing);

    let Ok(closes) = closes(&was, tab);

    match closes {
      Closes::Yes => ActionOutcome::Close,
      Closes::No => ActionOutcome::Stay,
    }
  });

  let standing = standing_of(held)?;
  let onto = standing::onto(&standing, tab)?;

  match onto {
    Destination::Folder => {}
    Destination::Here { .. } | Destination::Programs { .. } | Destination::Ways { .. } => {
      return Ok(page_6);
    }
  }

  let reading_2 = held.clone();
  let observed = held.clone();
  let Ok(page_6_2) = page_6.remembering_position(
    move || {
      let Ok(state) = standing_of(&reading_2);
      let Ok(position) = standing::position(&state, tab);
      position
    },
    move |position| {
      let Ok(effects) = decided(&observed, FilesEvent::Viewed { tab, position });

      for effect in effects {
        match effect {
          Effect::Custom(FilesEffect::Remember(view)) => {
            let Ok(()) = match writer.upgrade() {
              Some(active) => active.save(view),
              None => remember(&view),
            };
          }
          Effect::Custom(
            FilesEffect::ForgetTyping | FilesEffect::Replace(_) | FilesEffect::WantingPictures(_),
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
          | Effect::Stop(_) => {}
        }
      }
    },
  );

  let typing = held.clone();

  page_6_2.searching(ABOUT, move |showing, word| {
    let heard = FilesEvent::Typed {
      tab,
      word: word.to_string(),
    };

    let Ok(()) = press(&typing, heard, showing);
  })
}

fn went_to(standing: &mut Standing, said: &str) -> Result<Option<String>, Never> {
  let path = Path::new(said);

  let metadata = match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(&path)) {
    Ok(metadata) => metadata,
    Err(_unavailable) => return Ok(None),
  };
  let is = places::Is::from(metadata.is_dir());

  let leading = places::leading_to(&standing.places, path, is)?;

  let leading_3 = match leading {
    Some(leading_2) => leading_2,
    None => return Ok(None),
  };

  for step in &leading_3.steps {
    let onto = first_thing(standing, leading_3.place)?;

    let Ok(slot) = console_core_number_conversion::index(leading_3.place);

    let walk = match standing.walks.get_mut(slot) {
      Some(walk) => walk,
      None => return Ok(None),
    };

    walk.enter(step, onto)?;
  }

  standing.stand_on = leading_3.stand_on.map(|name| (leading_3.place, name));

  let Ok(slot) = console_core_number_conversion::index(leading_3.place);

  let place = match standing.places.get(slot) {
    Some(place) => place,
    None => return Ok(None),
  };

  Ok(Some(place.title.clone()))
}

fn restore(
  standing: &mut Standing,
  mut saved: crate::session::View,
) -> Result<Option<String>, Never> {
  let mut opened_at = None;

  for (place, walk) in standing.places.iter().zip(&mut standing.walks) {
    match saved.active.as_ref().cmp(&Some(&place.path)) {
      core::cmp::Ordering::Equal => {
        opened_at = Some(place.title.clone());
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    let tab = {
      let optional_tab = saved.tabs.get(&place.path);

      match optional_tab {
        Some(matched_tab) => matched_tab,
        ::core::option::Option::None => continue,
      }
    };

    let steps = {
      let outcome_steps = tab.folder.strip_prefix(&place.path);

      match outcome_steps {
        Ok(matched_steps) => matched_steps,
        Err(_outside_place) => continue,
      }
    };

    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_directory(&tab.folder),
    ) {
      Ok(_contents) => {}
      Err(fault) => {
        console_core_logging::debug!("files: restoring {}: {fault}", tab.folder.display());
        saved.tabs.remove(&place.path);
        continue;
      }
    }

    for step in steps {
      match step.to_str() {
        Some(name) => {
          let Ok(()) = walk.enter(name, standing::LINE);
        }
        ::core::option::Option::None => {}
      }
    }
  }

  standing.recalled = saved;

  Ok(opened_at)
}

fn current_mounts() -> Result<Vec<Mount>, Never> {
  Ok(match LocalFiles::run(mount_watch::read()) {
    Ok(mounts) => mounts,
    Err(fault) => {
      console_core_logging::warn!("Files: reading removable mounts: {fault}");
      Vec::new()
    }
  })
}

pub const WHO: &str = "files";

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the finalizer holds the writer while pages can submit updates and explicitly joins it on close"
  )
)]
pub fn card(arguments: &[String]) -> Result<Card, Never> {
  let line = match console_core_arguments::read(&crate::COMMAND, arguments) {
    Ok(line) => Some(line),
    Err(fault) => {
      console_core_logging::debug!("files: reading launch arguments: {fault}");
      None
    }
  };
  let asked = line.as_ref().and_then(|line_2| {
    let Ok(operands) = line_2.operands();
    operands.first().cloned()
  });
  let Ok(home) = home();
  let Ok(mounted) = current_mounts();
  let mut places = home.clone();
  places.extend(mounted.iter().map(|mount| mount.place.clone()));

  let Ok(mut opening) = Standing::of(places);

  let saved = line.as_ref().and_then(|line_3| {
    let Ok(value) = line_3.value(crate::session::RESUME);
    let Ok(view) = value.map(crate::session::View::decode).transpose();
    view.flatten()
  });
  let opened_at = match asked.as_deref() {
    Some(path) => went_to(&mut opening, path)?,
    ::core::option::Option::None => match saved {
      Some(saved_2) => restore(&mut opening, saved_2)?,
      ::core::option::Option::None => None,
    },
  };
  let Ok(position_writer) = PositionWriter::start();
  let writer = Arc::new(position_writer);
  let saving = Arc::downgrade(&writer);
  let (updates, watch) = match console_operating_system_linux::Effect::run(
    mount_watch::start(),
    &mut (
      LocalFiles,
      console_operating_system_linux::latch::LocalWakeups,
      console_program_lifetime::threads::LocalThreads,
    ),
  ) {
    Ok((updates, watch)) => (Some(updates), Some(watch)),
    Err(fault) => {
      console_core_logging::warn!("Files: watching removable mounts: {fault}");
      (None, None)
    }
  };
  let Ok(mut card) = Card::supervised::<Files, _>(opening, move |held| {
    let Ok(mut initial) = pages(held, &saving);
    let (notices, first) = match (updates, initial.first_mut()) {
      (Some(receiver), Some(page)) => (receiver, page),
      _ => return Ok(initial),
    };
    let actor = held.clone();
    let known_mounts = Mutex::new(Some(mounted));
    let Ok(first_2) = first.clone().updating_tabs(move || {
      let mut previous = {
        let mut slot = match known_mounts.try_lock() {
          Ok(current) => current,
          Err(TryLockError::WouldBlock) => return Ok(None),
          Err(TryLockError::Poisoned(fault)) => fault.into_inner(),
        };

        match slot.take() {
          Some(snapshot) => snapshot,
          None => return Ok(None),
        }
      };
      let Ok(pending) = notices.take();
      let update = match pending {
        Some(next) => update_mount_tabs(&actor, &saving, &home, &mut previous, next),
        None => Ok(None),
      };

      #[cfg_attr(
        dylint_lib = "explicit057_no_unbounded_wait",
        expect(
          explicit057_no_unbounded_wait,
          reason = "only the snapshot handoff takes this mutex and a concurrent refresh immediately returns while the slot is empty"
        )
      )]
      let mut slot = match known_mounts.lock() {
        Ok(current) => current,
        Err(poisoned) => poisoned.into_inner(),
      };
      *slot = Some(previous);

      update
    });
    *first = first_2;

    Ok(initial)
  });
  let done = card.done;
  card.done = Box::new(move || {
    drop(watch);
    let Ok(()) = writer.close();

    done()
  });

  card.opening_at(opened_at.as_deref().or(asked.as_deref()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::cell::RefCell;
  use std::error::Error;
  use std::ffi::OsStr;
  use std::os::unix::ffi::OsStrExt;

  #[derive(Default)]
  struct Tasks {
    pending: RefCell<Option<Confirmation>>,
    commands: RefCell<Vec<Work>>,
  }

  impl Showing for Tasks {
    fn refresh(&self) {}

    fn replace(&self, _standing_on: u32) {}

    fn forget_typing(&self) {}

    fn ask(&self, _question: &str, _then: Answer) {}

    fn ask_with_validation(
      &self,
      _question: &str,
      _then: console_panel_user_interface::page::ValidatedAnswer,
    ) {
    }

    fn ask_aloud(&self, _question: &str, _initial: Initial<'_>, _then: Answer) {}

    fn open_out(&self) {}

    fn toggle_full_screen(&self) {}

    fn zoom_by(&self, _factor: f64) {}

    fn select(&self, _keys: Vec<String>) {}

    fn turn_to(&self, _tab: u32) {}

    fn interrupt(&self, _command: &Command) {}

    fn leave_running(&self, _arguments: Vec<String>) {}

    fn sure(&self, _question: &str, _about: Subject<'_>, _does: &[&str], then: Confirmation) {
      match self.pending.try_borrow_mut() {
        Ok(mut pending) => *pending = Some(then),
        Err(fault) => console_core_logging::warn!("capturing the confirmation: {fault}"),
      }
    }

    fn run(&self, _task: Task) {}

    fn submit_background_job(&self, submission: background_job::Submission) -> Result<(), Never> {
      use console_program_contract::background_job::{Action, Pausable};

      match submission.action {
        Action::Pausable(Pausable::Schedule(work)) => match self.commands.try_borrow_mut() {
          Ok(mut items) => items.push(work),
          Err(fault) => console_core_logging::warn!("capturing work: {fault}"),
        },
        Action::Batch(_)
        | Action::Pausable(Pausable::Manage { .. } | Pausable::Recover)
        | Action::Start { .. }
        | Action::Stop(_)
        | Action::StopRun { .. } => {}
      }

      Ok(())
    }
  }

  fn confirmation(jobs: &Tasks) -> Result<Confirmation, Box<dyn Error>> {
    let mut pending = jobs.pending.try_borrow_mut()?;
    let answer = pending.take().ok_or("one confirmation")?;

    Ok(answer)
  }

  #[test]
  fn cancelling_conversion_drops_the_command_until_a_new_confirmation()
  -> Result<(), Box<dyn Error>> {
    let folder = Path::new("/media/fixture files");
    let Ok(place) = Place::new("Fixture", folder.to_path_buf());
    let Ok(standing) = Standing::of(vec![place]);
    let console_actor::Booted { actor, scope, .. } =
      console_actor::HostWorkers::run(console_actor::boot::<Files, _>(standing))?;
    let Ok(row) = one_format_row(&actor, 0, folder, Line(LINE));
    let activate = match row.does {
      Some(Handler::Call(activate)) => activate,
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
        return Err(Box::<dyn Error>::from("the row must ask before starting"));
      }
    };
    let jobs = Tasks::default();

    assert_eq!(activate(&jobs), ActionOutcome::Stay);
    let cancelled = confirmation(&jobs)?;
    drop(cancelled);
    let awaiting = jobs.commands.try_borrow()?;
    assert!(awaiting.is_empty());
    drop(awaiting);

    assert_eq!(activate(&jobs), ActionOutcome::Stay);
    let accepted = confirmation(&jobs)?;
    accepted(&jobs, 0);
    let queued = jobs.commands.try_borrow()?;
    assert_eq!(
      queued.as_slice(),
      [Work::File {
        path: "/media/fixture files".to_owned(),
        operation: FileOperation::ConvertFolder
      }]
    );
    let Ok(()) = console_actor::HostWorkers::run(scope.close());

    Ok(())
  }

  fn pasted(holding: &Holding, destination: &Path) -> Result<(), Box<dyn Error>> {
    let jobs = paste_jobs(holding, destination).map_err(|fault| fault.to_string())?;

    for work in jobs {
      let entry =
        console_operating_system_linux::program_runtime::background_job::queue::Entry::capture(
          work,
        )?;
      crate::transfer::perform(&entry)?;
    }

    Ok(())
  }

  #[test]
  fn paste_copies_and_moves_the_link_itself() -> Result<(), Box<dyn Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("files-paste"),
    )?;
    let copies = folder.join("copies and spaces");
    let moves = folder.join("moves");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&copies),
    )?;
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&moves),
    )?;
    let target = folder.join("original.txt");
    let source = folder.join("source link");
    LocalFiles::run(console_core_atomic_writes::whole(
      &target,
      b"original fixture",
    ))?;
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::symbolic_link("original.txt", &source),
    )?;

    let Ok(copy) = Holding::many(vec![source.clone()], Carrying::ToCopy);
    pasted(&copy, &copies)?;
    let copied = copies.join("source link");
    let copied_link = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_link(&copied),
    )?;
    assert_eq!(copied_link, Path::new("original.txt"));

    let Ok(moving) = Holding::many(vec![copied.clone()], Carrying::ToMove);
    pasted(&moving, &moves)?;
    let moved_link = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_link(moves.join("source link")),
    )?;
    assert_eq!(moved_link, Path::new("original.txt"));
    assert!(
      matches!(console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::link_metadata(copied)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );
    let original = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&target),
    )?;
    let source_link = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_link(source),
    )?;
    assert_eq!(original, b"original fixture");
    assert_eq!(source_link, Path::new("original.txt"));
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      folder,
    ))?;

    Ok(())
  }

  #[test]
  fn transfers_reject_replaced_inputs_and_never_overwrite_a_collision()
  -> Result<(), Box<dyn Error>> {
    use console_core_atomic_writes::{filesystem, whole};
    use console_operating_system_linux::program_runtime::background_job::queue::Entry;
    let path = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("transfer-check"),
    )?;
    let Ok(owner) = filesystem::TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("cleaning up transfer test: {fault}")
    });
    let output = owner.join("output");
    LocalFiles::run(filesystem::create_directory(&output))?;
    let source = owner.join("source");
    let target = output.join("source");
    LocalFiles::run(whole(&source, b"first"))?;
    let from = source.to_str().ok_or("source")?;
    let into = output.to_str().ok_or("output")?;
    let work = Work::File {
      path: from.to_owned(),
      operation: FileOperation::Move {
        into: into.to_owned(),
      },
    };
    let original = Entry::capture(work.clone())?;
    LocalFiles::run(whole(&source, b"replacement"))?;
    assert!(
      matches!(crate::transfer::perform(&original),Err(fault) if fault.kind() == std::io::ErrorKind::Other)
    );
    let next = Entry::capture(work)?;
    LocalFiles::run(whole(&target, b"unrelated"))?;
    assert!(
      matches!(crate::transfer::perform(&next),Err(fault) if fault.kind() == std::io::ErrorKind::AlreadyExists)
    );
    let unchanged = LocalFiles::run(filesystem::read(&source))?;
    let preserved = LocalFiles::run(filesystem::read(&target))?;
    assert_eq!(unchanged, b"replacement");
    assert_eq!(preserved, b"unrelated");
    owner.remove()?;
    Ok(())
  }

  #[test]
  fn a_path_that_is_not_text_never_becomes_a_paste_jobs() {
    let source = PathBuf::from(OsStr::from_bytes(b"/fixture/name\xff"));
    let Ok(holding) = Holding::many(vec![source], Carrying::ToMove);

    assert!(matches!(
      paste_jobs(&holding, Path::new("/fixture/into")),
      Err(_not_text)
    ));
  }
}
