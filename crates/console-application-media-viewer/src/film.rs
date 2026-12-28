//! A film, played: its sound through the speaker and its pictures onto the card.
//!
//! The sound and the pictures are read apart, from the same place in the film,
//! and kept together by one clock. The sound is `console_music_playback`'s
//! `Sounding`, which is already the one place on this device that turns a file
//! into something heard, and it already knows how far through the file the
//! speaker has got. So the sound is the clock: each picture comes out of
//! `console_film_decoding` knowing which moment of the film it is, and is
//! handed to the card when the sound reaches that moment. A picture whose
//! moment has passed by the time it is decoded is not coloured or drawn, so a
//! slow machine shows fewer pictures of a film that stays in step with its
//! sound instead of every picture of one that falls behind it. A film with no
//! sound has no speaker to follow, and follows the wall instead.
//!
//! **Nothing is paused.** A pause lets the pictures go and keeps where the
//! film had got to, which is `Sounding`'s own argument for the music player
//! and it holds here for the same reasons: a decoder held open keeps the
//! machine awake for nobody. A seek, a speed and a choice of subtitles are the
//! same: the film is started again from where it is, with the new thing asked
//! for. [`next`] is that decision, and it is arithmetic, so it is what the
//! tests press.
//!
//! **The card is told, not asked.** Each picture goes to `console_panel_user_interface::frames`,
//! which repaints the picture's own rectangle and nothing else, and once a
//! second of film the rows are asked for again so that the clock and the bar
//! under the picture move on. The words, the bar and the buttons are painted
//! once a second and the film as often as it has pictures.
//!
//! **Subtitles go with the picture they are said over.** libass drew them into
//! the frames when ffmpeg made the frames. Now each picture is handed to the
//! card with the lines due at its moment, and the card draws them over the
//! foot of the picture in its own letters -- so a line cannot fall out of step
//! with the picture, and it is as legible as every other word on the card. The
//! lines come from a track in the film or a file beside it, read by
//! `console_core_subtitle_files`.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use std::cell::Cell;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{
  Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};
use std::time::Instant;

use console_concurrency::{Cores, Effect, HostWorkers, Worker, Workers};
use console_core_atomic_writes::LocalFiles;
use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_u64};
use console_core_subtitle_files::{Cue, Seconds, Written};
use console_core_time::MonotonicClock;
#[cfg(test)]
use console_film_decoding::LocalFilmFiles;
use console_film_decoding::{FilmFiles, FramesPerSecond, Picture};
use console_music_playback::sounding::{LocalPlayback, PositionReader, Sounding, Tempo, Wanted};
use console_operating_system::program_runtime::compute::Vulkan;
use console_panel_user_interface::ui::shapes::Pixels;
use console_waiting::clock::SystemMonotonicClock;

pub use console_film_decoding::Sound;

use crate::paths::{self, Name, Status};
use crate::playing::{self, Captions};

#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
  pub rate: FramesPerSecond,
  pub seconds: Seconds,
  pub sound: Sound,
  pub words: u32,
}

const ORDINARY_RATE: f64 = 30.0;

const FASTEST_RATE: f64 = 60.0;

#[must_use = "this effect does nothing until it is run"]
pub fn facts<Dependency: FilmFiles>(
  film: &Path,
) -> impl Effect<Option<Facts>, Never, Dependency> {
  move |files: &mut Dependency| facts_with(film, files)
}

fn facts_with(film: &Path, files: &mut impl FilmFiles) -> Result<Option<Facts>, Never> {
  let opened = console_film_decoding::open(film).run(files);

  let opened_3 = match opened {
    Ok(Some(opened_2)) => opened_2,
    Ok(None) => return Ok(None),
    Err(fault) => {
      console_core_logging::warn!("{fault}");

      return Ok(None);
    }
  };

  let Ok(facts) = opened_3.facts();

  Ok(facts.map(|facts_3| {
    let Ok(words) = fitted::<_, u32>(facts_3.subtitles.len());

    Facts {
      rate: FramesPerSecond(match facts_3.rate.0.partial_cmp(&0.0) {
        Some(Ordering::Greater) => facts_3.rate.0.min(FASTEST_RATE),
        Some(Ordering::Equal) | Some(Ordering::Less) | None => ORDINARY_RATE,
      }),
      seconds: Seconds(facts_3.seconds.0.max(0.0)),
      sound: facts_3.sound,
      words,
    }
  }))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackRequest {
  pub film: PathBuf,
  pub from: Seconds,
  pub speed: u32,
  pub captions: Captions,
  pub sought: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
  None,
  Start,
  Stop,
}

impl From<bool> for Next {
  fn from(same: bool) -> Self {
    match same {
      true => Self::None,
      false => Self::Start,
    }
  }
}

pub fn next(
  playing: Option<&PlaybackRequest>,
  wanted: Option<&PlaybackRequest>,
) -> Result<Next, Never> {
  Ok(match (playing, wanted) {
    (None, None) => Next::None,
    (Some(_), None) => Next::Stop,
    (None, Some(_)) => Next::Start,
    (Some(playing_2), Some(wanted_2)) => {
      let same = (
        &playing_2.film,
        &playing_2.speed,
        &playing_2.captions,
        &playing_2.sought,
      ) == (
        &wanted_2.film,
        &wanted_2.speed,
        &wanted_2.captions,
        &wanted_2.sought,
      );

      Next::from(same)
    }
  })
}

pub fn sidecars(film: &Path) -> Result<Vec<PathBuf>, Never> {
  let name = match film.file_name() {
    Some(name) => name,
    None => return Ok(Vec::new()),
  };

  let folder = match film.parent() {
    Some(folder) => folder,
    None => return Ok(Vec::new()),
  };

  let Ok(said) = playing::beside(name);

  Ok(
    said
      .into_iter()
      .flat_map(|filename| {
        let Ok(child) = Name::new(&filename);

        child.map(|child_2| folder.join(child_2))
      })
      .reject(|at| LocalFiles::run(paths::status(at)) != Ok(Status::File))
      .collect(),
  )
}

fn cues(
  at: &Path,
  film: &console_film_decoding::Film,
  captions: Captions,
) -> Result<Vec<Cue>, Never> {
  let Ok(track) = captions.track();

  let track_3 = match track {
    Some(track_2) => track_2,
    None => return Ok(Vec::new()),
  };

  let Ok(facts) = film.facts();

  let inside = match facts {
    Some(facts_2) => facts_2.subtitles,
    None => Vec::new(),
  };

  let Ok(wanted) = index(track_3);

  match inside.get(wanted) {
    Some(subtitles) => {
      return Ok(
        match console_film_decoding::run_shared(
          console_film_decoding::Film::cues(subtitles),
          film,
        ) {
          Ok(cues) => cues,
          Err(fault) => {
            console_core_logging::warn!("{fault}");

            Vec::new()
          }
        },
      );
    }
    None => {}
  }

  let Ok(inside_2) = fitted::<_, u32>(inside.len());
  let Ok(beyond) = index(track_3.within_limits_subtract(inside_2));
  let Ok(beside) = sidecars(at);

  let file = match beside.get(beyond) {
    Some(file) => file,
    None => return Ok(Vec::new()),
  };

  let written = file
    .extension()
    .and_then(OsStr::to_str)
    .and_then(|extension| {
      let Ok(format) = Written::from_extension(extension);
      format
    });
  let format = match written {
    Some(format) => format,
    None => return Ok(Vec::new()),
  };
  let bytes = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(file),
  ) {
    Ok(bytes) => bytes,
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", file.display());

      return Ok(Vec::new());
    }
  };

  console_core_subtitle_files::read(&bytes, format)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Going {
  On,
  Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
  Yes,
  No,
}

struct Control {
  cancel: Receiver<()>,
  ended: SyncSender<()>,
}

#[derive(Clone)]
enum Clock {
  Audio {
    position: PositionReader,
    from: Seconds,
  },
  Wall {
    from: Seconds,
    tempo: Tempo,
    began: Instant,
  },
}

impl Clock {
  #[must_use = "this effect does nothing until it is run"]
  fn now<'clock, Dependency: MonotonicClock<Instant = Instant>>(
    &self,
  ) -> impl Effect<Seconds, Never, &'clock Dependency> {
    move |clock: &mut &'clock Dependency| self.now_with(*clock)
  }

  fn now_with(&self, clock: &impl MonotonicClock<Instant = Instant>) -> Result<Seconds, Never> {
    match self {
      Clock::Audio { position, from } => {
        let Ok(position_2) = position.position();

        Ok(match position_2 {
          Some(seconds) => Seconds(seconds),
          None => *from,
        })
      }
      Clock::Wall { from, tempo, began } => {
        let Ok(at) = clock.now();
        let since = at.time_since_or_zero(*began);

        Ok(Seconds(from.0 + since.as_secs_f64() * tempo.0))
      }
    }
  }
}

pub struct Film {
  pub asked: PlaybackRequest,
  clock: Clock,
  cancel: Option<SyncSender<()>>,
  completed: Receiver<()>,
  ended_seen: Cell<Ended>,
  pictures: Option<Worker>,
  sound: Option<Sounding>,
}

#[derive(Clone, Copy)]
pub struct LocalVideoPlayback;

impl LocalVideoPlayback {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Workers for LocalVideoPlayback {
  type StartError = std::io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    HostWorkers::default().parallelism()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> std::io::Result<Worker> {
    HostWorkers::default().start(name, work)
  }
}

impl MonotonicClock for LocalVideoPlayback {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl Film {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<
    Dependency: Workers + MonotonicClock<Instant = Instant> + Clone + Send + 'static,
  >(
    asked: PlaybackRequest,
    facts: &Facts,
    room: Size<u32>,
    sound: Sounding,
    cores: Cores,
  ) -> impl Effect<Film, Never, Dependency> {
    move |services: &mut Dependency| Self::start_with(asked, facts, room, sound, cores, services)
  }

  fn start_with(
    asked: PlaybackRequest,
    facts: &Facts,
    room: Size<u32>,
    sound: Sounding,
    cores: Cores,
    services: &(impl Workers + MonotonicClock<Instant = Instant> + Clone + Send + 'static),
  ) -> Result<Film, Never> {
    let Ok((_, speed)) = playing::speed(asked.speed);
    let tempo = Tempo(speed);
    let clock = match facts.sound {
      Sound::Audible => {
        let Ok(()) = LocalPlayback::run(sound.play_at(&asked.film, asked.from.0, tempo));
        let Ok(position) = sound.position_reader();

        Clock::Audio {
          position,
          from: asked.from,
        }
      }
      Sound::Silent => {
        let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));

        let Ok(began) = services.now();

        Clock::Wall {
          from: asked.from,
          tempo,
          began,
        }
      }
    };
    let picture_clock = clock.clone();
    let (cancel, stopped) = sync_channel(0);
    let (ended, completed) = sync_channel(1);
    let control = Control {
      cancel: stopped,
      ended,
    };

    let showing = Showing {
      film: asked.film.clone(),
      from: asked.from,
      tempo,
      rate: facts.rate,
      size: room,
      captions: asked.captions,
      cores,
    };
    let time = services.clone();
    let started = services.start("video frames".to_string(), move || {
      let Ok(()) = shown(&showing, &picture_clock, &control, &time);
    });

    let pictures = match started {
      Ok(worker) => Some(worker),
      Err(fault) => {
        console_core_logging::warn!("could not start the video worker: {fault}");
        let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));

        None
      }
    };

    Ok(Film {
      asked,
      clock,
      cancel: Some(cancel),
      completed,
      ended_seen: Cell::new(Ended::No),
      pictures,
      sound: Some(sound),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn at<'clock, Dependency: MonotonicClock<Instant = Instant>>(
    &self,
  ) -> impl Effect<Seconds, Never, &'clock Dependency> {
    self.clock.now()
  }

  pub fn ended(&self) -> Result<Ended, Never> {
    match self.completed.try_recv() {
      Ok(()) | Err(TryRecvError::Disconnected) => self.ended_seen.set(Ended::Yes),
      Err(TryRecvError::Empty) => return Ok(self.ended_seen.get()),
    }

    Ok(Ended::Yes)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn stop<Dependency: Workers>(mut self) -> impl Effect<Option<Sounding>, Never, Dependency> {
    move |workers: &mut Dependency| {
      let Ok(()) = self.stop_worker(workers);

      Ok(self.sound.take())
    }
  }

  fn stop_worker(&mut self, workers: &impl Workers) -> Result<(), Never> {
    drop(self.cancel.take());

    let Ok(()) = self.stop_worker_sound();

    match self.pictures.take() {
      Some(worker) => match workers.join(worker) {
        Ok(()) => {}
        Err(_panicked) => console_core_logging::warn!("the video worker stopped before closing"),
      },
      None => {}
    }

    Ok(())
  }

  fn stop_worker_sound(&mut self) -> Result<(), Never> {
    match &self.sound {
      Some(sound) => {
        let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));
      }
      None => {}
    }

    Ok(())
  }
}

impl Drop for Film {
  fn drop(&mut self) {
    let Ok(()) = self.stop_worker(&HostWorkers::default());
  }
}

struct Showing {
  film: PathBuf,
  from: Seconds,
  tempo: Tempo,
  rate: FramesPerSecond,
  size: Size<u32>,
  captions: Captions,
  cores: Cores,
}

fn state(control: &Control) -> Result<Going, Never> {
  Ok(match control.cancel.try_recv() {
    Ok(()) | Err(TryRecvError::Disconnected) => Going::Off,
    Err(TryRecvError::Empty) => Going::On,
  })
}

fn wait(control: &Control, seconds: Seconds) -> Result<Going, Never> {
  const LONGEST: Seconds = Seconds(0.25);
  let long = match Duration::try_from_secs_f64(seconds.0.clamp(0.0, LONGEST.0)) {
    Ok(long) => long,
    Err(fault) => {
      console_core_logging::warn!("invalid wait for a video frame: {fault}");

      return Ok(Going::Off);
    }
  };

  Ok(match control.cancel.recv_timeout(long) {
    Ok(()) | Err(RecvTimeoutError::Disconnected) => Going::Off,
    Err(RecvTimeoutError::Timeout) => Going::On,
  })
}

fn drawn(picture: &Picture, room: Size<u32>, cores: Cores) -> Result<Pixels, Never> {
  let Ok(shown) = picture.size();
  let Ok(made) = console_pictures::fit_within(shown, room);
  let Ok(drawn) = picture.color_pixels_at(made, cores);

  drawn.into_strided()
}

struct VideoCompute {
  device: Vulkan,
  shader: PathBuf,
}

impl VideoCompute {
  fn configured() -> Result<Option<Self>, Never> {
    let Ok(configured) = LocalPlaces::run(console_core_places::video_compute());
    Ok(configured.map(|paths| {
      let Ok(device) = Vulkan::new(paths.worker);
      Self {
        device,
        shader: paths.shader,
      }
    }))
  }
}

fn shown(
  showing: &Showing,
  clock: &Clock,
  control: &Control,
  time: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Never> {
  let Ok(going) = state(control);

  match going {
    Going::Off => return Ok(()),
    Going::On => {}
  }

  let opened =
    console_film_decoding::LocalFilmFiles::run(console_film_decoding::open(&showing.film));

  let film = match opened {
    Ok(Some(film)) => film,
    Ok(None) => return ended(control),
    Err(fault) => {
      console_core_logging::warn!("opening the film: {fault}");

      return ended(control);
    }
  };

  let Ok(cues) = cues(&showing.film, &film, showing.captions);
  let pictures = film.pictures(showing.from, &showing.cores);

  let mut pictures_3 = match pictures {
    Ok(Some(pictures_2)) => pictures_2,
    Ok(None) => return ended(control),
    Err(fault) => {
      console_core_logging::warn!("starting video playback: {fault}");

      return ended(control);
    }
  };

  let mut skipped = 0_u64;
  let Ok(compute) = VideoCompute::configured();
  let played = console_core_iteration::iterate(
    (&mut pictures_3, u64::MAX, &mut skipped, compute),
    |(pictures_4, said_second, skipped_2, mut compute_2)| {
      let Ok(going_2) = state(control);

      match going_2 {
        Going::Off => return Ok(Step::Halt(Stop::TurnedOff)),
        Going::On => {}
      }

      let next = console_film_decoding::Effect::run(
        console_film_decoding::Pictures::next_picture(),
        &mut *pictures_4,
      );

      let picture = match next {
        Ok(Some(picture)) => picture,
        Ok(None) => return Ok(Step::Halt(Stop::FilmOver)),
        Err(fault) => return Ok(Step::Halt(Stop::DecodeFailed(fault))),
      };

      let Ok(put) = put(
        showing,
        (clock, control),
        &picture,
        &cues,
        &mut compute_2,
        time,
      );

      Ok(match put {
        Put::Off => Step::Halt(Stop::TurnedOff),
        Put::Late => {
          *skipped_2 = skipped_2.within_limits_add(1);

          Step::Again((pictures_4, said_second, skipped_2, compute_2))
        }
        Put::Shown(due) => {
          let Ok(second) = toward_zero_u64(due.0);

          match second.cmp(&said_second) {
            Ordering::Equal => {}
            Ordering::Less | Ordering::Greater => {
              let Ok(()) = console_panel_user_interface::frames::tell(
                console_panel_user_interface::frames::Notice::Rows,
              );
            }
          }

          Step::Again((pictures_4, second, skipped_2, compute_2))
        }
      })
    },
  );

  let Ok(()) = console_film_decoding::run_shared(pictures_3.close(), &showing.cores);

  let terminal = match played {
    Ok(stop) => stop,
    Err(fault) => {
      console_core_logging::warn!("video playback stopped unexpectedly: {fault}");

      return ended(control);
    }
  };

  let Ok(()) = shown_terminal(skipped, &terminal);

  shown_with_terminal(control, terminal)
}

fn shown_terminal(skipped: u64, terminal: &Stop) -> Result<(), Never> {
  match terminal {
    Stop::DecodeFailed(fault) => {
      console_core_logging::warn!(
        "video decoding stopped after skipping {skipped} late frames: {fault}"
      );
    }
    Stop::FilmOver | Stop::TurnedOff => match skipped {
      0 => {}
      _ => console_core_logging::warn!("skipped {skipped} late video frames during playback"),
    },
  }

  Ok(())
}

fn shown_with_terminal(control: &Control, terminal: Stop) -> Result<(), Never> {
  match terminal {
    Stop::TurnedOff => Ok(()),
    Stop::FilmOver | Stop::DecodeFailed(_) => ended(control),
  }
}

enum Put {
  Shown(Seconds),
  Late,
  Off,
}

fn put(
  showing: &Showing,
  keeping: (&Clock, &Control),
  picture: &Picture,
  cues: &[Cue],
  compute: &mut Option<VideoCompute>,
  time: &impl MonotonicClock<Instant = Instant>,
) -> Result<Put, Never> {
  let (clock, control) = keeping;
  let a_frame = 1.0 / showing.rate.0;
  let Ok(due) = picture.at();
  let Ok(still) = until_due(
    clock,
    control,
    Due {
      at: Seconds(due),
      early: Seconds(a_frame / 2.0),
      tempo: showing.tempo,
    },
    time,
  );

  match still {
    Going::Off => return Ok(Put::Off),
    Going::On => {}
  }

  let Ok(still_2) = state(control);

  match still_2 {
    Going::Off => return Ok(Put::Off),
    Going::On => {}
  }

  let Ok(now) = clock.now().run(&mut &*time);

  match (now.0 - due).partial_cmp(&(a_frame * 2.0)) {
    Some(Ordering::Greater) => return Ok(Put::Late),
    Some(Ordering::Less) | Some(Ordering::Equal) | None => {}
  }

  let Ok(said) = console_core_subtitle_files::showing(cues, Seconds(due));
  let Ok(room) = console_panel_user_interface::frames::device_room(&showing.film);

  match (said.as_slice(), room) {
    ([], Some(available)) => {
      let Ok(stored) = put_on_device(showing, control, picture, available, compute);

      match stored {
        DeviceOutput::Off => return Ok(Put::Off),
        DeviceOutput::Stored => return Ok(Put::Shown(Seconds(due))),
        DeviceOutput::UseCpu => {}
      }
    }
    ([], None) | ([_, ..], _) => {}
  }

  let Ok(pixels) = drawn(picture, showing.size, showing.cores);
  let Ok(going) = state(control);

  match going {
    Going::Off => return Ok(Put::Off),
    Going::On => {}
  }

  let Ok(()) = console_panel_user_interface::frames::insert(&showing.film, pixels, said);

  Ok(Put::Shown(Seconds(due)))
}

enum DeviceOutput {
  Off,
  Stored,
  UseCpu,
}

fn put_on_device(
  showing: &Showing,
  control: &Control,
  picture: &Picture,
  room: Size<u32>,
  compute: &mut Option<VideoCompute>,
) -> Result<DeviceOutput, Never> {
  let accelerator = match compute.as_ref() {
    Some(accelerator) => accelerator,
    None => return Ok(DeviceOutput::UseCpu),
  };
  let Ok(source) = picture.size();
  let Ok(size) = console_pictures::fit_within(source, room);
  let frame = match picture.export_pixels_at(
    size,
    showing.cores,
    &accelerator.device,
    &accelerator.shader,
  ) {
    Ok(frame) => frame,
    Err(fault) => {
      console_core_logging::warn!("using CPU video frames after Vulkan export failed: {fault}");
      *compute = None;
      return Ok(DeviceOutput::UseCpu);
    }
  };
  let Ok(going) = state(control);

  match going {
    Going::Off => return Ok(DeviceOutput::Off),
    Going::On => {}
  }

  let Ok(inserted) = console_panel_user_interface::frames::insert_device(
    &showing.film,
    frame.fd,
    frame.size,
    frame.stride,
  );

  Ok(match inserted {
    console_panel_user_interface::frames::DeviceInsertion::Stored => DeviceOutput::Stored,
    console_panel_user_interface::frames::DeviceInsertion::NotTargeted => DeviceOutput::UseCpu,
  })
}

enum Stop {
  FilmOver,
  TurnedOff,
  DecodeFailed(console_film_decoding::FilmError),
}

#[derive(Clone, Copy)]
struct Due {
  at: Seconds,
  early: Seconds,
  tempo: Tempo,
}

fn until_due(
  clock: &Clock,
  control: &Control,
  due: Due,
  time: &impl MonotonicClock<Instant = Instant>,
) -> Result<Going, Never> {
  let Due {
    at: due_2,
    early,
    tempo,
  } = due;
  let waited = console_core_iteration::iterate((), |()| {
    let Ok(now) = clock.now().run(&mut &*time);

    match (now.0 + early.0).partial_cmp(&due_2.0) {
      Some(Ordering::Greater) | Some(Ordering::Equal) => return Ok(Step::Halt(Going::On)),
      Some(Ordering::Less) | None => {}
    }

    let Ok(still) = wait(control, Seconds((due_2.0 - now.0) / tempo.0));

    Ok(match still {
      Going::Off => Step::Halt(Going::Off),
      Going::On => Step::Again(()),
    })
  });

  until_due_with_waited(waited)
}

fn until_due_with_waited(
  waited: core::result::Result<Going, console_core_iteration::Endless>,
) -> Result<Going, Never> {
  Ok(match waited {
    Ok(going) => going,
    Err(_endless) => Going::On,
  })
}

fn ended(control: &Control) -> Result<(), Never> {
  match control.ended.try_send(()) {
    Ok(()) | Err(TrySendError::Full(())) => console_panel_user_interface::frames::tell(
      console_panel_user_interface::frames::Notice::Rows,
    ),
    Err(TrySendError::Disconnected(())) => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use std::error::Error;

  use super::*;

  struct FixedClock(Instant);

  impl MonotonicClock for FixedClock {
    type Instant = Instant;

    fn now(&self) -> Result<Instant, Never> {
      Ok(self.0)
    }
  }

  #[test]
  fn silent_playback_uses_the_supplied_clock_at_the_requested_speed() -> Result<(), Box<dyn Error>>
  {
    let Ok(began) = SystemMonotonicClock.now();
    let later = began
      .checked_add(Duration::from_secs(2))
      .ok_or("clock overflow")?;
    let clock = Clock::Wall {
      from: Seconds(10.0),
      tempo: Tempo(1.5),
      began,
    };

    assert_eq!(clock.now().run(&mut &FixedClock(began)), Ok(Seconds(10.0)));
    assert_eq!(clock.now().run(&mut &FixedClock(later)), Ok(Seconds(13.0)));

    Ok(())
  }

  fn request(film: &str) -> Result<PlaybackRequest, Never> {
    Ok(PlaybackRequest {
      film: PathBuf::from(film),
      from: Seconds(0.0),
      speed: 1,
      captions: Captions::Off,
      sought: None,
    })
  }

  #[test]
  fn a_film_starts_when_it_is_wanted_and_stops_when_it_is_not() {
    let Ok(film) = request("/x/holiday.mp4");

    assert_eq!(next(None, None), Ok(Next::None));
    assert_eq!(next(None, Some(&film)), Ok(Next::Start));
    assert_eq!(next(Some(&film), None), Ok(Next::Stop));
    assert_eq!(next(Some(&film), Some(&film)), Ok(Next::None));
  }

  #[test]
  fn the_film_moving_on_by_itself_is_not_a_reason_to_start_it_again() {
    let Ok(playing) = request("/x/holiday.mp4");
    let later = PlaybackRequest {
      from: Seconds(42.0),
      ..playing.clone()
    };

    assert_eq!(next(Some(&playing), Some(&later)), Ok(Next::None));
  }

  #[test]
  fn a_seek_a_speed_subtitles_or_another_film_start_it_again() {
    let Ok(playing) = request("/x/holiday.mp4");

    for wanted in [
      PlaybackRequest {
        sought: Some(90),
        ..playing.clone()
      },
      PlaybackRequest {
        speed: 3,
        ..playing.clone()
      },
      PlaybackRequest {
        captions: Captions::Track(0),
        ..playing.clone()
      },
      PlaybackRequest {
        film: PathBuf::from("/x/other.mkv"),
        ..playing.clone()
      },
    ] {
      assert_eq!(
        next(Some(&playing), Some(&wanted)),
        Ok(Next::Start),
        "{wanted:?}"
      );
    }
  }

  #[test]
  fn what_a_film_says_about_itself_is_what_playing_it_needs() -> Result<(), Box<dyn Error>> {
    let Ok(at) = paths::fixture("red-then-blue.vp9.webm");
    let Ok(found) = LocalFilmFiles::run(facts(&at));
    let heard = found.ok_or("a film with pictures in it is a film")?;

    assert!((heard.rate.0 - 25.0).abs() < 0.5, "{heard:?}");
    assert!((heard.seconds.0 - 2.0).abs() < 0.1, "{heard:?}");
    assert_eq!((heard.sound, heard.words), (Sound::Audible, 0));

    let Ok(at_2) = paths::fixture("with-subtitles.av1.mkv");
    let Ok(worded) = LocalFilmFiles::run(facts(&at_2));
    let worded_2 = worded.ok_or("a film with words in it is a film")?;

    assert_eq!((worded_2.sound, worded_2.words), (Sound::Silent, 1));

    let not_a_film = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

    assert_eq!(LocalFilmFiles::run(facts(&not_a_film)), Ok(None));

    Ok(())
  }

  #[test]
  fn subtitles_come_from_the_film_first_and_then_from_a_file_beside_it()
  -> Result<(), Box<dyn Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("viewer-words"),
    )?;
    let at = folder.join("holiday.mkv");
    let Ok(inside) = paths::fixture("with-subtitles.av1.mkv");

    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::copy(
      &inside, &at,
    ))?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &folder.join("holiday.srt"),
      b"1\n00:00:00,100 --> 00:00:00,900\nBeside it\n",
    ))?;

    let opened = console_film_decoding::LocalFilmFiles::run(console_film_decoding::open(&at))?;
    let film = opened.ok_or("the copy is a film")?;
    let Ok(off) = cues(&at, &film, Captions::Off);
    let Ok(inside_2) = cues(&at, &film, Captions::Track(0));
    let Ok(beside) = cues(&at, &film, Captions::Track(1));
    let Ok(past_the_end) = cues(&at, &film, Captions::Track(2));
    let Ok(said_inside) = console_core_subtitle_files::showing(&inside_2, Seconds(0.6));
    let Ok(said_beside) = console_core_subtitle_files::showing(&beside, Seconds(0.6));

    assert!(off.is_empty());
    assert_eq!(said_inside, vec![String::from("Red, at first")]);
    assert_eq!(said_beside, vec![String::from("Beside it")]);
    assert!(past_the_end.is_empty());

    Ok(())
  }

  #[test]
  fn a_film_plays_through_its_frames_onto_the_card_and_says_when_it_is_over()
  -> Result<(), Box<dyn Error>> {
    let Ok(at) = paths::fixture("with-subtitles.av1.mkv");
    let Ok(facts) = LocalFilmFiles::run(facts(&at));
    let facts_2 = facts.ok_or("the film it was handed is no film")?;

    assert_eq!(
      facts_2.sound,
      Sound::Silent,
      "this test must not make a noise on the machine running it"
    );

    let room = Size {
      width: 32,
      height: 32,
    };
    let _looking = console_panel_user_interface::frames::current(&at, room);
    let Ok(sound) = LocalPlayback::run(Sounding::new(|_progress| Ok(())));
    let asked = PlaybackRequest {
      film: at.clone(),
      from: Seconds(0.0),
      speed: 1,
      captions: Captions::Track(0),
      sought: None,
    };
    let Ok(cores) = Cores::one();
    let Ok(film) = LocalVideoPlayback::run(Film::start(asked, &facts_2, room, sound, cores));
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(20));
    let mut observations: (Vec<Vec<u8>>, Vec<Vec<String>>) = (Vec::new(), Vec::new());

    let Ok(over) = console_waiting::clock::LiveClock::run(console_waiting::until_handed(
      patience,
      &mut observations,
      |(seen, heard)| {
        let Ok(current) = console_panel_user_interface::frames::current(&at, room);

        match current {
          Some(frame) => match (!seen.contains(&frame.bytes)).then_some(frame) {
            Some(new_frame) => {
              assert_eq!(
                (new_frame.width, new_frame.height),
                (32, 21),
                "a frame is the film's shape inside the room"
              );

              seen.push(new_frame.bytes);
            }
            None => {}
          },
          None => {}
        }

        let Ok(said) = console_panel_user_interface::frames::said(&at);

        heard.extend((!heard.contains(&said)).then_some(said));

        let Ok(ended) = film.ended();

        Ok(match ended {
          Ended::Yes => console_waiting::Ready::Yes,
          Ended::No => console_waiting::Ready::NotYet,
        })
      },
    ));
    let Ok(Seconds(heard_at)) = SystemMonotonicClock::run(film.at());

    drop(film);

    let (seen, heard) = observations;

    assert_eq!(
      over,
      console_waiting::Outcome::Happened,
      "a two second film never ended"
    );
    assert!(
      seen.len() >= 2,
      "the picture on the card never moved on: {} different frames reached it",
      seen.len()
    );
    assert!(
      ["Red, at first", "then blue"]
        .into_iter()
        .all(|caption| heard.contains(&vec![String::from(caption)])),
      "the subtitles were not said over the film: {heard:?}"
    );
    assert!(heard_at > 0.5, "the film's clock stood still at {heard_at}");

    Ok(())
  }
}
