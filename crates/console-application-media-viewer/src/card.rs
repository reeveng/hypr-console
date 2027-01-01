//! A photograph drawn, and a film named.
//!
//! ```text
//!     viewer ~/Pictures/beach.jpg
//!     viewer ~/Pictures
//!     viewer
//! ```
//!  Opened by pressing A on a picture in the files panel, which is xdg-open,
//! which is `console-media-viewer.desktop`, which is this. Handed a folder
//! instead it opens on the first thing in it that can be shown, and handed
//! nothing at all it opens the pictures folder: the same entry is on the home
//! screen, and a card on the home screen that starts a program which prints a
//! usage line to a stderr no one can see is a card that does nothing.
//!
//! That argument was made here and then only half kept. A folder with no
//! picture and no film in it -- which is what a pictures folder is on a device
//! no one has taken a photograph on yet -- took the other road: the panel
//! decided it was not worth opening, said so on the same stderr no one can
//! see, and exited zero. Pressing Viewer on the home screen did nothing at
//! all, and a press that does nothing at all reads as a program that fell over
//! rather than as an empty folder. So a folder always opens now, and one with
//! nothing to show opens on the row the panel already draws for a list with
//! nothing in it. What is still refused is a *file* that is neither: there the
//! files panel is on the screen already, and leaving it there is better than
//! taking the screen to say no.
//!
//! What is here is the reading of a disk and the drawing of a card. Everything
//! that is a decision -- which things in a folder can be shown,
//! which one is next, what the row under the picture says, and what a press
//! forgets about the last thing -- is `console_application_media_viewer`, where it is
//! tested without either. `watching` is the composition of the rest of it and
//! is a `console_core_state_machine::SingleEffectMachine`.
//!
//! Two pages: the thing on the screen, and everything on the device it could
//! be. The second is called Media rather than Folder because what a page is
//! named after is what is on it, the way the music panel's second page is
//! Music: a folder is where these came from, not what they are. It was the
//! folder for a while and the name was the argument against it -- `index` is
//! why it is a shelf of everything now, and what a heading over it stands
//! for.
//!
//! ## Subject is why an empty folder cannot be the end of it
//!
//! The shelf arrived after the paragraph above and the two were never held
//! against each other. A pictures folder with nothing in it took the short road
//! -- one row saying nothing here, and no second page at all -- so a device
//! with two films in Videos and no photographs said it had nothing on it, from
//! the panel whose second page exists to answer exactly that. The check that
//! would have caught it is the one no one had written: there was no press of
//! this panel at any stage.
//!
//! So the folder the panel opens on is where someone came in and never the
//! whole of what there is. When it holds nothing to show, the shelf is walked
//! and the panel stands on the first thing it found, wherever that was filed;
//! only a shelf that is empty too is a device with nothing on it, and only then
//! is there one row and nothing else. Handed nothing at all, the folder it
//! falls back on is the first of Pictures, Videos and Downloads that exists,
//! rather than Pictures or nothing -- a machine that has films and has never
//! been photographed on is the ordinary state of this one.
//!
//! ## A film plays on the card it was already shown on
//!
//! The frames came out of GStreamer into a GTK paintable once, and went with
//! the toolkit. They come back through `film` now: the row that shows a film
//! is the row that shows a photograph, and what is drawn in it is whatever
//! frame the player last handed `console_panel_user_interface::frames`. Every read of the
//! rows keeps the player in step with what was pressed -- play, pause, a seek,
//! a speed, a subtitle track -- and the clock under the picture comes back out
//! of the player on the same read.

use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsDivide};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::mpsc::{Receiver, RecvError, SyncSender, TrySendError, sync_channel};

use crate::editing::{self, Edit, EditError, LocalEdits, Planned};
use crate::film::{self, Facts, Film, LocalVideoPlayback, PlaybackRequest};
use crate::index;
use crate::kinds::{Kind, MediaType};
use crate::paths::{self, Name, Status};
use crate::playing::Running;
use crate::reel::Reel;
use crate::units::Fraction;
use crate::waking::Wake;
use crate::watching::{Alone, Since, ViewerEffect, Watch, Watching, alone, awake, stirred};
use crate::{playing, saying};
use console_core_arguments::{Command, CommandLine, Flag, NoSubcommand, Operands, Takes, read};
use console_core_geometry::Size;
use console_core_localization::positional;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_number_conversion::{Float, toward_zero_u64};
use console_device_content_types::{MimeType, Table};
use console_device_locations::Folder;
use console_device_locations::session::{LocalSessions, Sessions};
use console_device_locations::{LocalPlaces, Locations};
use console_core_state_machine::checkpoint::{Coverage, Record};
use console_core_state_machine::{Service, SingleEffectMachine};
use console_core_subtitle_files::Seconds;
use console_core_time::MonotonicClock;
use console_media_film_decoding::LocalFilmFiles;
use console_music_playback::sounding::{LocalPlayback, PlaybackApp, Progress, Sounding};
use console_operating_system::recovery::{Listener, Outcome, Prepare};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{LocalFiles, Reader};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use console_operating_system_workers::{HostWorkers, Worker, Workers};
use console_panel_user_interface::card::Card;
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{
  ActionOutcome, Active, Aside, Bar, ButtonPress, Ends, Handler, Page, Picture, Row, Rows,
  Subject, WakeOutcome,
};
use console_panel_user_interface::window::session::{Launch, Schema};

fn kinds(files: &mut impl Reader) -> Result<Table, Never> {
  Ok(
    match console_operating_system_atomic_writes::Effect::run(console_device_content_types::here(), files) {
      Ok(table) => table,
      Err(why) => {
        console_core_logging::warn!("nothing says what a file is: {why}");

        Table::default()
      }
    },
  )
}

#[must_use = "this effect does nothing until it is run"]
fn listing<Dependency: Reader + FileSystem>(
  folder: &Path,
) -> impl console_operating_system_atomic_writes::Effect<Vec<(String, MimeType)>, Never, Dependency> {
  move |files: &mut Dependency| list_with(folder, files)
}

fn list_with(
  folder: &Path,
  files: &mut (impl Reader + FileSystem),
) -> Result<Vec<(String, MimeType)>, Never> {
  let Ok(kinds) = kinds(files);
  let entries =
    console_operating_system_atomic_writes::Effect::run(filesystem::read_directory(folder), files);

  let mut found = Vec::new();

  for entry in entries.into_iter().flatten().flatten() {
    let path = entry.path();

    let status = console_operating_system_atomic_writes::Effect::run(paths::status(&path), files);

    match status {
      Ok(Status::Directory) => continue,
      Ok(Status::File | Status::Other | Status::Unavailable) => {}
    }

    let Ok(name) = visible_name(entry.file_name());
    let visible = match name {
      Some(visible) => visible,
      None => continue,
    };
    let Ok(detected) = kinds.mime(&visible);

    found.extend(detected.cloned().map(|mime| (visible, mime)));
  }

  found.sort_by(|(one, _), (two, _)| one.cmp(two));

  Ok(found)
}

fn visible_name(native: std::ffi::OsString) -> Result<Option<String>, Never> {
  match native.into_string() {
    Ok(name) => Ok((!name.starts_with('.')).then_some(name)),
    Err(native_name) => {
      console_core_logging::warn!("{native_name:?}: this name is not text");
      Ok(None)
    }
  }
}

struct Looking {
  cores: console_operating_system_workers::Cores,
  folder: PathBuf,
  watching: Watching,
  began: Instant,
  film: Option<Film>,
  facts: Option<(PathBuf, Option<Facts>)>,
  sound: Option<Sounding>,
  measured: Option<(PathBuf, (u32, u32))>,
  reported: Launch<PlaybackBookmark>,
}

struct PlaybackBookmark {
  file: String,
  interval: u64,
  second: u64,
  speed: u32,
  captions: u32,
}

impl Schema for PlaybackBookmark {
  fn arguments(&self) -> std::io::Result<Vec<String>> {
    Ok(vec![
      self.file.clone(),
      RESUME_AT.spelling.to_owned(),
      self.second.to_string(),
      RESUME_SPEED.spelling.to_owned(),
      self.speed.to_string(),
      RESUME_CAPTIONS.spelling.to_owned(),
      self.captions.to_string(),
    ])
  }
}

impl Record for PlaybackBookmark {
  const SERVICES: &'static [Service] = &[Service::Session];

  fn covers(&self, candidate: &Self) -> Result<Coverage, Never> {
    let elapsed = self.second.abs_diff(candidate.second);

    match console_core_arithmetic::checked_in(elapsed, ..candidate.interval) {
      Err(_) => Ok(Coverage::Different),
      Ok(_) => Coverage::between(
        &(&self.file, self.speed, self.captions),
        &(&candidate.file, candidate.speed, candidate.captions),
      ),
    }
  }
}

trait ViewerSources: MonotonicClock<Instant = Instant> {
  type Files: FileSystem + Reader;

  fn files(&mut self) -> &mut Self::Files;
}

struct LocalViewer(LocalFiles);

impl LocalViewer {
  fn run<Value, Error>(
    effect: impl console_operating_system_atomic_writes::Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    console_operating_system_atomic_writes::Effect::run(effect.provide_with(Self::acquire()), &mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  fn acquire<Error>() -> impl console_operating_system_atomic_writes::Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalFiles))
  }
}

impl ViewerSources for LocalViewer {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }
}

impl MonotonicClock for LocalViewer {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl Looking {
  #[must_use = "this effect does nothing until it is run"]
  fn of<Dependency: ViewerSources>(
    asked: &Path,
    cores: console_operating_system_workers::Cores,
  ) -> impl console_operating_system_atomic_writes::Effect<Option<Looking>, Never, Dependency> {
    move |services: &mut Dependency| Self::open_with(asked, cores, services)
  }

  fn open_with(
    asked: &Path,
    cores: console_operating_system_workers::Cores,
    services: &mut impl ViewerSources,
  ) -> Result<Option<Looking>, Never> {
    let Ok(status) =
      console_operating_system_atomic_writes::Effect::run(paths::status(asked), services.files());
    let (folder, opened) = match status {
      Status::Directory => (asked.to_path_buf(), String::new()),
      Status::File | Status::Other | Status::Unavailable => {
        let Ok((holding, opened)) = Self::open_holding(asked);

        (holding, opened)
      }
    };

    let Ok(said) = console_operating_system_atomic_writes::Effect::run(listing(&folder), services.files());
    let Ok(found) = Reel::of(&said, &opened);

    let reel = match found {
      Some(reel) => reel,
      None => return Ok(None),
    };

    let Ok(watching) = Watching::of(reel, Since::ZERO);

    let Ok(began) = services.now();
    let Ok(reported) = Launch::new(COMMAND.name);
    Ok(Some(Looking {
      cores,
      folder,
      watching,
      began,
      film: None,
      facts: None,
      sound: None,
      measured: None,
      reported,
    }))
  }

  fn open_holding(asked: &Path) -> Result<(PathBuf, String), Never> {
    let holding = match asked.parent() {
      Some(holding) => holding.to_path_buf(),
      None => PathBuf::from(HERE),
    };

    let opened = match asked.file_name().and_then(|name| name.to_str()) {
      Some(opened) => opened.to_string(),
      None => String::new(),
    };
    Ok((holding, opened))
  }

  #[must_use = "this effect does nothing until it is run"]
  fn now<'clock, Dependency: MonotonicClock<Instant = Instant>>(
    &self,
  ) -> impl console_core_time::Effect<Since, Never, &'clock Dependency> {
    move |clock: &mut &'clock Dependency| {
      let Ok(now) = clock.now();

      Ok(now.time_since_or_zero(self.began))
    }
  }

  fn at(&self) -> Result<PathBuf, Never> {
    let Ok(showing) = self.watching.current();

    let Ok(name) = Name::new(OsStr::new(&showing.name));

    Ok(match name {
      Some(name_2) => self.folder.join(name_2),
      None => self.folder.clone(),
    })
  }

  fn bytes(&self) -> Result<u64, Never> {
    let Ok(at) = self.at();

    Ok(
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&at),
      ) {
        Ok(held) => held.len(),
        Err(fault) => {
          console_core_logging::warn!("{}: {fault}", at.display());

          0
        }
      },
    )
  }

  fn shape(&mut self) -> Result<(u32, u32), Never> {
    let Ok(showing) = self.watching.current();
    let kind = showing.kind;
    let Ok(at) = self.at();

    match self.measured.as_ref().reject(|(was, _)| *was != at) {
      Some((_path, shape)) => return Ok(*shape),
      None => {}
    }

    let Ok(shape) = Self::shape_kind(kind, &at);

    self.measured = Some((at, shape));

    Ok(shape)
  }

  fn shape_kind(kind: Kind, at: &PathBuf) -> Result<(u32, u32), Never> {
    Ok(match kind {
      Kind::Film => (0, 0),
      Kind::Picture => {
        match console_media_pictures::LocalPictureSources::run(console_media_pictures::measure(at)) {
          Ok(Some(Size {
            width: wide,
            height: tall,
          })) => (wide, tall),
          Ok(None) => (0, 0),
          Err(why) => {
            console_core_logging::warn!("{}: {why}", at.display());

            (0, 0)
          }
        }
      }
    })
  }

  fn facts(&mut self, at: &Path) -> Result<Option<Facts>, Never> {
    match self.facts.as_ref().reject(|(was, _)| was.as_path() != at) {
      Some((_path, facts)) => return Ok(facts.clone()),
      None => {}
    }

    let Ok(facts) = LocalFilmFiles::run(film::facts(at));

    self.facts = Some((at.to_path_buf(), facts.clone()));

    match &facts {
      Some(facts_2) => {
        let Ok(whole) = toward_zero_u64(facts_2.seconds.0.ceil());
        let Ok(tracks) = film::sidecars(at);
        let at_2 = self.watching.along.at.min(whole);
        let Ok(beside) = self.facts_beside(facts_2, &tracks);

        let ::core::result::Result::Ok(_) =
          self.handle_event(ViewerEvent::Where { at: at_2, whole });
        let ::core::result::Result::Ok(_) =
          self.handle_event(ViewerEvent::Tracks(facts_2.words.within_limits_add(beside)));
      }
      None => {}
    }

    Ok(facts)
  }

  fn facts_beside(&mut self, facts_2: &Facts, tracks: &[PathBuf]) -> Result<u32, Never> {
    let Ok(beside) = fitted::<_, u32>(tracks.len());
    let Ok(track) = self.watching.captions.track();

    match track.reject(|selected| *selected < facts_2.words.within_limits_add(beside)) {
      Some(_missing_track) => self.watching.captions = playing::Captions::Off,
      None => {}
    }

    Ok(beside)
  }

  fn sound(&mut self) -> Result<Sounding, Never> {
    match self.sound.take() {
      Some(sound) => Ok(sound),
      None => LocalPlayback::run(Sounding::for_app(
        PlaybackApp::Viewer,
        |progress| match progress {
          Progress::Ended => console_panel_user_interface::frames::tell(
            console_panel_user_interface::frames::Notice::Rows,
          ),
          Progress::ASecondPlayed => Ok(()),
        },
      )),
    }
  }

  fn stop(&mut self) -> Result<(), Never> {
    match self.film.take() {
      Some(film) => {
        let Ok(sound) = HostWorkers::run(film.stop());
        self.sound = sound;
      }
      None => {}
    }

    Ok(())
  }

  fn in_step(&mut self) -> Result<(), Never> {
    let Ok(showing) = self.watching.current();
    let kind = showing.kind;
    let Ok(at) = self.at();

    let Ok(facts) = self.in_step_facts(kind, &at);

    let Ok(whole) = self.in_step_whole();

    let playing = self.film.as_ref().map(|film| film.asked.clone());
    let Ok(wanted) = self.playback_request(kind, &at, facts.as_ref());
    let Ok(next) = film::next(playing.as_ref(), wanted.as_ref());
    let Ok(heard_at) = self.in_step_heard_at();

    match (next, wanted, facts) {
      (film::Next::None, _, _) => self.record_position(whole, heard_at),
      (film::Next::Stop, _, _) => {
        let Ok(()) = self.stop();

        self.record_position(whole, heard_at)
      }
      (film::Next::Start, Some(request), Some(details)) => {
        let Ok(from) = self.start_position(playing.as_ref(), &request, heard_at);
        self.start_playback(request, &details, from)
      }
      (film::Next::Start, None, _) | (film::Next::Start, Some(_), None) => Ok(()),
    }
  }

  fn playback_request(
    &self,
    kind: Kind,
    at: &Path,
    facts: Option<&Facts>,
  ) -> Result<Option<PlaybackRequest>, Never> {
    let watching = &self.watching;
    Ok(match (kind, watching.running, facts) {
      (Kind::Film, Running::Yes, Some(_)) => Some(PlaybackRequest {
        film: at.to_path_buf(),
        from: Seconds(0.0),
        speed: watching.speed,
        captions: watching.captions,
        sought: watching.sought,
      }),
      (Kind::Film, Running::Yes, None)
      | (Kind::Film, Running::Paused, _)
      | (Kind::Picture, _, _) => None,
    })
  }

  fn start_position(
    &self,
    playing: Option<&PlaybackRequest>,
    wanted: &PlaybackRequest,
    heard_at: Option<Seconds>,
  ) -> Result<Seconds, Never> {
    let same_film = playing.is_some_and(|playing_2| playing_2.film == wanted.film);
    let moved = playing.is_some_and(|playing_3| playing_3.sought != wanted.sought);
    let along = self.watching.along;
    let Ok(finished) = along.ended_now();

    Ok(match (same_film, moved, heard_at, finished) {
      (true, false, Some(heard_at_4), _) => heard_at_4,
      (_, _, _, playing::Ended::Yes) => Seconds(0.0),
      (true, true, _, playing::Ended::No)
      | (true, false, None, playing::Ended::No)
      | (false, _, _, playing::Ended::No) => {
        let Ok(from) = along.at.float();

        Seconds(from)
      }
    })
  }

  fn start_playback(
    &mut self,
    wanted: PlaybackRequest,
    facts: &Facts,
    from: Seconds,
  ) -> Result<(), Never> {
    let Ok(()) = self.stop();

    let Ok(sound) = self.sound();
    let Ok(room) = Self::in_step_for_facts(&wanted.film);
    let Ok(started) = LocalVideoPlayback::run(
      self.cores,
      Film::start(PlaybackRequest { from, ..wanted }, facts, room, sound),
    );

    self.film = Some(started);
    Ok(())
  }

  fn in_step_facts(&mut self, kind: Kind, at: &PathBuf) -> Result<Option<Facts>, Never> {
    Ok(match kind {
      Kind::Film => {
        let Ok(facts) = self.facts(at);

        facts
      }
      Kind::Picture => {
        self.facts = None;
        None
      }
    })
  }

  fn in_step_whole(&mut self) -> Result<u64, Never> {
    let whole = self.watching.along.whole;
    let ended = match &self.film {
      Some(film) => {
        let Ok(ended) = film.ended();

        ended
      }
      None => film::Ended::No,
    };

    match ended {
      film::Ended::Yes => {
        let Ok(()) = self.stop();

        let Ok(now) = SystemMonotonicClock::run(self.now());
        let ::core::result::Result::Ok(_) =
          self.handle_event(ViewerEvent::Where { at: whole, whole });
        let ::core::result::Result::Ok(_) = self.handle_event(ViewerEvent::Running(now));
      }
      film::Ended::No => {}
    }

    Ok(whole)
  }

  fn in_step_heard_at(&mut self) -> Result<Option<Seconds>, Never> {
    Ok(match &self.film {
      Some(film) => {
        let Ok(at_2) = SystemMonotonicClock::run(film.at());

        Some(at_2)
      }
      None => None,
    })
  }

  fn record_position(&mut self, whole: u64, heard_at: Option<Seconds>) -> Result<(), Never> {
    match heard_at {
      Some(heard_at_3) => {
        let Ok(at_4) = toward_zero_u64(heard_at_3.0);
        let ::core::result::Result::Ok(_) =
          self.handle_event(ViewerEvent::Where { at: at_4, whole });
      }
      None => {}
    }

    Ok(())
  }

  fn in_step_for_facts(at: &PathBuf) -> Result<Size<u32>, Never> {
    Ok(match console_panel_user_interface::frames::room(at) {
      Ok(Some(room)) => room,
      Ok(None) | Err(_) => Size {
        width: 1280,
        height: 720,
      },
    })
  }

  fn answer(&mut self, request: Request) -> Result<Reply, Never> {
    match Operation::from(request) {
      Operation::Inspect(query) => self.inspect(query),
      Operation::Interact(input) => self.interact(input),
    }
  }

  fn inspect(&mut self, query: Inspect) -> Result<Reply, Never> {
    Ok(match query {
      Inspect::View => {
        let Ok(view) = self.view();
        Reply::View(Box::new(view))
      }
      Inspect::Location => {
        let Ok(at) = self.at();
        Reply::Location {
          folder: self.folder.clone(),
          at,
        }
      }
      Inspect::Time => {
        let Ok(time) = SystemMonotonicClock::run(self.now());
        Reply::Time(time)
      }
    })
  }

  fn interact(&mut self, input: Interact) -> Result<Reply, Never> {
    Ok(match input {
      Interact::Event(heard) => {
        let Ok(effects) = self.handle_event(heard);
        Reply::Effects(effects)
      }
      Interact::Edit(edit, framed) => {
        let Ok(outcome) = self.edit(edit, framed);
        Reply::Edited(outcome)
      }
      Interact::Open(at) => {
        let Ok(effects) = self.looked_at(&at);
        Reply::Effects(effects)
      }
      Interact::Wake => return self.wake(),
    })
  }

  fn wake(&mut self) -> Result<Reply, Never> {
    let Ok(at) = SystemMonotonicClock::run(self.now());
    let Ok(was) = stirred(&self.watching, at);
    let Ok(_effects) = self.handle_event(ViewerEvent::WakeOutcome(at));

    Ok(Reply::WakeResult(match was {
      crate::watching::WakeOutcome::AlreadyAwake => WakeOutcome::AlreadyAwake,
      crate::watching::WakeOutcome::Woke => WakeOutcome::Woke,
    }))
  }

  fn view(&mut self) -> Result<View, Never> {
    let Ok(standing) = self.at();

    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(&standing),
    ) {
      Ok(_metadata) => {}
      Err(_file_unavailable) => {
        let Ok(listing) = LocalFiles::run(listing(&self.folder));
        let Ok(at) = SystemMonotonicClock::run(self.now());
        let Ok(_effects) = self.handle_event(ViewerEvent::Listed { listing, at });
      }
    }

    let Ok(()) = self.in_step();
    let Ok(()) = self.remember();
    let Ok(now) = SystemMonotonicClock::run(self.now());
    let Ok(showing) = self.watching.current();
    let shot = showing.clone();
    let Ok(path) = self.view_path();
    let Ok(awake) = awake(&self.watching, now);
    let Ok(only) = alone(&self.watching);
    let Ok(where_in) = where_in(&self.watching);
    let Ok(details) = match (awake, &path) {
      (Wake::No, _) => Ok(String::new()),
      (Wake::Yes, Some(_path)) => {
        let Ok((width, height)) = self.shape();
        let Ok(bytes) = self.bytes();

        saying::under(
          shot.kind,
          Size { width, height },
          bytes,
          self.watching.along,
        )
      }
      (Wake::Yes, None) => saying::wont_open(&shot.name),
    };

    Ok(View {
      shot,
      path,
      awake,
      where_in,
      details,
      only,
      running: self.watching.running,
      along: self.watching.along,
      tracks: self.watching.tracks,
    })
  }

  fn view_path(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(at) = self.at();
    Ok(
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&at),
      ) {
        Ok(_metadata) => Some(at),
        Err(_file_unavailable) => None,
      },
    )
  }

  fn bookmark(&self) -> Result<Option<PlaybackBookmark>, Never> {
    let Ok(at) = self.at();
    let path = match std::path::absolute(at) {
      Ok(path) => path,
      Err(_absolute_path_unavailable) => return Ok(None),
    };

    let file = match path.into_os_string().into_string() {
      Ok(location) => location,
      Err(_not_text) => return Ok(None),
    };
    let Ok(track) = self.watching.captions.track();
    Ok(Some(PlaybackBookmark {
      file,
      interval: self.film.as_ref().map_or(1, |_| 5),
      second: self.watching.along.at,
      speed: self.watching.speed,
      captions: track.map_or(0, |index| index.within_limits_add(1)),
    }))
  }

  fn remember(&mut self) -> Result<(), Never> {
    let Ok(candidate) = self.bookmark();

    match candidate {
      Some(bookmark) => {
        let Ok(_outcome) = report(
          &mut self.reported,
          bookmark,
          Capture::Playing,
          &mut LocalSessions,
        );
      }
      None => {}
    }

    Ok(())
  }

  #[doc = "Sample a matching playhead without starting playback, reopening a file or undoing a seek."]
  fn prepare(&mut self, request: Prepare) -> Result<(), Never> {
    let Ok(now) = SystemMonotonicClock::observe();
    let Ok(candidate) = self.bookmark();
    let mut bookmark = match (candidate, now.cmp(&request.deadline)) {
      (Some(bookmark), Ordering::Less) => bookmark,
      (None, _) | (_, Ordering::Equal | Ordering::Greater) => {
        return reply(request, Outcome::AtRisk);
      }
    };
    let Ok(at) = self.at();
    let current = self
      .film
      .as_ref()
      .reject(|film| (&film.asked.film, film.asked.sought) != (&at, self.watching.sought));

    match current {
      Some(film) => {
        let Ok(Seconds(position)) = SystemMonotonicClock::run(film.at());
        let Ok(second) = toward_zero_u64(position);
        bookmark.second = second;
      }
      None => {}
    }

    let Ok(outcome) = report(
      &mut self.reported,
      bookmark,
      Capture::Prepare,
      &mut LocalSessions,
    );
    reply(request, outcome)
  }

  fn looked_at(&mut self, at: &Path) -> Result<Changes, Never> {
    let nearby = (at.parent() == Some(self.folder.as_path())).then_some(());

    match (nearby, at.file_name().and_then(|name| name.to_str())) {
      (Some(()), Some(name)) => {
        let Ok(now) = SystemMonotonicClock::run(self.now());
        return self.handle_event(ViewerEvent::StoodOn {
          name: name.to_owned(),
          at: now,
        });
      }
      (Some(()), None) | (None, _) => {}
    }

    self.open_folder(at)
  }

  fn open_folder(&mut self, at: &Path) -> Result<Changes, Never> {
    let Ok(found) = LocalViewer::run(Looking::of(at, self.cores));

    match found {
      Some(looking) => {
        self.folder = looking.folder;
        self.watching = looking.watching;

        Ok(Changes::OpenedFolder)
      }
      None => Ok(Changes::Playback(None)),
    }
  }

  fn plan_edit(
    &mut self,
    edit: Edit,
    at: &Path,
    framed: Option<console_panel_user_interface::zoom::Framed>,
  ) -> Result<Planned, Never> {
    let Ok((wide, tall)) = self.shape();

    let current_frame = framed.reject(|frame| frame.of != at);
    let region = match (edit, current_frame) {
      (Edit::Crop, Some(frame)) => {
        let Ok(region) = editing::crop_region(
          &frame,
          Size {
            width: wide,
            height: tall,
          },
        );

        region
      }
      (Edit::Crop, None) | (Edit::RotateLeft | Edit::RotateRight | Edit::Flip, _) => None,
    };

    editing::planned(edit, region)
  }

  fn edit(
    &mut self,
    edit: Edit,
    framed: Option<console_panel_user_interface::zoom::Framed>,
  ) -> Result<EditReply, Never> {
    let Ok(at) = self.at();
    let Ok(planned) = self.plan_edit(edit, &at, framed);

    let change = match planned {
      Planned::Change(change) => change,
      Planned::ZoomInFirst => {
        return Ok(EditReply::ZoomInFirst);
      }
    };

    let into = match LocalEdits::run(editing::saved(self.cores, &at, change)) {
      Ok(into) => into,
      Err(why) => {
        console_core_logging::warn!("{why}");

        let Ok(told) = unsaved(&why);

        return Ok(EditReply::Failed(told));
      }
    };

    let Ok(_opened) = self.open_folder(&into);

    Ok(EditReply::Saved)
  }

  fn handle_event(&mut self, heard: ViewerEvent) -> Result<Changes, Never> {
    let Ok(effect) = Watch::apply_to(&mut self.watching, heard);

    Ok(Changes::Playback(effect))
  }
}

type Shared = SyncSender<Mail>;
use crate::watching::ViewerEvent;

enum Capture {
  Playing,
  Prepare,
}

fn report(
  reported: &mut Launch<PlaybackBookmark>,
  mut bookmark: PlaybackBookmark,
  capture: Capture,
  sessions: &mut impl Sessions,
) -> Result<Outcome, Never> {
  use console_operating_system_atomic_writes::Effect;
  let result = match capture {
    Capture::Playing => reported.save(bookmark).run(sessions),
    Capture::Prepare => {
      bookmark.interval = 1;
      reported.prepare(bookmark).run(sessions)
    }
  };
  Ok(match result {
    Ok(()) => Outcome::Current,
    Err(fault) => {
      console_core_logging::warn!("viewer: saving playback position: {fault}");
      Outcome::AtRisk
    }
  })
}

fn reply(request: Prepare, outcome: Outcome) -> Result<(), Never> {
  match request.reply(outcome) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("viewer: replying to checkpoint request: {fault}"),
  }

  Ok(())
}

fn listen(address: Shared) -> Result<Option<Listener>, Never> {
  let started = Listener::start(
    move |request| match address.try_send(Mail::Prepare(request)) {
      Ok(()) => {}
      Err(
        TrySendError::Full(Mail::Prepare(rejected))
        | TrySendError::Disconnected(Mail::Prepare(rejected)),
      ) => {
        let Ok(()) = reply(rejected, Outcome::AtRisk);
      }
      Err(
        TrySendError::Full(Mail::Request(..) | Mail::Close)
        | TrySendError::Disconnected(Mail::Request(..) | Mail::Close),
      ) => {
        console_core_logging::warn!(
          "viewer: unexpected message while returning a checkpoint request"
        );
      }
    },
  );
  Ok(match started {
    Ok(listener) => Some(listener),
    Err(fault) => {
      console_core_logging::warn!("viewer: registering for checkpoints: {fault}");
      None
    }
  })
}

const HERE: &str = ".";

enum Request {
  View,
  Location,
  Time,
  Event(ViewerEvent),
  Edit(Edit, Option<console_panel_user_interface::zoom::Framed>),
  Open(PathBuf),
  Wake,
}

enum Operation {
  Inspect(Inspect),
  Interact(Interact),
}

enum Inspect {
  View,
  Location,
  Time,
}

enum Interact {
  Event(ViewerEvent),
  Edit(Edit, Option<console_panel_user_interface::zoom::Framed>),
  Open(PathBuf),
  Wake,
}

impl From<Request> for Operation {
  fn from(message: Request) -> Self {
    match message {
      Request::View => Self::Inspect(Inspect::View),
      Request::Location => Self::Inspect(Inspect::Location),
      Request::Time => Self::Inspect(Inspect::Time),
      Request::Event(heard) => Self::Interact(Interact::Event(heard)),
      Request::Edit(edit, framed) => Self::Interact(Interact::Edit(edit, framed)),
      Request::Open(at) => Self::Interact(Interact::Open(at)),
      Request::Wake => Self::Interact(Interact::Wake),
    }
  }
}

enum Changes {
  Playback(Option<ViewerEffect>),
  OpenedFolder,
}

enum Reply {
  Effects(Changes),
  View(Box<View>),
  Location { folder: PathBuf, at: PathBuf },
  Time(Since),
  Edited(EditReply),
  WakeResult(WakeOutcome),
}

enum EditReply {
  Saved,
  ZoomInFirst,
  Failed(String),
}

struct View {
  shot: crate::reel::Shot,
  path: Option<PathBuf>,
  awake: Wake,
  where_in: String,
  details: String,
  only: Alone,
  running: Running,
  along: playing::Along,
  tracks: u32,
}

enum Mail {
  Request(Request, SyncSender<Reply>),
  Prepare(Prepare),
  Close,
}

struct Owner {
  address: Shared,
  worker: ViewerWorker,
}

#[derive(Default)]
enum ViewerWorker {
  Running(Worker),
  #[default]
  Closed,
}

impl Owner {
  #[must_use = "this effect does nothing until it is run"]
  fn start<Dependency: Workers>(
    looking: Looking,
  ) -> impl console_operating_system_workers::Effect<Owner, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| {
      let (address, received) = sync_channel(16);
      let worker = workers.start("media viewer state".to_string(), move || {
        let Ok(()) = requested(looking, received);
      })?;

      Ok(Owner {
        address,
        worker: ViewerWorker::Running(worker),
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn close<Dependency: Workers>(
    &mut self,
  ) -> impl console_operating_system_workers::Effect<(), Never, Dependency> {
    move |workers: &mut Dependency| self.close_with(workers)
  }

  fn close_with(&mut self, workers: &impl Workers) -> Result<(), Never> {
    let worker = match std::mem::take(&mut self.worker) {
      ViewerWorker::Running(worker) => worker,
      ViewerWorker::Closed => return Ok(()),
    };
    let _already_closed = self.address.send(Mail::Close);

    match workers.join(worker) {
      Ok(()) => {}
      Err(_panicked) => {
        console_core_logging::warn!("the media viewer worker did not close normally")
      }
    }

    Ok(())
  }
}

impl Drop for Owner {
  fn drop(&mut self) {
    let Ok(()) = HostWorkers::run(self.close());
  }
}

fn requested(looking: Looking, received: Receiver<Mail>) -> Result<(), Never> {
  use console_core_iteration::{Step, iterate};

  let processed = iterate((looking, received), |(mut viewer, inbox)| {
    Ok(match inbox.recv() {
      Ok(Mail::Request(request, answering)) => {
        let Ok(answer) = viewer.answer(request);
        let _requester_closed = answering.try_send(answer);

        Step::Again((viewer, inbox))
      }
      Ok(Mail::Prepare(request)) => {
        let Ok(()) = viewer.prepare(request);
        Step::Again((viewer, inbox))
      }
      Ok(Mail::Close) | Err(RecvError) => {
        let Ok(()) = viewer.stop();

        match viewer.sound.take() {
          Some(sound) => {
            let Ok(()) = LocalPlayback::run(sound.close());
          }
          None => {}
        }

        Step::Halt(())
      }
    })
  });

  requested_with_processed(processed)
}

fn requested_with_processed(
  processed: core::result::Result<(), console_core_iteration::Endless>,
) -> Result<(), Never> {
  match processed {
    Ok(()) => Ok(()),
    Err(_endless) => Ok(()),
  }
}

fn ask(held: &Shared, request: Request) -> Result<Option<Reply>, Never> {
  let (answer, answered) = sync_channel(1);

  match held.try_send(Mail::Request(request, answer)) {
    Ok(()) => {}
    Err(TrySendError::Full(_request)) => {
      console_core_logging::warn!("the viewer is still handling an earlier request");

      return Ok(None);
    }
    Err(TrySendError::Disconnected(_request)) => return Ok(None),
  }

  Ok(match answered.recv() {
    Ok(reply) => Some(reply),
    Err(RecvError) => None,
  })
}

fn press(
  held: &Shared,
  heard: ViewerEvent,
  showing: &dyn console_panel_user_interface::page::Showing,
) -> Result<(), Never> {
  let Ok(effects) = changed(held, Request::Event(heard));

  perform(effects, showing)
}

fn changed(held: &Shared, request: Request) -> Result<Changes, Never> {
  let Ok(reply) = ask(held, request);

  Ok(match reply {
    Some(Reply::Effects(effects)) => effects,
    Some(_) | None => Changes::Playback(None),
  })
}

fn perform(
  effects: Changes,
  showing: &dyn console_panel_user_interface::page::Showing,
) -> Result<(), Never> {
  let effect = match effects {
    Changes::OpenedFolder => {
      showing.turn_to(CARD);
      showing.refresh();

      return Ok(());
    }
    Changes::Playback(Some(work)) => work,
    Changes::Playback(None) => return Ok(()),
  };

  perform_playback(effect, showing)
}

fn perform_playback(
  effect: ViewerEffect,
  showing: &dyn console_panel_user_interface::page::Showing,
) -> Result<(), Never> {
  match effect {
    ViewerEffect::Refresh => showing.refresh(),
    ViewerEffect::TurnToTheCard => showing.turn_to(CARD),
    ViewerEffect::ShowInFiles(runs) => {
      let Ok(whole) = whole(&runs);
      let Ok(()) = console_panel_user_interface::running::pressed(
        console_panel_user_interface::running::left_running(&whole),
      );
    }
  }

  Ok(())
}

fn shown_in_the_files(
  held: &Shared,
  at: &Path,
) -> Result<
  impl Fn(&dyn console_panel_user_interface::page::Showing) + Send + Sync + 'static,
  Never,
> {
  let asking = held.clone();
  let path = at.to_path_buf();

  Ok(
    move |showing: &dyn console_panel_user_interface::page::Showing| {
      let Ok(()) = press(&asking, ViewerEvent::Shown(path.clone()), showing);
    },
  )
}

fn whole(runs: &console_program_contract::Command) -> Result<Vec<String>, Never> {
  let Ok(name) = runs.program.name();

  let mut arguments = vec![name.to_string()];
  arguments.extend(runs.arguments.clone());

  Ok(arguments)
}

fn quietly(held: &Shared, heard: ViewerEvent) -> Result<(), Never> {
  let Ok(_effects) = changed(held, Request::Event(heard));

  Ok(())
}

fn rows(held: &Shared) -> Result<Vec<Row>, Never> {
  let Ok(reply) = ask(held, Request::View);
  let view = match reply {
    Some(Reply::View(view)) => view,
    Some(_) | None => return Ok(Vec::new()),
  };
  viewer_rows(held, &view)
}

fn viewer_rows(held: &Shared, view: &View) -> Result<Vec<Row>, Never> {
  let Ok(chief) = chief_row(held, view);
  let mut every = vec![chief];

  match view.awake {
    Wake::No => return Ok(every),
    Wake::Yes => {}
  }

  let Ok(naming) = Row::naming(&view.shot.name, Aside(&view.where_in));
  let Ok(centered) = naming.in_the_middle();
  every.push(centered);

  match view.shot.kind {
    Kind::Film => {
      let Ok(bar) = bar_row(held, view.along);
      every.push(bar);
    }
    Kind::Picture => {}
  }

  let Ok(mut with_options) =
    what_is_this(every, held, view.shot.kind, &view.details, view.tracks);
  let Ok(transport) = transport(held, view);
  with_options.push(transport);

  Ok(with_options)
}

fn chief_row(held: &Shared, view: &View) -> Result<Row, Never> {
  let stepping = held.clone();
  let Ok(card) = match view.shot.kind {
    Kind::Picture => Row::picture(Picture::Showing(view.path.clone())),
    Kind::Film => Row::picture(Picture::Playing(view.path.clone())),
  };
  let Ok(opens) = Handler::and_stay(|showing| showing.open_out());
  let Ok(chooses) = card.choosing(opens);
  let Ok(adjusted) = chooses.adjusting(move |by| {
    let Ok(by_2) = fitted(by);
    let Ok(()) = walk(&stepping, by_2);
  });
  let Ok(ended) = adjusted.ended(Ends { less: "", more: "" });
  ended.chief()
}

fn where_in(watching: &Watching) -> Result<String, Never> {
  let Ok(alone) = alone(watching);

  Ok(match alone {
    Alone::No => {
      let Ok(which) = watching.reel.which();
      let Ok(many) = watching.reel.many();

      format!("{which} of {many}")
    }
    Alone::Yes => String::new(),
  })
}

fn what_is_this(
  rows: Vec<Row>,
  held: &Shared,
  kind: Kind,
  facts: &str,
  tracks: u32,
) -> Result<Vec<Row>, Never> {
  Ok(
    rows
      .into_iter()
      .map(|row| {
        let Ok(heading) = row.heading();

        match (heading, row.naming) {
          (console_panel_user_interface::page::Heading::Yes, false) => row,
          (console_panel_user_interface::page::Heading::Yes, true)
          | (console_panel_user_interface::page::Heading::No, _) => {
            let asking = held.clone();
            let facts_2 = facts.to_string();

            let Ok(offering) = row.offering(move |showing| {
              let Ok(()) = what_else(&asking, showing, kind, &facts_2, tracks);

              ActionOutcome::Stay
            });

            offering
          }
        }
      })
      .collect(),
  )
}

fn what_else(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  kind: Kind,
  facts: &str,
  tracks: u32,
) -> Result<(), Never> {
  match kind {
    Kind::Picture => picture_options(held, showing, facts),
    Kind::Film => film_options(held, showing, facts, tracks),
  }
}

fn picture_options(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  facts: &str,
) -> Result<(), Never> {
  let editing = held.clone();
  let mut does: Vec<&str> = editing::EDITS
    .iter()
    .map(|edit| {
      let Ok(says) = edit.says();

      says
    })
    .collect();

  does.push(FULL_SCREEN);

  showing.sure(
    "About This Picture",
    Subject(facts),
    &does,
    Box::new(move |showing_2, which| {
      let Ok(which_2) = console_core_number_conversion::index(which);

      match editing::EDITS.get(which_2) {
        Some(edit) => {
          let Ok(()) = edited(&editing, showing_2, *edit);
        }
        None => showing_2.open_out(),
      }
    }),
  );
  Ok(())
}

fn film_options(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  facts: &str,
  tracks: u32,
) -> Result<(), Never> {
  let speeding = held.clone();
  let wording = held.clone();
  let about = facts.to_string();
  showing.sure(
    "About This Video",
    Subject(facts),
    &["Speed", "Subtitles", FULL_SCREEN],
    Box::new(move |showing_3, which| match which {
      0 => {
        let Ok(()) = how_fast(&speeding, showing_3, &about);
      }
      1 => {
        let Ok(()) = which_words(&wording, showing_3, &about, tracks);
      }
      _ => showing_3.open_out(),
    }),
  );

  Ok(())
}

const FULL_SCREEN: &str = "Full Screen";

const ZOOM_IN_FIRST: &str = "Zoom in on what to keep, then choose Crop.";

const NOT_SAVED: &str = "The edited picture couldn't be saved.";

const NOT_EDITABLE: &str = "Editing this kind of picture isn't supported yet.";

fn unsaved(why: &EditError) -> Result<String, Never> {
  use editing::{DecodeError, EditProblem};

  Ok(match EditProblem::from(why) {
    EditProblem::DecodeError(DecodeError::Unsupported(at)) => {
      match at.extension().and_then(OsStr::to_str) {
        Some(ending) => format!(
          "Editing {} pictures isn't supported yet.",
          ending.to_uppercase()
        ),
        None => NOT_EDITABLE.to_string(),
      }
    }
    EditProblem::DecodeError(DecodeError::Rejected(_, format)) => {
      let Ok(says) = format.says();

      format!("Editing this kind of {says} isn't supported yet.")
    }
    EditProblem::SaveError(_) => NOT_SAVED.to_string(),
  })
}

fn edited(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  edit: Edit,
) -> Result<(), Never> {
  let Ok(framed) = showing.framed();
  let Ok(reply) = ask(held, Request::Edit(edit, framed));

  match reply {
    Some(Reply::Edited(EditReply::Saved)) => showing.refresh(),
    Some(Reply::Edited(EditReply::ZoomInFirst)) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Media Viewer"),
          ZOOM_IN_FIRST,
          None,
        ),
      );
    }
    Some(Reply::Edited(EditReply::Failed(fault))) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Media Viewer"),
          &fault,
          None,
        ),
      );
    }
    Some(_) | None => {}
  }

  Ok(())
}

fn how_fast(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  name: &str,
) -> Result<(), Never> {
  let setting = held.clone();
  let says: Vec<&str> = playing::SPEEDS.iter().map(|(says, _)| *says).collect();

  showing.sure(
    "Playback Speed",
    Subject(name),
    &says,
    Box::new(move |_, which| {
      let Ok(which_2) = console_core_number_conversion::fitted(which);
      let Ok(at) = now(&setting);
      let Ok(()) = quietly(&setting, ViewerEvent::Speed { which: which_2, at });
    }),
  );

  Ok(())
}

fn which_words(
  held: &Shared,
  showing: &dyn console_panel_user_interface::page::Showing,
  name: &str,
  tracks: u32,
) -> Result<(), Never> {
  let setting = held.clone();
  let Ok(said) = playing::captions(tracks);
  let says: Vec<&str> = said.iter().map(String::as_str).collect();

  showing.sure(
    "Subtitles",
    Subject(name),
    &says,
    Box::new(move |_, which| {
      let Ok(which_2) = console_core_number_conversion::fitted(which);
      let Ok(at) = now(&setting);
      let Ok(()) = quietly(&setting, ViewerEvent::Text { which: which_2, at });
    }),
  );

  Ok(())
}

fn transport(held: &Shared, view: &View) -> Result<Row, Never> {
  let running = view.running;
  let only = view.only;
  let kind = view.shot.kind;
  let name = view.shot.name.clone();
  let tracks = view.tracks;

  let mut presses = Vec::new();

  let Ok(()) = walking(held, only, Icon::Previous, -1, &mut presses);

  let at = match kind {
    Kind::Film => {
      let Ok(skip) = fitted::<u64, i32>(playing::SKIP.within_limits_divide(playing::STEP));
      let Ok(back) = skipping(held, Icon::Rewind, skip.within_limits_reverse_sign());
      let (on, wording) = (held.clone(), held.clone());
      let Ok(icon) = running.icon();
      let Ok(running_2) = ButtonPress::new(icon, Active::No, move |showing_2| {
        let Ok(at) = now(&on);
        let Ok(()) = press(&on, ViewerEvent::Running(at), showing_2);
      });
      let Ok(running_3) = running_2.chief();
      let Ok(forward) = skipping(held, Icon::FastForward, skip);
      let Ok(words) = ButtonPress::new(Icon::Subtitles, Active::No, move |showing_3| {
        let Ok(()) = which_words(&wording, showing_3, &name, tracks);
      });

      presses.push(back);

      let Ok(at) = fitted::<_, u32>(presses.len());

      presses.push(running_3);
      presses.push(forward);

      let Ok(()) = walking(held, only, Icon::Next, 1, &mut presses);

      presses.push(words);

      at
    }
    Kind::Picture => {
      let Ok(further) = zooming(Icon::ZoomOut, Closer::No);
      let Ok(closer) = zooming(Icon::ZoomIn, Closer::Yes);

      presses.push(further);

      let Ok(at) = fitted::<_, u32>(presses.len());

      presses.push(closer);

      let Ok(()) = walking(held, only, Icon::Next, 1, &mut presses);

      at
    }
  };

  let Ok(whole) = ButtonPress::new(Icon::FullScreen, Active::No, |showing_4| {
    showing_4.toggle_full_screen()
  });
  let Ok(whole_2) = whole.cornered();

  presses.push(whole_2);

  Row::pressing(presses, at)
}

fn walking(
  held: &Shared,
  only: Alone,
  icon: Icon,
  by: i32,
  presses: &mut Vec<ButtonPress>,
) -> Result<(), Never> {
  match only {
    Alone::Yes => {}
    Alone::No => {
      let stepping = held.clone();
      let Ok(walk) = ButtonPress::new(icon, Active::No, move |showing| {
        let Ok(()) = walk(&stepping, by);

        showing.refresh();
      });

      presses.push(walk);
    }
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closer {
  Yes,
  No,
}

fn zooming(icon: Icon, closer: Closer) -> Result<ButtonPress, Never> {
  let factor = match closer {
    Closer::Yes => console_panel_user_interface::zoom::STEP,
    Closer::No => 1.0 / console_panel_user_interface::zoom::STEP,
  };

  ButtonPress::new(icon, Active::No, move |showing| showing.zoom_by(factor))
}

fn skipping(held: &Shared, icon: Icon, by: i32) -> Result<ButtonPress, Never> {
  let skipping = held.clone();

  ButtonPress::new(icon, Active::No, move |showing| {
    let Ok(()) = scrub(&skipping, by);

    showing.refresh();
  })
}

fn bar_row(held: &Shared, along: playing::Along) -> Result<Row, Never> {
  let stepping = held.clone();
  let tapped = held.clone();

  let whole = match along.whole {
    1.. => {
      let Ok(clock) = positional(Duration::from_secs(along.whole));

      clock
    }
    0 => String::new(),
  };

  let Ok(at) = positional(Duration::from_secs(along.at));
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(row) = Row::new(&at, Aside(&whole), nothing);
  let Ok(row_2) = row.picturing(Picture::Bar(Bar {
    at: along.at,
    of: along.whole,
  }));
  let Ok(row_3) = row_2.ended(Ends { less: "", more: "" });
  let Ok(row_4) = row_3.adjusting(move |by| {
    let Ok(()) = scrub(&stepping, by);
  });

  row_4.seeking(move |showing, fraction| {
    let Ok(()) = seek_to(&tapped, Fraction(fraction));

    showing.refresh();
  })
}

fn now(held: &Shared) -> Result<Since, Never> {
  let Ok(reply) = ask(held, Request::Time);

  Ok(match reply {
    Some(Reply::Time(now)) => now,
    Some(_) | None => Since::ZERO,
  })
}

fn seek_to(held: &Shared, fraction: Fraction) -> Result<(), Never> {
  let Ok(at) = now(held);

  quietly(held, ViewerEvent::SoughtTo { fraction, at })
}

fn scrub(held: &Shared, by: i32) -> Result<(), Never> {
  let Ok(at) = now(held);

  quietly(held, ViewerEvent::Scrubbed { by, at })
}

fn walk(held: &Shared, by: i32) -> Result<(), Never> {
  let Ok(at) = now(held);

  quietly(held, ViewerEvent::Stepped { by, at })
}

const MEDIA: [Folder; 3] = [Folder::Pictures, Folder::Videos, Folder::Downloads];

const CARD: u32 = 0;

#[must_use = "this effect does nothing until it is run"]
fn media_index<Places: Locations, Files: Reader + FileSystem>(
  here: &Path,
) -> impl console_operating_system_atomic_writes::Effect<Vec<index::Found>, Never, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let mut folders = Vec::new();

    for folder in MEDIA {
      let Ok(found) = console_operating_system_atomic_writes::Effect::run(folder.user(), places);
      let at = match found {
        Some(at) => at,
        None => continue,
      };
      let Ok(status) = console_operating_system_atomic_writes::Effect::run(paths::status(&at), files);

      match status {
        Status::Directory => folders.push(at),
        Status::File | Status::Other | Status::Unavailable => {}
      }
    }

    folders.push(here.to_path_buf());

    let Ok(outermost) = index::outermost(&folders);
    let Ok(kinds) = kinds(files);

    index::under(&outermost, files, |at, file_source| {
      read_for_the_index(at, &kinds, file_source)
    })
  }
}

fn read_for_the_index(
  at: &Path,
  kinds: &Table,
  files: &mut impl FileSystem,
) -> Result<Vec<index::Read>, Never> {
  let entries =
    match console_operating_system_atomic_writes::Effect::run(filesystem::read_directory(at), files) {
      Ok(listing) => listing,
      Err(_unreadable_directory) => return Ok(Vec::new()),
    };
  let mut found = Vec::new();

  for entry in entries.flatten() {
    let name = match entry.file_name().into_string() {
      Ok(name) => name,
      Err(_not_text) => continue,
    };
    let path = entry.path();
    let Ok(status) = console_operating_system_atomic_writes::Effect::run(paths::status(&path), files);
    let Ok(classified) = index_entry(kinds, &name, status);
    found.extend(classified.map(|item| index::Read {
      name,
      path,
      entry: item,
    }));
  }

  Ok(found)
}

fn index_entry(kinds: &Table, name: &str, status: Status) -> Result<Option<index::Entry>, Never> {
  match status {
    Status::Directory => Ok(Some(index::Entry::Directory)),
    Status::File | Status::Other | Status::Unavailable => {
      let Ok(detected) = kinds.mime(name);
      let Ok(classified) = read_flatten(detected);
      Ok(classified.map(index::Entry::Media))
    }
  }
}

fn read_flatten(detected: Option<&MimeType>) -> Result<Option<MediaType>, Never> {
  match detected {
    Some(mime) => MediaType::from_mime(mime),
    None => Ok(None),
  }
}

fn media_rows(held: &Shared) -> Result<Vec<Row>, Never> {
  let Ok(reply) = ask(held, Request::Location);
  let (folder, standing) = match reply {
    Some(Reply::Location { folder, at }) => (folder, at),
    Some(_) | None => return Ok(Vec::new()),
  };
  let Ok(found) =
    console_operating_system_atomic_writes::Effect::run(media_index(&folder), &mut (LocalPlaces, LocalFiles));

  let mut rows: Vec<Row> = Vec::new();

  for thing in found {
    let Ok(row) = media_row(held, &standing, thing);
    rows.push(row);
  }

  console_panel_user_interface::page::lettered(rows)
}

fn media_row(held: &Shared, standing: &Path, thing: index::Found) -> Result<Row, Never> {
  let going = held.clone();
  let at = thing.path.clone();
  let Ok(kind) = thing.media.kind();
  let picture = match kind {
    Kind::Picture => Picture::At(thing.path.clone()),
    Kind::Film => Picture::Named(Icon::Film),
  };

  let Ok(mime) = thing.media.mime();
  let aside = match (thing.path == standing).then_some(console_panel_user_interface::page::NOW) {
    Some(label) => format!("{mime} ({label})"),
    None => mime.to_string(),
  };

  let Ok(stands) = Handler::and_stay(move |showing| {
    let Ok(()) = looked_at(&going, &at, showing);
  });
  let Ok(row) = Row::new(&thing.name, Aside(&aside), stands);
  let Ok(row_2) = row.picturing(picture);

  media_actions(held, &thing, row_2)
}

fn media_actions(held: &Shared, thing: &index::Found, row_2: Row) -> Result<Row, Never> {
  match thing.path.to_str() {
    Some(path) => {
      let Ok(selectable) = row_2.selectable(path);
      let Ok(shows) = shown_in_the_files(held, &thing.path);
      let Ok(offering) =
        console_panel_user_interface::page::shown_or_selected(&thing.name, &thing.path, shows);
      let Ok(row_3) = selectable.offering(offering);

      Ok(row_3)
    }
    None => Ok(row_2),
  }
}

fn looked_at(
  held: &Shared,
  at: &Path,
  showing: &dyn console_panel_user_interface::page::Showing,
) -> Result<(), Never> {
  let Ok(effects) = changed(held, Request::Open(at.to_path_buf()));

  perform(effects, showing)
}

fn stir(held: &Shared) -> Result<WakeOutcome, Never> {
  let Ok(reply) = ask(held, Request::Wake);

  Ok(match reply {
    Some(Reply::WakeResult(wake)) => wake,
    Some(_) | None => WakeOutcome::AlreadyAwake,
  })
}

fn pages(held: &Shared) -> Result<Vec<Page>, Never> {
  let drawing = held.clone();
  let stirring = held.clone();
  let listing = held.clone();
  let compute_draw = move || {
    let Ok(rows) = rows(&drawing);
    rows
  };
  let Ok(asked) = Rows::computed(compute_draw.clone());
  let Ok(page) = Page::new("Viewing", asked);
  let Ok(page_with_draw) = page.meanwhile(compute_draw);
  let Ok(looking) = page_with_draw.stirring(move || {
    let Ok(stirred) = stir(&stirring);

    stirred
  });
  let compute_media = move || {
    let Ok(rows) = media_rows(&listing);
    rows
  };
  let Ok(asked_2) = Rows::computed(compute_media.clone());
  let Ok(page_2) = Page::new("Media", asked_2);
  let Ok(page_with_media) = page_2.meanwhile(compute_media);
  let Ok(media) = page_with_media.trashing_selected();

  Ok(vec![looking, media])
}

fn by_default() -> Result<Option<PathBuf>, Never> {
  Ok(
    MEDIA
      .into_iter()
      .flat_map(|folder| {
        let Ok(hers) = LocalPlaces::run(folder.user());

        hers
      })
      .find(|folder| LocalFiles::run(paths::status(folder)) == Ok(Status::Directory)),
  )
}

fn standing_on(
  asked: &Path,
  cores: console_operating_system_workers::Cores,
) -> Result<Option<Looking>, Never> {
  let Ok(here) = LocalViewer::run(Looking::of(asked, cores));

  match here {
    Some(looking) => return Ok(Some(looking)),
    None => {}
  }

  let Ok(found) =
    console_operating_system_atomic_writes::Effect::run(media_index(asked), &mut (LocalPlaces, LocalFiles));

  let first = match found.first() {
    Some(first) => first.path.clone(),
    None => return Ok(None),
  };

  LocalViewer::run(Looking::of(&first, cores))
}

pub const WHO: &str = "viewer";

const RESUME_AT: Flag = Flag {
  spelling: "--resume-at",
  takes: Takes::Value("SECONDS"),
  about: "open a video paused at this position",
};

const RESUME_SPEED: Flag = Flag {
  spelling: "--resume-speed",
  takes: Takes::Value("INDEX"),
  about: "restore the previous playback speed",
};
const RESUME_CAPTIONS: Flag = Flag {
  spelling: "--resume-captions",
  takes: Takes::Value("TRACK"),
  about: "restore the previous caption track",
};

pub const COMMAND: Command = Command {
  name: env!("CARGO_PKG_NAME"),
  about: "a picture or a film; with nothing, the pictures folder",
  flags: &[RESUME_AT, RESUME_SPEED, RESUME_CAPTIONS],
  operands: Operands::Optional("FILE-OR-FOLDER"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
  Opening,
  None,
}

pub fn worth_opening(arguments: &[String]) -> Result<Worth, Never> {
  let Ok(asked) = asked_for(arguments);

  let asked_3 = match asked {
    Some(asked_2) => asked_2,
    None => return Ok(Worth::Opening),
  };

  worth_opening_with_asked(&asked_3)
}

fn worth_opening_with_asked(asked_3: &PathBuf) -> Result<Worth, Never> {
  match LocalFiles::run(paths::status(asked_3)) {
    Ok(Status::Directory) => return Ok(Worth::Opening),
    Ok(Status::File | Status::Other | Status::Unavailable) => {}
  }

  let Ok(cores) = console_operating_system_workers::Cores::one();
  let Ok(found) = LocalViewer::run(Looking::of(asked_3, cores));

  match found {
    Some(Looking { .. }) => Ok(Worth::Opening),
    None => {
      console_core_logging::warn!(
        "viewer: {}: this is neither a picture nor a film",
        asked_3.display()
      );

      Ok(Worth::None)
    }
  }
}

fn asked_for(arguments: &[String]) -> Result<Option<PathBuf>, Never> {
  match read(&COMMAND, arguments) {
    Ok(line) => starting_path(&line),
    Err(_invalid_arguments) => Ok(None),
  }
}

fn starting_path(line: &CommandLine<NoSubcommand>) -> Result<Option<PathBuf>, Never> {
  let Ok(operands) = line.operands();
  let said = operands
    .first()
    .reject(|said| said.is_empty())
    .map(PathBuf::from);

  match said {
    Some(said_2) => Ok(Some(said_2)),
    None => {
      let Ok(folder) = by_default();

      let folder_3 = match folder {
        Some(folder_2) => folder_2,
        None => return Ok(None),
      };

      Ok(Some(folder_3))
    }
  }
}

const NOTHING_HERE: &str = "No Pictures or Videos";

const NO_FOLDER: &str = "No Pictures Folder";

fn saying_only(says: &'static str) -> Result<Card, Never> {
  Card::new(move || {
    let Ok(row) = Row::placeholder(says);
    let Ok(page) = Page::new("Media", Rows::Fixed(vec![row]));

    vec![page]
  })
}

fn resume_option<T: FromStr>(
  line: &CommandLine<NoSubcommand>,
  flag: Flag,
) -> Result<Option<T>, Never> {
  Ok(match line.parsed(flag) {
    Ok(value) => value,
    Err(_invalid_value) => {
      console_core_logging::warn!(
        "viewer: using the default after an invalid {} value",
        flag.spelling
      );
      None
    }
  })
}

fn restore_playback(
  looking: &mut Looking,
  asked: &Path,
  line: &CommandLine<NoSubcommand>,
) -> Result<(), Never> {
  let Ok(at) = looking.at();
  let Ok(shot) = looking.watching.current();

  match (at.as_path().cmp(asked), shot.kind) {
    (Ordering::Equal, Kind::Film) => {}
    (Ordering::Less | Ordering::Greater, _) | (_, Kind::Picture) => return Ok(()),
  }

  match resume_option::<u64>(line, RESUME_AT) {
    Ok(Some(second)) => looking.watching.along.at = second,
    Ok(None) => {}
  }

  restore_playback_resume_option(looking, line)
}

fn restore_playback_resume_option(
  looking: &mut Looking,
  line: &CommandLine<NoSubcommand>,
) -> Result<(), Never> {
  match resume_option::<u32>(line, RESUME_SPEED) {
    Ok(Some(speed)) => looking.watching.speed = speed,
    Ok(None) => {}
  }

  match resume_option::<u32>(line, RESUME_CAPTIONS) {
    Ok(Some(track)) => {
      let Ok(captions) = playing::Captions::from_track(track);
      looking.watching.captions = captions;
    }
    Ok(None) => {}
  }

  Ok(())
}

pub fn card(arguments: &[String], cores: console_operating_system_workers::Cores) -> Result<Card, Never> {
  let line = match read(&COMMAND, arguments) {
    Ok(line) => line,
    Err(_invalid_arguments) => return saying_only(NO_FOLDER),
  };
  let Ok(asked) = starting_path(&line);

  let asked_3 = match asked {
    Some(asked_2) => asked_2,
    None => return saying_only(NO_FOLDER),
  };

  card_with_asked(cores, &line, &asked_3)
}

fn card_with_asked(
  cores: console_operating_system_workers::Cores,
  line: &CommandLine<NoSubcommand>,
  asked_3: &PathBuf,
) -> Result<Card, Never> {
  let Ok(found) = standing_on(asked_3, cores);

  let mut looking = match found {
    Some(looking) => looking,
    None => return saying_only(NOTHING_HERE),
  };

  let Ok(()) = restore_playback(&mut looking, asked_3, line);
  let Ok(()) = looking.remember();

  let mut worker = match HostWorkers::run(Owner::start(looking)) {
    Ok(worker) => worker,
    Err(fault) => {
      console_core_logging::warn!("could not start the media viewer: {fault}");

      return saying_only("The viewer could not start");
    }
  };
  let address = worker.address.clone();
  let Ok(listener) = listen(address.clone());
  let Ok(card) = Card::new(move || {
    let Ok(pages) = pages(&address);

    pages
  });

  card.shutting(Box::new(move || {
    drop(listener);
    HostWorkers::run(worker.close())
  }))
}

#[cfg(test)]
mod tests {
  use std::error::Error;

  use super::*;

  #[derive(Default)]
  struct Bookmarks {
    written: Vec<Vec<String>>,
    current: Option<Vec<String>>,
  }

  impl Sessions for Bookmarks {
    fn publish(
      &mut self,
      application: &str,
      arguments: &[&str],
    ) -> Result<(), console_operating_system_atomic_writes::Unwritten> {
      assert_eq!(application, "console-application-media-viewer");
      let saved: Vec<_> = arguments.iter().map(|word| (*word).to_owned()).collect();
      self.current = Some(saved.clone());
      self.written.push(saved);
      Ok(())
    }

    fn arguments(&mut self, pid: u32, application: &str) -> Result<Option<Vec<String>>, Never> {
      assert_eq!(pid, std::process::id());
      assert_eq!(application, "viewer");
      Ok(self.current.clone())
    }

    fn forget(&mut self) -> Result<(), Never> {
      self.current = None;
      Ok(())
    }
  }

  #[test]
  fn prepare_captures_the_exact_second_and_checks_existing_receipts() -> std::io::Result<()> {
    let mut store = Bookmarks::default();
    let Ok(mut reported) = Launch::new(COMMAND.name);
    let at = |second| PlaybackBookmark {
      file: "film".to_owned(),
      interval: 5,
      second,
      speed: 125,
      captions: 2,
    };

    for second in [10, 14] {
      let Ok(_outcome) = report(&mut reported, at(second), Capture::Playing, &mut store);
    }

    assert_eq!(store.written.len(), 1);

    for _ in 0..2 {
      let Ok(confirmed) = report(&mut reported, at(14), Capture::Prepare, &mut store);
      assert_eq!(confirmed, Outcome::Current);
    }

    assert_eq!(store.written.len(), 2);
    let words = at(14).arguments()?;
    assert_eq!(store.current.as_deref(), Some(words.as_slice()));
    let Ok(()) = store.forget();
    let Ok(missing) = report(&mut reported, at(14), Capture::Prepare, &mut store);
    assert_eq!(missing, Outcome::AtRisk);
    let Ok(retried) = report(&mut reported, at(14), Capture::Prepare, &mut store);
    assert_eq!(retried, Outcome::Current);
    assert_eq!(store.written.len(), 3);
    Ok(())
  }

  #[test]
  fn only_position_changes_within_the_current_interval_are_coalesced() {
    let saved = PlaybackBookmark {
      file: "film".to_owned(),
      interval: 5,
      second: 10,
      speed: 100,
      captions: 0,
    };
    let mut next = PlaybackBookmark {
      file: saved.file.clone(),
      second: 14,
      ..saved
    };
    assert_eq!(saved.covers(&next), Ok(Coverage::Current));
    next.second = 5;
    assert_eq!(saved.covers(&next), Ok(Coverage::Different));
    next.second = 11;
    next.interval = 1;
    assert_eq!(saved.covers(&next), Ok(Coverage::Different));
    next.second = 10;
    next.captions = 1;
    assert_eq!(saved.covers(&next), Ok(Coverage::Different));
  }

  fn a_folder_with_a_film() -> Result<PathBuf, Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-card"),
    )?;
    let Ok(silent) = paths::fixture("red-then-blue.av1.mkv");

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::copy(
      silent,
      folder.join("silent.mkv"),
    ))?;

    Ok(folder)
  }

  #[test]
  fn play_starts_the_film_its_clock_moves_on_and_pause_stops_it_where_it_was()
  -> Result<(), Box<dyn Error>> {
    let folder = a_folder_with_a_film()?;
    let source = folder.join("silent.mkv");
    let Ok(cores) = console_operating_system_workers::Cores::one();
    let Ok(opened) = LocalViewer::run(Looking::of(&source, cores));
    let mut looking = opened.ok_or("a folder with a film in it opens on the film")?;

    let Ok(()) = looking.in_step();

    assert!(looking.film.is_none(), "a film opens stopped");
    assert_eq!(
      looking.watching.along.whole, 2,
      "the length of the film is known before it plays"
    );

    let ::core::result::Result::Ok(_) = looking.handle_event(ViewerEvent::Running(Since::ZERO));
    let Ok(()) = looking.in_step();

    assert!(looking.film.is_some(), "play started nothing");

    let Ok(patience) = console_operating_system_waiting::Schedule::of(console_core_time::Duration::from_secs(20));
    let Ok(moved) = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_handed(
      patience,
      &mut looking,
      |viewer| {
        let Ok(()) = viewer.in_step();

        Ok(match viewer.watching.along.at {
          1.. => console_operating_system_waiting::Ready::Yes,
          0 => console_operating_system_waiting::Ready::NotYet,
        })
      },
    ));

    assert_eq!(
      moved,
      console_operating_system_waiting::Outcome::Happened,
      "the clock under the film never moved"
    );

    let ::core::result::Result::Ok(_) = looking.handle_event(ViewerEvent::Running(Since::ZERO));
    let Ok(()) = looking.in_step();
    let stopped_at = looking.watching.along.at;

    assert!(looking.film.is_none(), "pause left the film playing");
    assert!(stopped_at >= 1, "pause lost the place: {stopped_at}");
    let stopped = looking
      .sound
      .as_ref()
      .ok_or("pause did not return audio ownership")?;
    let Ok(clock_after_pause) = stopped.position_reader();

    let ::core::result::Result::Ok(_) = looking.handle_event(ViewerEvent::Running(Since::ZERO));
    let Ok(()) = looking.in_step();
    assert!(matches!(clock_after_pause.position(), Ok(Some(_position))));
    let resumed = looking.film.as_ref().map(|film_2| {
      let Ok(Seconds(at)) = SystemMonotonicClock::run(film_2.at());

      at
    });

    drop(looking);
    check_resumed(&folder, resumed)
  }

  #[cfg(test)]
  fn check_resumed(folder: &Path, resumed: Option<f64>) -> Result<(), Box<dyn Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(folder),
    )?;

    let from = resumed.ok_or("play again started nothing")?;

    assert!(from >= 1.0, "play again started from the beginning: {from}");

    Ok(())
  }

  #[test]
  fn a_picture_that_cannot_be_edited_says_which_kind_it_is() {
    let heic = EditError::Unsupported(PathBuf::from("/p/phone.heic"));
    let cmyk = EditError::Rejected(
      PathBuf::from("/p/print.jpg"),
      console_media_pictures::Format::Jpeg,
    );
    let unnamed = EditError::Unsupported(PathBuf::from("/p/scan"));

    assert_eq!(
      unsaved(&heic),
      Ok(String::from("Editing HEIC pictures isn't supported yet."))
    );
    assert_eq!(
      unsaved(&cmyk),
      Ok(String::from(
        "Editing this kind of JPEG isn't supported yet."
      ))
    );
    assert_eq!(unsaved(&unnamed), Ok(String::from(NOT_EDITABLE)));
  }
}
