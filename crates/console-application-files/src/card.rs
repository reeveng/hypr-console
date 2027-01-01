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

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_atomic_writes::LocalFiles;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_synchronization::nonpoison::{try_guard, unpoison};
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::doing::{self, Carrying, FileAction, Holding, ProgramUse};
use crate::listing::{self, Entry, Room, Worth};
use crate::looking::{self, Found};
use crate::mount_watch;
use crate::paths::{self, ChildName, InvalidName, NonTextPath};
use crate::places::{self, Mount, MountChange, Place, WANTED};
use crate::standing::{
  self, Closes, Destination, Files, FilesEffect, FilesEvent, HERE_START, LINE, Line,
  ListingEvent, NavigationEvent, Standing, WAYS_START, closes, first_thing,
};
use crate::thumbnails;
use console_core_state_machine::portable;
use console_panel_user_interface::background_job::{self, schedule};
use console_program_contract::background_job::{FileOperation, Work};
use console_program_contract::message_storage::{self, Owned, Storage};
const FILES_APP: console_notifications_client::Application =
  console_notifications_client::Application("Files");
use console_core_concurrency_actors::Actor;
mod positions;
mod search;
use console_device_internal_programs::InternalProgram;
use console_device_locations::Folder;
use console_device_locations::LocalPlaces;
use console_device_default_applications::editors::{self, Application};
use console_panel_user_interface::card::Card;
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{
  ActionOutcome, Answer, Aside, Confirmation, Handler, Heading, Initial, Page, Picture, Row,
  Rows, Showing, Subject, TabUpdate,
};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;
use console_program_contract::{Effect, Event};
use positions::PositionWriter;

#[derive(Clone)]
struct ActorAddress {
  actor: Actor<Files>,
  saving: positions::Address,
}

impl ActorAddress {
  fn remember(&self, revision: u64, view: String) -> Result<(), Never> {
    self.saving.save(revision, view)
  }
}

fn standing_of(held: &ActorAddress) -> Result<Standing, Never> {
  match held.actor.get() {
    Ok(standing) => Ok(standing),
    Err(_the_actor_has_gone) => {
      console_core_logging::warn!("the panel's own state is missing, so it drew nothing");

      Standing::of(Vec::new())
    }
  }
}

fn decided(held: &ActorAddress, heard: FilesEvent) -> Result<Vec<Effect<FilesEffect>>, Never> {
  Ok(match held.actor.send(Event::Custom(heard)) {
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
    let Ok(()) = one_effect(held, showing, effect);
  }

  Ok(())
}

fn one_effect(
  held: &ActorAddress,
  showing: &dyn Showing,
  effect: Effect<FilesEffect>,
) -> Result<(), Never> {
  match effect {
    Effect::Custom(FilesEffect::Replace(row)) => {
      let Ok(row_2) = console_core_number_conversion::fitted(row);
      showing.replace(row_2);

      Ok(())
    }
    Effect::Custom(FilesEffect::ForgetTyping) => {
      showing.forget_typing();

      Ok(())
    }
    Effect::Custom(FilesEffect::WantingPictures(here)) => wanting_pictures(showing, &here),
    Effect::Custom(FilesEffect::Remember { revision, view }) => held.remember(revision, view),
    Effect::Custom(FilesEffect::Find(_) | FilesEffect::RefreshSearch)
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
    | Effect::Stop(_) => Ok(()),
  }
}

fn quietly(held: &ActorAddress, heard: FilesEvent) -> Result<(), Never> {
  let Ok(effects) = decided(held, heard);
  let Ok(updates) = standing::session_updates(effects);

  for (revision, view) in updates {
    let Ok(()) = held.remember(revision, view);
  }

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

fn stand_where_asked(held: &ActorAddress, tab: u32, showing: &dyn Showing) -> Result<(), Never> {
  let here = here_of(held, tab)?;
  let Ok(things) = LocalFiles::run(listing::read(&here, None));
  let names = things.into_iter().map(|thing| thing.name).collect();

  press(
    held,
    FilesEvent::Listing(ListingEvent::Arrived { tab, names }),
    showing,
  )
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
    FilesEvent::Navigation(NavigationEvent::Opened {
      tab,
      onto,
      row: row.0,
    }),
    showing,
  )
}

fn home() -> Result<Vec<Place>, Never> {
  let Ok(hers) = LocalPlaces::run(console_device_locations::home());

  match hers {
    Some(home) => listed(&home),
    None => Ok(Vec::new()),
  }
}

fn listed(home: &Path) -> Result<Vec<Place>, Never> {
  let each = [
    Folder::Documents,
    Folder::Downloads,
    Folder::Music,
    Folder::Pictures,
    Folder::Videos,
  ];
  let (home_title, rest) = match WANTED.split_first() {
    Some((home_title, rest)) => (home_title, rest),
    None => return Ok(Vec::new()),
  };
  let mut said: Vec<(&str, Option<PathBuf>)> = vec![(*home_title, Some(home.to_path_buf()))];

  said.extend(rest.iter().copied().zip(each.map(|folder| {
    let Ok(at) = LocalPlaces::run(folder.under(home));

    Some(at)
  })));

  let wanted = places::wanted_at(home, &said)?;

  places::existing(wanted, |path| {
    match LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(path)) {
      Ok(metadata) => metadata.is_dir(),
      Err(_unavailable) => false,
    }
  })
}

fn cache_store() -> Result<PathBuf, Never> {
  let Ok(cache) = LocalPlaces::run(console_device_locations::Base::Cache.user());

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

struct ArchivePlace<'a> {
  folder: &'a Path,
  source: &'a str,
  stem: String,
}

fn extraction(path: &Path) -> Result<Option<Work>, Never> {
  let Ok(place) = archive_place(path);

  match place {
    Some(place_2) => free_destination(place_2),
    None => Ok(None),
  }
}

fn archive_place(path: &Path) -> Result<Option<ArchivePlace<'_>>, Never> {
  Ok(
    match (
      path.parent(),
      path.file_name().and_then(std::ffi::OsStr::to_str),
      path.to_str(),
    ) {
      (Some(folder), Some(name), Some(source)) => {
        let Ok(stem) = crate::unzipping::named_for(name);

        Some(ArchivePlace {
          folder,
          source,
          stem,
        })
      }
      (_, _, _) => None,
    },
  )
}

fn free_destination(place: ArchivePlace<'_>) -> Result<Option<Work>, Never> {
  let Ok(names) = crate::unzipping::candidates(&place.stem);

  for proposed in names {
    let found = proposed_work(&place, &proposed)?;

    match found {
      Some(work) => return Ok(Some(work)),
      None => {}
    }
  }

  Ok(None)
}

fn proposed_work(place: &ArchivePlace<'_>, proposed: &str) -> Result<Option<Work>, Never> {
  let child = match ChildName::new(proposed) {
    Ok(child) => child,
    Err(InvalidName) => return Ok(None),
  };
  let destination = place.folder.join(child);

  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(
    &destination,
  )) {
    Err(fault) => missing_destination(&destination, place.source, fault),
    Ok(_) => Ok(None),
  }
}

fn missing_destination(
  destination: &Path,
  source: &str,
  fault: std::io::Error,
) -> Result<Option<Work>, Never> {
  Ok(match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => destination.to_str().map(|into| Work::File {
      path: source.to_owned(),
      operation: FileOperation::Extract {
        folder: into.to_owned(),
      },
    }),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("choosing extraction destination: {fault}");

      None
    }
  })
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

fn plain_rows(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  jobs: &background_job::Snapshot,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let held_now = standing_of(held)?;
  heading_rows(held, tab, &held_now, &mut rows)?;
  holding_row(held, tab, here, &held_now, &mut rows)?;
  job_rows(here, &mut rows, jobs)?;

  thing_rows(held, tab, here, rows)
}

fn heading_rows(
  held: &ActorAddress,
  tab: u32,
  held_now: &Standing,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  let above = standing::above(held_now, tab)?;
  let called = standing::called(held_now, tab)?;

  match above {
    Some(above_2) => push_heading(held, tab, (&above_2, &called), rows),
    None => Ok(()),
  }
}

fn push_heading(
  held: &ActorAddress,
  tab: u32,
  (above, called): (&str, &str),
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  let leaving = held.clone();
  let Ok(back) = Row::back(above, move |showing| {
    let Ok(()) = went_up(&leaving, tab, showing);
  });
  let row = here_too(held, tab, back)?;
  let Ok(naming) = Row::naming(called, Aside(""));
  rows.push(row);
  rows.push(naming);

  Ok(())
}

fn holding_row(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  held_now: &Standing,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  match &held_now.holding {
    Some(holding) => push_holding(held, tab, here, holding, rows),
    None => Ok(()),
  }
}

fn push_holding(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  holding: &Holding,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  let put_down = put_down_row(held, holding, here)?;
  let row = here_too(held, tab, put_down)?;
  rows.push(row);

  Ok(())
}

fn job_rows(
  here: &Path,
  rows: &mut Vec<Row>,
  jobs: &background_job::Snapshot,
) -> Result<(), Never> {
  match jobs {
    background_job::Snapshot::Ready(_) => {}
    background_job::Snapshot::Empty
    | background_job::Snapshot::Reading(_)
    | background_job::Snapshot::Failed { .. } => {
      let Ok(row) = background_job::unavailable();
      rows.push(row);
    }
  }

  let Ok(previous) = jobs.snapshot();
  let listing = match previous {
    Some(listing) => listing,
    None => return Ok(()),
  };

  append_file_jobs(here, rows, jobs, listing)
}

fn append_file_jobs(
  here: &Path,
  rows: &mut Vec<Row>,
  jobs: &background_job::Snapshot,
  listing: &background_job::Listing,
) -> Result<(), Never> {
  for job in &listing.entries {
    let Ok(shown) = shown_job(here, &job.work);

    match shown {
      JobShown::Yes => {
        let Ok(row) = background_job::observed_row(jobs, job);
        rows.push(row);
      }
      JobShown::No => {}
    }
  }

  Ok(())
}

fn shown_job(here: &Path, work: &Work) -> Result<JobShown, Never> {
  match work {
    Work::File { path, operation } => job_visible(
      JobPlace {
        source: Path::new(path),
        here,
      },
      operation,
    ),
    Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
    | Work::Install { .. }
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
    | Work::Artwork { .. }
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
    | Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }) => {
      Ok(JobShown::No)
    }
  }
}

enum JobShown {
  Yes,
  No,
}

impl From<bool> for JobShown {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

struct JobPlace<'a> {
  source: &'a Path,
  here: &'a Path,
}

fn job_visible(place: JobPlace<'_>, operation: &FileOperation) -> Result<JobShown, Never> {
  Ok(JobShown::from(match operation {
    FileOperation::ConvertFolder => place.source == place.here,
    FileOperation::Copy { into } | FileOperation::Move { into } => Path::new(into) == place.here,
    FileOperation::RenderWallpaper | FileOperation::Extract { .. } => {
      place.source.parent() == Some(place.here)
    }
  }))
}

fn thing_rows(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  mut rows: Vec<Row>,
) -> Result<Vec<Row>, Never> {
  let Ok(things) = LocalFiles::run(listing::read(here, None));
  let room = listing::wants_room(&things)?;
  let Ok(store) = cache_store();
  push_things(
    Listing {
      held,
      tab,
      here,
      store: &store,
      room,
    },
    things,
    &mut rows,
  )?;

  finish_plain(held, tab, here, rows, room)
}

struct Listing<'a> {
  held: &'a ActorAddress,
  tab: u32,
  here: &'a Path,
  store: &'a Path,
  room: Room,
}

fn push_things(
  listing: Listing<'_>,
  things: Vec<Entry>,
  rows: &mut Vec<Row>,
) -> Result<(), Never> {
  for thing in things {
    let Ok(many) = console_core_number_conversion::fitted::<_, u32>(rows.len());
    let at = many.within_limits_add(LINE);
    let picture = picture(listing.store, listing.here, &thing, listing.room)?;
    let row = thing_row(ThingRow {
      held: listing.held,
      tab: listing.tab,
      here: listing.here,
      thing: &thing,
      at: Line(at),
      picture: &picture,
    })?;
    rows.push(row);
  }

  Ok(())
}

fn finish_plain(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  mut rows: Vec<Row>,
  room: Room,
) -> Result<Vec<Row>, Never> {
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

fn found_rows(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  folder: &str,
  view: standing::search::View,
) -> Result<Vec<Row>, Never> {
  let Ok(way_back) = search_back(held, tab, folder);
  let mut rows = vec![way_back];
  use crate::standing::search::View;

  let found = match view {
    View::Idle => Vec::new(),
    View::Searching(found) => found,
    View::Ready(found) => return ready_results(held, tab, here, rows, found),
    View::Unavailable => {
      let Ok(unavailable) = Row::placeholder("Search unavailable");
      rows.push(unavailable);
      return Ok(rows);
    }
  };
  let Ok(mut shown) = filled_results(held, tab, here, rows, found);
  let Ok(progress) = Row::placeholder("Searching…");
  shown.push(progress);
  Ok(shown)
}

fn ready_results(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  mut rows: Vec<Row>,
  found: Vec<Found>,
) -> Result<Vec<Row>, Never> {
  match found.as_slice() {
    [] => {
      let Ok(empty) = Row::placeholder("No Results");
      rows.push(empty);
      Ok(rows)
    }
    [_, ..] => filled_results(held, tab, here, rows, found),
  }
}

fn search_back(held: &ActorAddress, tab: u32, folder: &str) -> Result<Row, Never> {
  let leaving = held.clone();

  Row::back(folder, move |showing| {
    let Ok(()) = stopped_looking(&leaving, tab, showing);
  })
}

fn timing(what: &'static str) -> Result<console_program_response_times::Waiting, Never> {
  use console_program_response_times::{LocalTiming, Wait, Waiting, observation};

  let Ok(context) = LocalTiming::run(observation::here());
  let Ok(mut timing) = LocalTiming::run(Waiting::here(Wait { who: "files", what }));
  let Ok(()) = timing.observed(context);
  Ok(timing)
}

fn filled_results(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  rows: Vec<Row>,
  found: Vec<Found>,
) -> Result<Vec<Row>, Never> {
  use console_program_response_times::LocalTiming;

  match found.as_slice() {
    [] => return Ok(rows),
    [_, ..] => {}
  }

  let Ok(mut elapsed) = timing("search rows");
  let Ok(store) = cache_store();
  let things: Vec<Entry> = found.iter().map(|one| one.thing.clone()).collect();
  let room = listing::wants_room(&things)?;
  let mut thumbnails = console_core_time::Duration::ZERO;
  let mut rows_2 = rows;
  append_found(
    FoundDraw {
      held,
      tab,
      here,
      store: &store,
      room,
    },
    found,
    &mut rows_2,
    &mut thumbnails,
  )?;
  let Ok(adjusted) = with_the_room(rows_2, room);
  let Ok(()) = LocalTiming::run(elapsed.mark("result rows"));
  let Ok(thumbnail_us) = console_core_number_conversion::fitted::<_, u64>(thumbnails.as_micros());
  let Ok(()) = elapsed.counted("thumbnail_lookup_us", thumbnail_us);
  let Ok(()) = finish_search_timing(elapsed);

  Ok(adjusted)
}

struct FoundDraw<'a> {
  held: &'a ActorAddress,
  tab: u32,
  here: &'a Path,
  store: &'a Path,
  room: Room,
}

fn append_found(
  draw: FoundDraw<'_>,
  found: Vec<Found>,
  rows: &mut Vec<Row>,
  thumbnails: &mut console_core_time::Duration,
) -> Result<(), Never> {
  for one in found {
    let Ok(()) = append_one(&draw, &one, rows, thumbnails);
  }

  Ok(())
}

fn append_one(
  draw: &FoundDraw<'_>,
  one: &Found,
  rows: &mut Vec<Row>,
  thumbnails: &mut console_core_time::Duration,
) -> Result<(), Never> {
  let located = locate_found(one, draw.here)?;

  match located {
    Some(at) => push_found(draw, one, &at, rows, thumbnails),
    None => Ok(()),
  }
}

fn locate_found(one: &Found, here: &Path) -> Result<Option<PathBuf>, Never> {
  Ok(match one.at(here) {
    Ok(at) => Some(at),
    Err(InvalidName) => None,
  })
}

fn push_found(
  draw: &FoundDraw<'_>,
  one: &Found,
  at: &Path,
  rows: &mut Vec<Row>,
  thumbnails: &mut console_core_time::Duration,
) -> Result<(), Never> {
  let holding = match at.parent() {
    Some(holding) => holding.to_path_buf(),
    None => draw.here.to_path_buf(),
  };
  let picture = timed_picture(draw, &holding, one, thumbnails)?;
  let row = found_row(draw.held, draw.tab, one, at, &picture)?;
  rows.push(row);

  Ok(())
}

fn timed_picture(
  draw: &FoundDraw<'_>,
  holding: &Path,
  one: &Found,
  thumbnails: &mut console_core_time::Duration,
) -> Result<Picture, Never> {
  use console_core_time::MonotonicClock;
  use console_program_response_times::LocalTiming;

  let Ok(started) = LocalTiming.now();
  let picture = picture(draw.store, holding, &one.thing, draw.room)?;
  let Ok(finished) = LocalTiming.now();
  *thumbnails = thumbnails.within_limits_add(finished.time_since_or_zero(started));

  Ok(picture)
}

fn finish_search_timing(mut timing: console_program_response_times::Waiting) -> Result<(), Never> {
  use console_program_response_times::{LocalTiming, monotonic_now};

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
  timing: &mut console_program_response_times::Waiting,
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

  timing.add_note(console_program_response_times::Note {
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
    places::Is::AFolder => folder_found(held, tab, one, &aside)?,
    places::Is::AFile => file_found(one, path, &aside)?,
  };

  row.picturing(picture.clone())
}

fn folder_found(held: &ActorAddress, tab: u32, one: &Found, aside: &str) -> Result<Row, Never> {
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
      FilesEvent::Navigation(NavigationEvent::Walked {
        tab,
        steps: steps_2,
      }),
      showing,
    );
  });
  let Ok(row) = Row::new(&one.thing.name, Aside(aside), walks);
  let Ok(opens) = row.opening();

  Ok(opens)
}

fn file_found(one: &Found, path: &Path, aside: &str) -> Result<Row, Never> {
  let said = match paths::text(path) {
    Ok(said) => said,
    Err(_unavailable) => return Row::placeholder("This file name cannot be opened"),
  };
  let Ok(opens) = console_device_default_applications::opening::arguments(said);
  let Ok(row) = Row::new(&one.thing.name, Aside(aside), Handler::Run(opens));

  Ok(row)
}

fn stopped_looking(held: &ActorAddress, tab: u32, showing: &dyn Showing) -> Result<(), Never> {
  press(
    held,
    FilesEvent::Navigation(NavigationEvent::Back { tab }),
    showing,
  )
}

fn picture(store: &Path, here: &Path, thing: &Entry, room: Room) -> Result<Picture, Never> {
  match room {
    Room::Spared => Ok(Picture::None),
    Room::Retained => retained_picture(store, here, thing),
  }
}

fn retained_picture(store: &Path, here: &Path, thing: &Entry) -> Result<Picture, Never> {
  let Ok(location) = thing.kind();

  match location {
    places::Is::AFolder => Ok(Picture::Named(Icon::Folder)),
    places::Is::AFile => file_picture(store, here, thing),
  }
}

fn file_picture(store: &Path, here: &Path, thing: &Entry) -> Result<Picture, Never> {
  let worth = thing.worth_a_picture()?;

  match worth {
    Worth::APicture => stored_picture(store, here, thing),
    Worth::ItsNameAlone => Ok(Picture::Space),
  }
}

fn stored_picture(store: &Path, here: &Path, thing: &Entry) -> Result<Picture, Never> {
  let name = match ChildName::new(&thing.name) {
    Ok(name) => name,
    Err(InvalidName) => return Ok(Picture::Space),
  };
  let Ok(found) = LocalFiles::run(thumbnails::find_thumbnail(store, &here.join(name)));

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

struct ThingRow<'a> {
  held: &'a ActorAddress,
  tab: u32,
  here: &'a Path,
  thing: &'a Entry,
  at: Line,
  picture: &'a Picture,
}

fn thing_row(row: ThingRow<'_>) -> Result<Row, Never> {
  let tab = row.tab;
  let here = row.here;
  let thing = row.thing;
  let at = row.at;
  let picture = row.picture;
  let child = match ChildName::new(&thing.name) {
    Ok(child) => child,
    Err(InvalidName) => return Row::placeholder("Invalid file name"),
  };
  let path = here.join(child);
  let key = match paths::text(&path) {
    Ok(key) => key,
    Err(_unavailable) => return Row::placeholder("This path cannot be passed to a file action"),
  };

  let Ok(opening) = opening_row(&row, key);

  let actor = row.held.clone();
  let selected = thing.clone();
  let Ok(pictured) = opening.picturing(picture.clone());
  let Ok(selectable) = pictured.selectable(key);

  selectable.offering(move |showing| {
    let onto = Destination::Ways {
      thing: selected.clone(),
      from: at.0,
    };

    let Ok(()) = look(&actor, tab, onto, showing, Line(WAYS_START));

    ActionOutcome::Stay
  })
}

fn opening_row(row: &ThingRow<'_>, key: &str) -> Result<Row, Never> {
  let Ok(aside) = listing::aside(row.thing);
  let tab = row.tab;
  let at = row.at;
  let thing = row.thing;
  let Ok(location) = thing.kind();

  match location {
    places::Is::AFolder => {
      let actor = row.held.clone();
      let name = thing.name.clone();

      let Ok(enters) = Handler::and_stay(move |showing| {
        let Ok(()) = press(
          &actor,
          FilesEvent::Navigation(NavigationEvent::Entered {
            tab,
            name: name.clone(),
            at: at.0,
          }),
          showing,
        );
      });
      let Ok(folder) = Row::new(&thing.name, Aside(&aside), enters);
      folder.opening()
    }
    places::Is::AFile => {
      let Ok(opens) = console_device_default_applications::opening::arguments(key);
      Row::new(&thing.name, Aside(&aside), Handler::Run(opens))
    }
  }
}

enum PasteFailure<'a, E> {
  Path(NonTextPath<'a>),
  Storage(E),
}

#[must_use = "this effect does nothing until it is run"]
fn plan_paste<'a, S: Storage<'a>>(
  holding: &'a Holding,
  here: &'a Path,
) -> impl portable::Effect<S::List<Work<S::Text>>, PasteFailure<'a, S::Error>, S> {
  move |store: &mut S| {
    let into = paths::text(here).map_err(PasteFailure::Path)?;
    let mut jobs = store
      .list_for(&holding.paths)
      .map_err(PasteFailure::Storage)?;

    for source in &holding.paths {
      let work = paste_job(store, source, into, holding.moving)?;
      store.push(&mut jobs, work).map_err(PasteFailure::Storage)?;
    }

    Ok(jobs)
  }
}

fn paste_job<'a, S: Storage<'a>>(
  store: &mut S,
  source: &'a Path,
  into: &'a str,
  carrying: Carrying,
) -> Result<Work<S::Text>, PasteFailure<'a, S::Error>> {
  let path = paths::text(source).map_err(PasteFailure::Path)?;
  let operation = match carrying {
    Carrying::ToMove => FileOperation::Move { into },
    Carrying::ToCopy => FileOperation::Copy { into },
  };
  let request = message_storage::job(Work::File { path, operation });
  portable::Effect::run(request, store).map_err(PasteFailure::Storage)
}

fn paste_jobs<'a>(holding: &'a Holding, here: &'a Path) -> Result<Vec<Work>, NonTextPath<'a>> {
  let request = portable::Effect::provide(plan_paste(holding, here), Owned);

  match portable::Effect::run(request, &mut ()) {
    Ok(jobs) => Ok(jobs),
    Err(PasteFailure::Path(path)) => Err(path),
    Err(PasteFailure::Storage(never)) => match never {},
  }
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
    let Ok(()) = create_named(
      NewFolder {
        held: &held_2,
        tab,
        here: &here_2,
        from,
      },
      showing_2,
      word,
    );
  })?;

  showing.ask_aloud(NEW_FOLDER, Initial(""), answer);

  Ok(())
}

struct NewFolder<'a> {
  held: &'a ActorAddress,
  tab: u32,
  here: &'a Path,
  from: Line,
}

fn create_named(folder: NewFolder<'_>, showing: &dyn Showing, word: &str) -> Result<(), Never> {
  let Ok(made) = folder_path(folder.here, word, showing);
  let made_3 = match made {
    Some(made_2) => made_2,
    None => return Ok(()),
  };
  let Ok(()) = back_to_the_folder(folder.held, folder.tab, showing, folder.from);
  let Ok(making) = Command::external(Program::Mkdir, &["--", &made_3]);
  let Ok(task) = Task::of(making);
  showing.run(task);

  Ok(())
}

fn folder_path(here: &Path, word: &str, showing: &dyn Showing) -> Result<Option<String>, Never> {
  let Ok(name) = console_core_file_names::a_name(word);

  match name {
    Some(name_2) => named_folder(here, &name_2, showing),
    None => Ok(None),
  }
}

fn named_folder(here: &Path, name: &str, showing: &dyn Showing) -> Result<Option<String>, Never> {
  let child = match ChildName::new(name) {
    Ok(child) => child,
    Err(InvalidName) => return Ok(None),
  };
  let at = here.join(child);

  match paths::text(&at) {
    Ok(made) => Ok(Some(made.to_string())),
    Err(fault) => {
      let Ok(()) = showing.notify(
        FILES_APP,
        "Could not create folder",
        Some(&fault.to_string()),
      );

      Ok(None)
    }
  }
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

  let Ok(terminal) = restricted_terminal(here);
  Ok(vec![way_back, new_folder, downloads_format, terminal])
}

fn restricted_terminal(here: &Path) -> Result<Row, Never> {
  let folder = match here.to_str() {
    Some(folder) => folder,
    None => return Row::placeholder("This folder cannot open in a restricted terminal"),
  };
  let Ok(terminal) = Program::Alacritty.name();
  let Ok(security) = InternalProgram::Security.name();
  let Ok(shell) = Program::Sh.name();
  let Ok(start) = Handler::run(&[
    terminal,
    "--hold",
    "-e",
    security,
    "run",
    "read",
    folder,
    &format!("/usr/bin/{shell}"),
    "-i",
  ]);
  Row::new("Restricted Terminal", Aside("Read only, offline"), start)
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

      let Ok(()) = showing_2.notify(FILES_APP, &format!("Converting {named}…"), None);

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
  let Ok(folder) = called(held, tab);
  let leaving = held.clone();
  let Ok(aside) = listing::aside(thing);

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
  let Ok(ways) = doing::ways(thing);
  let Ok((detected, editors)) = way_rows_detected(thing);
  let Ok(preferred) = preferred_editor(detected, &editors);

  for deed in ways {
    let request = DeedRow {
      held,
      tab,
      thing,
      from,
      path: &path,
      deed,
    };
    let Ok(action) = action_row(request, &editors, preferred);
    rows.extend(action);
  }

  let Ok(new_folder) = new_folder_row(held, tab, here, from);
  let Ok(downloads_format) = one_format_row(held, tab, here, from);

  let Ok(naming_2) = Row::naming(&format!("In {folder}"), Aside(""));

  rows.push(naming_2);
  rows.push(new_folder);
  rows.push(downloads_format);

  Ok(rows)
}

fn preferred_editor<'a>(
  detected: Option<&console_device_content_types::MimeType>,
  editors: &'a [Application],
) -> Result<Option<&'a Application>, Never> {
  let mime = match detected {
    Some(mime) => mime,
    None => return Ok(None),
  };
  let Ok(kind) = editors::Kind::of(mime);

  match kind {
    Some(category) => editors::LocalDefaults::run(category.preferred(mime, editors)),
    None => Ok(None),
  }
}

fn action_row(
  row: DeedRow<'_>,
  choices: &[Application],
  preferred: Option<&Application>,
) -> Result<Option<Row>, Never> {
  match (row.deed, choices, preferred) {
    (FileAction::Edit, _, Some(editor)) => {
      let Ok(says) = row.deed.says();
      let Ok(launch) = launch_with(editor, row.path);
      Row::new(says, Aside(&editor.says), launch).map(Some)
    }
    (FileAction::Edit, _, None) | (FileAction::EditWith, [], _) => Ok(None),
    _ => deed_row(row).map(Some),
  }
}

fn way_rows_detected(
  thing: &Entry,
) -> Result<(Option<&console_device_content_types::MimeType>, Vec<Application>), Never> {
  let Ok(detected) = thing.mime();
  let editors = match detected {
    Some(mime) => {
      console_device_default_applications::LocalDesktopPreferences::run(editors::choices(mime))?
    }
    None => Vec::new(),
  };
  Ok((detected, editors))
}

struct ProgramRows<'a> {
  held: &'a ActorAddress,
  tab: u32,
  thing: &'a Entry,
  from: Line,
  here: &'a Path,
  use_: ProgramUse,
}

fn program_rows(rows: ProgramRows<'_>) -> Result<Vec<Row>, Never> {
  let held = rows.held;
  let tab = rows.tab;
  let thing = rows.thing;
  let from = rows.from;
  let here = rows.here;
  let use_ = rows.use_;
  let name = match ChildName::new(&thing.name) {
    Ok(name) => name,
    Err(InvalidName) => return Ok(Vec::new()),
  };
  let path = here.join(name);
  let leaving = held.clone();
  let Ok((going_back, deed)) = program_rows_going_back(thing, use_);
  let Ok(opens) = deed.says();

  let Ok(way_back) = Row::back(&thing.name, move |showing| {
    let onto = Destination::Ways {
      thing: going_back.clone(),
      from: from.0,
    };

    let Ok(()) = look(&leaving, tab, onto, showing, Line(WAYS_START));
  });
  let Ok(naming) = Row::naming(opens, Aside(""));
  let mut rows_2 = vec![way_back, naming];

  let Ok(detected) = thing.mime();
  let Ok(found) = program_rows_use(use_, detected);

  match found.len() {
    0 => {
      let Ok(row) = program_rows_placeholder(use_);

      rows_2.push(row);

      return Ok(rows_2);
    }
    1.. => {}
  }

  for app in found {
    let Ok(starts) = launch_with(&app, &path);
    let Ok(row) = Row::new(&app.says, Aside(""), starts);

    rows_2.push(row);
  }

  Ok(rows_2)
}

fn program_rows_going_back(
  thing: &Entry,
  use_: ProgramUse,
) -> Result<(Entry, FileAction), Never> {
  let going_back = thing.clone();
  let deed = match use_ {
    ProgramUse::Open => FileAction::OpenWith,
    ProgramUse::Edit => FileAction::EditWith,
  };
  Ok((going_back, deed))
}

fn program_rows_use(
  use_: ProgramUse,
  detected: Option<&console_device_content_types::MimeType>,
) -> Result<Vec<Application>, Never> {
  Ok(match (use_, detected) {
    (ProgramUse::Open, Some(mime)) => crate::open_with::programs(mime)?,
    (ProgramUse::Edit, Some(mime)) => {
      console_device_default_applications::LocalDesktopPreferences::run(editors::choices(mime))?
    }
    (_, None) => Vec::new(),
  })
}

fn program_rows_placeholder(use_: ProgramUse) -> core::result::Result<Row, Never> {
  Row::placeholder(match use_ {
    ProgramUse::Open => "No App Opens This",
    ProgramUse::Edit => "No editor installed for this file",
  })
}

fn launch_with(app: &Application, path: &Path) -> Result<Handler, Never> {
  let desktop = app.path.clone();
  let path_2 = path.to_path_buf();

  Handler::after_close(move || crate::open_with::started(&desktop, &path_2))
}

struct DeedRow<'a> {
  held: &'a ActorAddress,
  tab: u32,
  thing: &'a Entry,
  from: Line,
  path: &'a Path,
  deed: FileAction,
}

fn send_row(thing: &Entry, path: &Path, says: &str) -> Result<Row, Never> {
  let target = match paths::text(path) {
    Ok(target) => target,
    Err(fault) => return Row::placeholder(&fault.to_string()),
  };
  let Ok(program) = Program::LocalSend.name();
  let Ok(installed) = LocalPrograms::run(console_device_external_programs::installed(program));

  match installed {
    console_device_external_programs::Installed::Yes => {}
    console_device_external_programs::Installed::No => {
      return Row::naming(says, Aside("LocalSend unavailable"));
    }
  }

  let Ok((aside, handler)) = share_handler(thing, target);
  Row::new(says, aside, handler)
}

fn share_handler(thing: &Entry, target: &str) -> Result<(Aside<'static>, Handler), Never> {
  let Ok(still) = thing.a_picture();

  match still {
    listing::Still::APicture => {
      let Ok(screenshot) = InternalProgram::Screenshot.name();
      let Ok(send) = Handler::run(&[screenshot, "--share-image", target]);
      Ok((Aside("Still PNG without metadata"), send))
    }
    listing::Still::NotOne => {
      let Ok(arguments) = Program::LocalSend.arguments(&[target]);
      Ok((Aside("LocalSend · original file"), Handler::Run(arguments)))
    }
  }
}

fn open_row(path: &Path, says: &str) -> Result<Row, Never> {
  let target = match paths::text(path) {
    Ok(target) => target,
    Err(_unavailable) => return Row::placeholder("This file name cannot be opened"),
  };
  let Ok(opens) = console_device_default_applications::opening::arguments(target);
  Row::new(says, Aside(""), Handler::Run(opens))
}

fn deed_row(row: DeedRow<'_>) -> Result<Row, Never> {
  let held = row.held;
  let tab = row.tab;
  let thing = row.thing;
  let from = row.from;
  let path = row.path;
  let deed = row.deed;
  let Ok(says) = deed.says();

  match deed {
    FileAction::Open => return open_row(path, says),
    FileAction::SendToDevice => return send_row(thing, path, says),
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
    let Ok(()) = perform(Deed {
      held: &held_2,
      tab,
      thing: &thing_2,
      from,
      path: &path_2,
      deed,
      showing,
    });
  });
  let Ok(row_2) = Row::new(says, Aside(""), does);

  Ok(match deed {
    FileAction::OpenWith | FileAction::EditWith => {
      let Ok(opens) = row_2.opening();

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
    | FileAction::Wallpaper => row_2,
  })
}

struct Deed<'a> {
  held: &'a ActorAddress,
  tab: u32,
  thing: &'a Entry,
  from: Line,
  path: &'a Path,
  deed: FileAction,
  showing: &'a dyn Showing,
}

fn perform(deed: Deed<'_>) -> Result<(), Never> {
  match paths::text(deed.path) {
    Ok(target) => deed.apply(target),
    Err(unavailable) => deed.showing.notify(
      FILES_APP,
      "Could not use that path",
      Some(&unavailable.to_string()),
    ),
  }
}

impl Deed<'_> {
  fn apply(&self, target: &str) -> Result<(), Never> {
    match self.deed {
      FileAction::OpenWith | FileAction::EditWith => {
        let onto = Destination::Programs {
          thing: self.thing.clone(),
          from: self.from.0,
          use_: ProgramUse::from(self.deed == FileAction::EditWith),
        };

        look(self.held, self.tab, onto, self.showing, Line(WAYS_START))
      }
      FileAction::Delete => self.confirm_trash(target),
      FileAction::Rename => self.ask_name(target),
      FileAction::Open | FileAction::Edit | FileAction::SendToDevice => Ok(()),
      FileAction::Copy
      | FileAction::Move
      | FileAction::Select
      | FileAction::Unzip
      | FileAction::Wallpaper => self.in_folder(target),
    }
  }

  fn in_folder(&self, target: &str) -> Result<(), Never> {
    match self.deed {
      FileAction::Copy | FileAction::Move => {
        let carrying = Carrying::from(self.deed == FileAction::Move);
        let Ok(holding) = Holding::of(self.thing, self.path.to_path_buf(), carrying);
        let Ok(()) = quietly(self.held, FilesEvent::Copy(holding));
        back_to_the_folder(self.held, self.tab, self.showing, self.from)
      }
      FileAction::Select => {
        let Ok(()) = back_to_the_folder(self.held, self.tab, self.showing, self.from);
        self.showing.select(vec![target.to_owned()]);
        Ok(())
      }
      FileAction::Unzip => {
        let Ok(()) = back_to_the_folder(self.held, self.tab, self.showing, self.from);
        self.unpack()
      }
      FileAction::Wallpaper => {
        let Ok(()) = back_to_the_folder(self.held, self.tab, self.showing, self.from);
        let Ok(()) = self.showing.notify(
          FILES_APP,
          &format!("{SETTING} {} {AS_WALLPAPER}…", self.thing.name),
          None,
        );
        schedule(
          self.showing,
          FILES_APP,
          Work::File {
            path: target.to_owned(),
            operation: FileOperation::RenderWallpaper,
          },
        )
      }
      FileAction::Open
      | FileAction::Edit
      | FileAction::SendToDevice
      | FileAction::OpenWith
      | FileAction::EditWith
      | FileAction::Delete
      | FileAction::Rename => Ok(()),
    }
  }

  fn unpack(&self) -> Result<(), Never> {
    let Ok(()) = self.showing.notify(
      FILES_APP,
      &format!("{UNZIPPING} {}…", self.thing.name),
      None,
    );
    let Ok(work) = extraction(self.path);

    match work {
      Some(job) => schedule(self.showing, FILES_APP, job),
      None => self
        .showing
        .notify(FILES_APP, "No available folder for this archive", None),
    }
  }

  fn confirm_trash(&self, target: &str) -> Result<(), Never> {
    let held = self.held.clone();
    let tab = self.tab;
    let from = self.from;
    let at = target.to_owned();
    let Ok(says) = self.deed.says();
    let Ok(then) = on_chosen(move |showing, _| {
      let Ok(()) = back_to_the_folder(&held, tab, showing, from);
      let Ok(trashing) = console_operating_system::gio::trash_command(&[at]);
      let Ok(task) = Task::of(trashing);
      showing.run(task);
    });

    self
      .showing
      .sure(doing::SURE, Subject(&self.thing.name), &[says], then);
    Ok(())
  }

  fn ask_name(&self, target: &str) -> Result<(), Never> {
    let held = self.held.clone();
    let tab = self.tab;
    let from = self.from;
    let path = self.path.to_path_buf();
    let was = target.to_owned();

    let Ok(answer) = answer(move |showing, word| {
      let Ok(destination) = rename_destination(&path, word, showing);
      let now = match destination {
        Some(name) => name,
        None => return,
      };
      let Ok(()) = back_to_the_folder(&held, tab, showing, from);
      let Ok(renaming) = Command::external(Program::Mv, &["--", &was, &now]);
      let Ok(task) = Task::of(renaming);
      showing.run(task);
    });

    self
      .showing
      .ask_aloud(&format!("Rename {}", self.thing.name), Initial(""), answer);
    Ok(())
  }
}

fn rename_destination(
  path: &Path,
  word: &str,
  showing: &dyn Showing,
) -> Result<Option<String>, Never> {
  let Ok(name) = console_core_file_names::a_name(word);
  let child = match name.as_deref().map(ChildName::new) {
    Some(Ok(child)) => child,
    Some(Err(InvalidName)) | None => return Ok(None),
  };
  let beside = path.with_file_name(child.as_ref().as_os_str());

  match paths::text(&beside) {
    Ok(target) => Ok(Some(target.to_owned())),
    Err(fault) => {
      let Ok(()) = showing.notify(
        FILES_APP,
        "Could not rename the item",
        Some(&fault.to_string()),
      );
      Ok(None)
    }
  }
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
  press(
    held,
    FilesEvent::Navigation(NavigationEvent::Up { tab }),
    showing,
  )
}

fn answer(then: impl Fn(&dyn Showing, &str) + Send + Sync + 'static) -> Result<Answer, Never> {
  Ok(Arc::new(then))
}

fn on_chosen(
  then: impl FnOnce(&dyn Showing, u32) + Send + Sync + 'static,
) -> Result<Confirmation, Never> {
  Ok(Box::new(then))
}

fn rows(
  reader: &search::Reader,
  held: &ActorAddress,
  tab: u32,
  jobs: &background_job::Snapshot,
) -> Result<Vec<Row>, Never> {
  use standing::search::Snapshot;
  let Ok(snapshot) = reader.rows();

  match snapshot {
    Some(Snapshot::Browse(path, onto)) => browse_rows(held, tab, &path, onto, jobs),
    Some(Snapshot::Search(path, folder, view)) => found_rows(held, tab, &path, &folder, view),
    None => Ok(Vec::new()),
  }
}

fn browse_rows(
  held: &ActorAddress,
  tab: u32,
  here: &Path,
  onto: Destination,
  jobs: &background_job::Snapshot,
) -> Result<Vec<Row>, Never> {
  match onto {
    Destination::Folder => plain_rows(held, tab, here, jobs),
    Destination::Here { from } => here_rows(held, tab, here, Line(from)),
    Destination::Programs { thing, from, use_ } => program_rows(ProgramRows {
      held,
      tab,
      thing: &thing,
      from: Line(from),
      here,
      use_,
    }),
    Destination::Ways { thing, from } => way_rows(held, tab, &thing, Line(from), here),
  }
}

fn pages(held: &ActorAddress) -> Result<Vec<Page>, Never> {
  let standing = standing_of(held)?;
  let titles = standing::titles(&standing)?;
  let mut pages = each_page(held, &titles)?;
  let Ok(()) = ensure_page(&mut pages);

  Ok(pages)
}

fn each_page(held: &ActorAddress, titles: &[String]) -> Result<Vec<Page>, Never> {
  let mut pages: Vec<Page> = Vec::new();

  for (tab, title) in titles.iter().enumerate() {
    let Ok(tab_2) = console_core_number_conversion::fitted::<_, u32>(tab);
    let page = page(held, tab_2, title)?;

    pages.push(page);
  }

  Ok(pages)
}

fn ensure_page(pages: &mut Vec<Page>) -> Result<(), Never> {
  match pages.len() {
    0 => {
      let Ok(empty) = Row::placeholder("No folders are available");
      let Ok(page) = Page::new("Files", Rows::Fixed(vec![empty]));
      pages.push(page);

      Ok(())
    }
    1.. => Ok(()),
  }
}

fn update_mount_tabs(
  held: &ActorAddress,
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
        console_core_number_conversion::fitted::<_, u32>(home.len().within_limits_add(slot));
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
  let event = FilesEvent::Listing(ListingEvent::Places {
    now,
    previous: old_tabs.clone(),
  });
  let Ok(()) = quietly(held, event);
  *previous = mounted;

  let Ok(next_pages) = pages(held);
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

fn page(held: &ActorAddress, tab: u32, title: &str) -> Result<Page, Never> {
  let reading = held.clone();
  let backing = held.clone();
  let arriving = held.clone();

  let Ok(observe) = background_job::observer(
    background_job::LocalJobs,
    background_job::Query::Matching(|work| matches!(work, Work::File { .. })),
  );
  let Ok(standing) = standing_of(held);
  let Ok(owner) = standing.searches.page(tab);
  let Ok(reader) = search::Reader::new(held.actor.clone(), owner, finish_search_timing);
  let Ok(asking) = Rows::computed(move || {
    let Ok(rows) = rows(&reader, &reading, tab, &observe());

    rows
  });

  let Ok(page) = Page::new(title, asking);
  let Ok(watching) =
    console_panel_user_interface::background_job::LocalJobs::run(background_job::watch(page));
  let Ok(on_arrival) = watching.on_arriving(move |showing| {
    let Ok(here) = here_of(&arriving, tab);

    let Ok(()) = wanting_pictures(showing, &here);

    let Ok(()) = stand_where_asked(&arriving, tab, showing);
  });
  let Ok(with_copy) = carried_many(on_arrival, held, FileAction::Copy, Carrying::ToCopy);
  let Ok(with_move) = carried_many(with_copy, held, FileAction::Move, Carrying::ToMove);
  let Ok(with_trash) = with_move.trashing_selected();
  let Ok(navigable) = with_trash.on_back(move |showing| {
    let Ok(was) = standing_of(&backing);

    let Ok(()) = press(
      &backing,
      FilesEvent::Navigation(NavigationEvent::Back { tab }),
      showing,
    );

    let Ok(closes) = closes(&was, tab);

    match closes {
      Closes::Yes => ActionOutcome::Close,
      Closes::No => ActionOutcome::Stay,
    }
  });

  let Ok(onto) = standing::onto(&standing, tab);

  match onto {
    Destination::Folder => {}
    Destination::Here { .. } | Destination::Programs { .. } | Destination::Ways { .. } => {
      return Ok(navigable);
    }
  }

  let refreshing = held.clone();
  let Ok(invalidated) = navigable.on_subscription_refresh(move || {
    let request = standing::search::Request::Invalidate(owner);
    let Ok(()) = quietly(&refreshing, FilesEvent::Search(request));
  });
  folder_page(invalidated, held, tab)
}

fn folder_page(page: Page, held: &ActorAddress, tab: u32) -> Result<Page, Never> {
  let reading = held.clone();
  let observed = held.clone();
  let Ok(positioned) = page.remembering_position(
    move || {
      let Ok(state) = standing_of(&reading);
      let Ok(position) = standing::position(&state, tab);
      position
    },
    move |position| {
      let Ok(()) = quietly(
        &observed,
        FilesEvent::Listing(ListingEvent::Viewed { tab, position }),
      );
    },
  );

  let typing = held.clone();

  positioned.searching(ABOUT, move |showing, word| {
    let heard = FilesEvent::Listing(ListingEvent::Typed {
      tab,
      word: word.to_string(),
    });

    let Ok(()) = press(&typing, heard, showing);
  })
}

fn went_to(standing: &mut Standing, said: &str) -> Result<Option<String>, Never> {
  let path = Path::new(said);

  let metadata = match LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(&path)) {
    Ok(metadata) => metadata,
    Err(_unavailable) => return Ok(None),
  };
  let is = places::Is::from(metadata.is_dir());

  let Ok(leading) = places::leading_to(&standing.places, path, is);

  match leading {
    Some(route) => follow_path(standing, route),
    None => Ok(None),
  }
}

fn follow_path(
  standing: &mut Standing,
  leading: places::Leading,
) -> Result<Option<String>, Never> {
  let Ok(slot) = console_core_number_conversion::index(leading.place);

  for step in &leading.steps {
    let Ok(onto) = first_thing(standing, leading.place);

    let walk = match standing.walks.get_mut(slot) {
      Some(walk) => walk,
      None => return Ok(None),
    };

    let Ok(()) = walk.enter(step, onto);
  }

  standing.stand_on = leading.stand_on.map(|name| (leading.place, name));

  Ok(standing.places.get(slot).map(|place| place.title.clone()))
}

fn restore(
  standing: &mut Standing,
  mut saved: crate::session::View,
) -> Result<Option<String>, Never> {
  let mut opened_at = None;

  for (place, walk) in standing.places.iter().zip(&mut standing.walks) {
    let Ok(()) = restore_on_walk(&saved, &mut opened_at, place);

    let Ok(saved_path) = saved_folder(&saved, place);
    let (folder, steps) = match saved_path {
      Some(paths) => paths,
      None => continue,
    };

    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory(folder),
    ) {
      Ok(_contents) => {}
      Err(fault) => {
        console_core_logging::debug!("files: restoring {}: {fault}", folder.display());
        saved.tabs.remove(&place.path);
        continue;
      }
    }

    let Ok(()) = restore_for_walk(walk, steps);
  }

  standing.recalled = saved;

  Ok(opened_at)
}

fn saved_folder<'a>(
  saved: &'a crate::session::View,
  place: &Place,
) -> Result<Option<(&'a Path, &'a Path)>, Never> {
  let tab = match saved.tabs.get(&place.path) {
    Some(tab) => tab,
    None => return Ok(None),
  };

  Ok(match tab.folder.strip_prefix(&place.path) {
    Ok(steps) => Some((&tab.folder, steps)),
    Err(_outside_place) => None,
  })
}

fn restore_on_walk(
  saved: &crate::session::View,
  opened_at: &mut Option<String>,
  place: &Place,
) -> Result<(), Never> {
  match saved.active.as_ref().cmp(&Some(&place.path)) {
    core::cmp::Ordering::Equal => {
      *opened_at = Some(place.title.clone());
    }
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
  }

  Ok(())
}

fn restore_for_walk(walk: &mut crate::walk::Walk, steps: &Path) -> Result<(), Never> {
  for step in steps {
    match step.to_str() {
      Some(name) => {
        let Ok(()) = walk.enter(name, standing::LINE);
      }
      ::core::option::Option::None => {}
    }
  }

  Ok(())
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

fn open_at(
  opening: &mut Standing,
  asked: Option<&str>,
  saved: Option<crate::session::View>,
) -> Result<Option<String>, Never> {
  match (asked, saved) {
    (Some(path), _) => went_to(opening, path),
    (None, Some(view)) => restore(opening, view),
    (None, None) => Ok(None),
  }
}

struct MountTabs {
  actor: ActorAddress,
  home: Vec<Place>,
  notices: mount_watch::Updates,
  known: Mutex<Option<Vec<Mount>>>,
}

impl MountTabs {
  fn take_snapshot(&self) -> Result<Option<Vec<Mount>>, Never> {
    Ok(try_guard(self.known.try_lock()).and_then(|mut slot| slot.take()))
  }

  fn restore_snapshot(&self, previous: Vec<Mount>) -> Result<(), Never> {
    let mut slot = unpoison(self.known.lock());
    *slot = Some(previous);

    Ok(())
  }

  fn refresh(&self) -> Result<Option<TabUpdate>, Never> {
    let Ok(prior) = self.take_snapshot();
    let mut previous = match prior {
      Some(snapshot) => snapshot,
      None => return Ok(None),
    };
    let Ok(pending) = self.notices.take();
    let update = match pending {
      Some(next) => update_mount_tabs(&self.actor, &self.home, &mut previous, next),
      None => Ok(None),
    };
    let Ok(()) = self.restore_snapshot(previous);

    update
  }
}

fn build_pages(
  held: &ActorAddress,
  updates: Option<mount_watch::Updates>,
  home: Vec<Place>,
  mounted: Vec<Mount>,
) -> Result<Vec<Page>, Never> {
  let Ok(mut initial) = pages(held);
  let (notices, first) = match (updates, initial.first_mut()) {
    (Some(receiver), Some(page)) => (receiver, page),
    _ => return Ok(initial),
  };
  let tabs = MountTabs {
    actor: held.clone(),
    home,
    notices,
    known: Mutex::new(Some(mounted)),
  };
  let Ok(watching) = first.clone().updating_tabs(move || tabs.refresh());
  *first = watching;

  Ok(initial)
}

pub const WHO: &str = "files";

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
  let Ok(opened_at) = open_at(&mut opening, asked.as_deref(), saved);
  let Ok(writer) = PositionWriter::start();
  let Ok(saving) = writer.address();
  let Ok(listener) = writer.listen();
  let (updates, watch) = match console_operating_system::Effect::run(
    mount_watch::start(),
    &mut (
      LocalFiles,
      console_operating_system::latch::LocalWakeups,
      console_program_lifetime::threads::LocalThreads::default(),
    ),
  ) {
    Ok((updates, watch)) => (Some(updates), Some(watch)),
    Err(fault) => {
      console_core_logging::warn!("Files: watching removable mounts: {fault}");
      (None, None)
    }
  };
  let Ok(mut card) = Card::supervised::<Files, _>(opening, move |held| {
    let address = ActorAddress {
      actor: held.clone(),
      saving,
    };
    build_pages(&address, updates, home, mounted)
  });
  let done = card.done;
  card.done = Box::new(move || {
    drop(watch);
    let Ok(()) = writer.close();
    drop(listener);

    done()
  });

  card.opening_at(opened_at.as_deref().or(asked.as_deref()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::cell::{Cell, RefCell};
  use std::error::Error;
  use std::ffi::OsStr;
  use std::os::unix::ffi::OsStrExt;

  #[derive(Default)]
  struct Tasks {
    pending: RefCell<Option<Confirmation>>,
    commands: RefCell<Vec<Work>>,
    notifications: Cell<console_notifications_client::saying::RecordedNotifications>,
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

    fn notify(
      &self,
      application: console_notifications_client::Application,
      summary: &str,
      body: Option<&str>,
    ) -> Result<(), Never> {
      let notice = console_notifications_client::notify(application, summary, body);
      let mut delivery = self.notifications.take();
      let Ok(()) = console_notifications_client::saying::Effect::run(notice, &mut delivery);
      self.notifications.set(delivery);

      Ok(())
    }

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
    let console_core_concurrency_actors::Booted { actor, scope, .. } =
      console_operating_system_workers::HostWorkers::run(console_core_concurrency_actors::boot::<Files, _>(standing))?;
    let address = ActorAddress {
      actor,
      saving: positions::Address::default(),
    };
    let Ok(row) = one_format_row(&address, 0, folder, Line(LINE));
    let result = exercise_confirmation(row);
    let Ok(()) = console_operating_system_workers::HostWorkers::run(scope.close());

    result
  }

  fn exercise_confirmation(row: Row) -> Result<(), Box<dyn Error>> {
    let activate = match row.does {
      Some(Handler::Call(activate)) => activate,
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
        return Err(Box::<dyn Error>::from("the row must ask before starting"));
      }
    };
    let jobs = Tasks::default();

    assert_eq!(activate(&jobs), ActionOutcome::Stay);
    cancel_conversion(&jobs)?;

    assert_eq!(activate(&jobs), ActionOutcome::Stay);
    let accepted = confirmation(&jobs)?;
    accepted(&jobs, 0);
    check_conversion(&jobs)
  }

  fn cancel_conversion(jobs: &Tasks) -> Result<(), Box<dyn Error>> {
    let cancelled = confirmation(jobs)?;
    drop(cancelled);
    let awaiting = jobs.commands.try_borrow()?;
    assert!(awaiting.is_empty());
    drop(awaiting);
    assert!(jobs.notifications.take().posted.is_empty());

    Ok(())
  }

  fn check_conversion(jobs: &Tasks) -> Result<(), Box<dyn Error>> {
    let delivery = jobs.notifications.take();
    let [notice] = <&[_; 1]>::try_from(delivery.posted.as_slice())?;
    assert!(
      notice
        .get_args()
        .eq(["--app-name=Files", "--", "Converting fixture files…"])
    );
    let queued = jobs.commands.try_borrow()?;
    assert_eq!(
      queued.as_slice(),
      [Work::File {
        path: "/media/fixture files".to_owned(),
        operation: FileOperation::ConvertFolder
      }]
    );
    Ok(())
  }

  fn pasted(holding: &Holding, destination: &Path) -> Result<(), Box<dyn Error>> {
    let jobs = paste_jobs(holding, destination).map_err(|fault| fault.to_string())?;

    for work in jobs {
      let entry =
        console_operating_system::program_runtime::background_job::queue::Entry::capture(work)?;
      crate::transfer::perform(&entry)?;
    }

    Ok(())
  }

  #[test]
  fn paste_copies_and_moves_the_link_itself() -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("files-paste"),
    )?;
    let copies = folder.join("copies and spaces");
    let moves = folder.join("moves");
    let (target, source) = check_join(&folder, &copies, &moves)?;

    let Ok(copy) = Holding::many(vec![source.clone()], Carrying::ToCopy);
    pasted(&copy, &copies)?;
    let copied = copies.join("source link");
    let copied_link = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_link(&copied),
    )?;
    assert_eq!(copied_link, Path::new("original.txt"));

    let Ok(moving) = Holding::many(vec![copied.clone()], Carrying::ToMove);
    let moved_link = prepare_moved_link(&moves, &moving)?;
    assert_eq!(moved_link, Path::new("original.txt"));
    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(copied)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );
    check_folder(folder, &target, source)
  }

  #[cfg(test)]
  fn check_join(
    folder: &Path,
    copies: &Path,
    moves: &Path,
  ) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(copies),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(moves),
    )?;
    let target = folder.join("original.txt");
    let source = folder.join("source link");
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &target,
      b"original fixture",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link("original.txt", &source),
    )?;
    Ok((target, source))
  }

  #[cfg(test)]
  fn prepare_moved_link(moves: &Path, moving: &Holding) -> Result<PathBuf, Box<dyn Error>> {
    pasted(moving, moves)?;
    let moved_link = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_link(moves.join("source link")),
    )?;
    Ok(moved_link)
  }

  #[cfg(test)]
  fn check_folder(folder: PathBuf, target: &Path, source: PathBuf) -> Result<(), Box<dyn Error>> {
    let original = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(target),
    )?;
    let source_link = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_link(source),
    )?;
    assert_eq!(original, b"original fixture");
    assert_eq!(source_link, Path::new("original.txt"));
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      folder,
    ))?;

    Ok(())
  }

  #[test]
  fn transfers_reject_replaced_inputs_and_never_overwrite_a_collision()
  -> Result<(), Box<dyn Error>> {
    use console_operating_system_atomic_writes::filesystem;
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("transfer-check"),
    )?;
    let Ok(owner) = filesystem::TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("cleaning up transfer test: {fault}")
    });
    let output = owner.join("output");
    let source = owner.join("source");
    let target = output.join("source");
    let work = move_work(&source, &output)?;
    check_replaced_input(work.clone(), &source)?;
    check_collision(work, &source, &target)?;
    owner.remove()?;
    Ok(())
  }

  fn move_work(source: &Path, output: &Path) -> Result<Work, Box<dyn Error>> {
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_directory(
      output,
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(source, b"first"))?;
    let from = source.to_str().ok_or("source")?;
    let into = output.to_str().ok_or("output")?;
    let work = Work::File {
      path: from.to_owned(),
      operation: FileOperation::Move {
        into: into.to_owned(),
      },
    };
    Ok(work)
  }

  fn check_replaced_input(work: Work, source: &Path) -> Result<(), Box<dyn Error>> {
    use console_operating_system::program_runtime::background_job::queue::Entry;
    let original = Entry::capture(work)?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(source, b"replacement"))?;
    assert!(
      matches!(crate::transfer::perform(&original),Err(fault) if fault.kind() == std::io::ErrorKind::Other)
    );
    Ok(())
  }

  fn check_collision(work: Work, source: &Path, target: &Path) -> Result<(), Box<dyn Error>> {
    use console_operating_system_atomic_writes::{filesystem, whole};
    use console_operating_system::program_runtime::background_job::queue::Entry;
    let next = Entry::capture(work)?;
    LocalFiles::run(whole(target, b"unrelated"))?;
    assert!(
      matches!(crate::transfer::perform(&next),Err(fault) if fault.kind() == std::io::ErrorKind::AlreadyExists)
    );
    let unchanged = LocalFiles::run(filesystem::read(source))?;
    let preserved = LocalFiles::run(filesystem::read(target))?;
    assert_eq!(unchanged, b"replacement");
    assert_eq!(preserved, b"unrelated");
    Ok(())
  }

  #[test]
  fn a_paste_can_borrow_its_paths_and_reject_an_oversized_selection() {
    use message_storage::{Full, Inline};
    use portable::Effect;

    let Ok(holding) = Holding::many(
      vec![PathBuf::from("a"), PathBuf::from("b")],
      Carrying::ToCopy,
    );
    let into = Path::new("target");
    let small = plan_paste(&holding, into).provide(Inline::<1>);
    assert!(matches!(
      small.run(&mut ()),
      Err(PasteFailure::Storage(Full))
    ));
    let exact = plan_paste(&holding, into).provide(Inline::<2>);
    let expected = ["a", "b"].map(|path| Work::File {
      path,
      operation: FileOperation::Copy { into: "target" },
    });
    assert!(matches!(exact.run(&mut ()), Ok(jobs) if jobs.as_slice() == expected));
  }

  #[test]
  fn paste_budget_includes_the_job_list_and_both_paths_per_file() -> Result<(), &'static str> {
    use message_storage::{Budgeted, StorageError};
    use portable::Effect;

    let Ok(holding) = Holding::many(
      vec![PathBuf::from("a"), PathBuf::from("β")],
      Carrying::ToMove,
    );
    let into = Path::new("target");
    let slots = u64::try_from(size_of::<[Work; 2]>()).map_err(|_| "job slots")?;
    let source_bytes = 3;
    let destination_bytes_per_job = 6;
    let bytes = slots
      .checked_add(source_bytes)
      .and_then(|used| used.checked_add(destination_bytes_per_job))
      .and_then(|used| used.checked_add(destination_bytes_per_job))
      .ok_or("paste bytes")?;
    let mut store = Budgeted {
      allocations_left: 5,
      bytes_left: bytes,
    };
    let bytes_left = bytes.checked_sub(1).ok_or("paste bytes")?;
    let mut short = Budgeted {
      bytes_left,
      ..store
    };
    assert!(matches!(
      plan_paste(&holding, into).run(&mut short),
      Err(PasteFailure::Storage(StorageError::ByteLimit))
    ));
    let jobs = plan_paste(&holding, into)
      .run(&mut store)
      .map_err(|_| "paste")?;
    let expected = paste_jobs(&holding, into).map_err(|_| "owned paste")?;
    assert_eq!(jobs, expected);
    assert_eq!(store.allocations_left, 0);
    assert_eq!(store.bytes_left, 0);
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
