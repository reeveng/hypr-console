//! A film, played: its sound through the speaker and its pictures onto the card.
//!
//! Inspection, sound and pictures share one opened movie and its sample tables.
//! Each decoder has its own cursor. The sound is `console_music_playback`'s
//! `Sounding`, which is already the one place on this device that turns a file
//! into something heard, and it already knows how far through the file the
//! speaker has got. So the sound is the clock: each picture comes out of
//! `console_media_film_decoding` knowing which moment of the film it is, and is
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

mod progress;

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;
use progress::{Playback, Progress};
use std::cell::Cell;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{
  Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};

use console_operating_system_workers::{Cores, Effect, HostWorkers, Worker, Workers};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_u64};
use console_core_subtitle_files::{Cue, Seconds, Written};
use console_core_time::MonotonicClock;
#[cfg(test)]
use console_media_film_decoding::LocalFilmFiles;
use console_media_film_decoding::{FilmFiles, FramesPerSecond, Picture};
use console_music_playback::sounding::{LocalPlayback, PositionReader, Sounding, Tempo, Wanted};
use console_operating_system::program_runtime::compute::Vulkan;
use console_panel_user_interface::ui::shapes::Pixels;
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub use console_media_film_decoding::Sound;

use crate::paths::{self, Name, Status};
use crate::playing::{self, Captions};

#[derive(Clone)]
pub struct Facts {
  opened: Arc<console_media_film_decoding::Film>,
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
  let opened = console_media_film_decoding::open(film).run(files);

  let movie = match opened {
    Ok(Some(movie)) => movie,
    Ok(None) => return Ok(None),
    Err(fault) => {
      console_core_logging::warn!("{fault}");

      return Ok(None);
    }
  };

  let Ok(facts) = movie.facts();

  Ok(facts.map(|facts_3| {
    let Ok(words) = fitted::<_, u32>(facts_3.subtitles.len());

    Facts {
      opened: Arc::new(movie),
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
  film: &console_media_film_decoding::Film,
  captions: Captions,
) -> Result<Vec<Cue>, Never> {
  let Ok(track) = captions.track();

  let track_3 = match track {
    Some(track_2) => track_2,
    None => return Ok(Vec::new()),
  };

  let Ok(facts) = film.facts();
  let inside = facts.map_or_else(Vec::new, |details| details.subtitles);
  let Ok(wanted) = index(track_3);

  match inside.get(wanted) {
    Some(subtitles) => embedded_cues(film, subtitles),
    None => {
      let Ok(count) = fitted::<_, u32>(inside.len());
      sidecar_cues(at, track_3.within_limits_subtract(count))
    }
  }
}

fn embedded_cues(
  film: &console_media_film_decoding::Film,
  subtitles: &console_media_film_decoding::Subtitles,
) -> Result<Vec<Cue>, Never> {
  let read = console_media_film_decoding::Film::cues(subtitles);
  Ok(match console_media_film_decoding::run_shared(read, film) {
    Ok(cues) => cues,
    Err(fault) => {
      console_core_logging::warn!("{fault}");
      Vec::new()
    }
  })
}

fn sidecar_cues(at: &Path, track: u32) -> Result<Vec<Cue>, Never> {
  let Ok(beyond) = index(track);
  let Ok(beside) = sidecars(at);

  let file = match beside.get(beyond) {
    Some(file) => file,
    None => return Ok(Vec::new()),
  };

  read_sidecar(file)
}

fn read_sidecar(file: &Path) -> Result<Vec<Cue>, Never> {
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
  let bytes = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(file),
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
struct Clock {
  audio: Option<PositionReader>,
  from: Seconds,
  tempo: Tempo,
  began: Instant,
}

impl Clock {
  #[must_use = "this effect does nothing until it is run"]
  fn now<'clock, Dependency: MonotonicClock<Instant = Instant>>(
    &self,
  ) -> impl Effect<Seconds, Never, &'clock Dependency> {
    move |clock: &mut &'clock Dependency| self.now_with(*clock)
  }

  fn now_with(&self, clock: &impl MonotonicClock<Instant = Instant>) -> Result<Seconds, Never> {
    // A missing decoder or a soundtrack shorter than the picture track
    // cannot leave the frame worker waiting on a frozen playback position.
    match &self.audio {
      Some(position) => {
        let Ok(heard) = position.position();
        match heard {
          Some(seconds) => return Ok(Seconds(seconds)),
          None => {}
        }
      }
      None => {}
    }
    let Ok(at) = clock.now();
    let since = at.time_since_or_zero(self.began);
    Ok(Seconds(self.from.0 + since.as_secs_f64() * self.tempo.0))
  }
}

pub struct Film {
  pub asked: PlaybackRequest,
  clock: Clock,
  playback: PlaybackWorker,
}

#[derive(Default)]
enum PlaybackWorker {
  Running {
    cancel: SyncSender<()>,
    completed: Receiver<()>,
    ended_seen: Cell<Ended>,
    worker: Worker,
    sound: Sounding,
  },
  Failed(Sounding),
  #[default]
  Stopped,
}

#[derive(Clone, Copy)]
pub struct LocalVideoPlayback(Cores);

impl LocalVideoPlayback {
  pub fn run<Value, Error>(
    cores: Cores,
    effect: impl Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    effect.provide(Self(cores)).run(&mut ())
  }
}

impl Workers for LocalVideoPlayback {
  type StartError = std::io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    self.0.parallelism()
  }

  fn scoped_threads(&self) -> Result<console_operating_system_workers::ScopedThreads, Never> {
    self.0.scoped_threads()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> std::io::Result<Worker> {
    self.0.start(name, work)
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
  ) -> impl Effect<Film, Never, Dependency> {
    move |services: &mut Dependency| Self::start_with(asked, facts, room, sound, services)
  }

  fn start_with(
    asked: PlaybackRequest,
    facts: &Facts,
    room: Size<u32>,
    sound: Sounding,
    services: &(impl Workers + MonotonicClock<Instant = Instant> + Clone + Send + 'static),
  ) -> Result<Film, Never> {
    // The decoder keeps its workers while the caller presents the last frame.
    // Reuse the parser's slot for scaling and colour conversion.
    let Ok(cores) = Cores::one();
    let Ok((_, speed)) = playing::speed(asked.speed);
    let tempo = Tempo(speed);
    let audio = match facts.sound {
      Sound::Audible => {
        let Ok(()) = LocalPlayback::run(sound.play_soundtrack(
          &asked.film,
          facts.opened.clone(),
          asked.from.0,
          tempo,
        ));
        let Ok(position) = sound.position_reader();

        Some(position)
      }
      Sound::Silent => {
        let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));

        None
      }
    };
    let Ok(began) = services.now();
    let clock = Clock {
      audio,
      from: asked.from,
      tempo,
      began,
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
    let movie = Arc::clone(&facts.opened);
    let started = services.start("video frames".to_string(), move || {
      let Ok(()) = play(&showing, &movie, &picture_clock, &control, &time);
    });

    let playback = match started {
      Ok(worker) => PlaybackWorker::Running {
        cancel,
        completed,
        ended_seen: Cell::new(Ended::No),
        worker,
        sound,
      },
      Err(fault) => {
        console_core_logging::warn!("could not start the video worker: {fault}");
        let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));

        PlaybackWorker::Failed(sound)
      }
    };

    Ok(Film {
      asked,
      clock,
      playback,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn at<'clock, Dependency: MonotonicClock<Instant = Instant>>(
    &self,
  ) -> impl Effect<Seconds, Never, &'clock Dependency> {
    self.clock.now()
  }

  pub fn ended(&self) -> Result<Ended, Never> {
    let (completed, ended_seen) = match &self.playback {
      PlaybackWorker::Running {
        completed,
        ended_seen,
        ..
      } => (completed, ended_seen),
      PlaybackWorker::Stopped | PlaybackWorker::Failed(_) => return Ok(Ended::Yes),
    };

    match completed.try_recv() {
      Ok(()) | Err(TryRecvError::Disconnected) => ended_seen.set(Ended::Yes),
      Err(TryRecvError::Empty) => return Ok(ended_seen.get()),
    }

    Ok(Ended::Yes)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn stop<Dependency: Workers>(mut self) -> impl Effect<Option<Sounding>, Never, Dependency> {
    move |workers: &mut Dependency| self.stop_worker(workers)
  }

  fn stop_worker(&mut self, workers: &impl Workers) -> Result<Option<Sounding>, Never> {
    let (cancel, worker, sound) = match std::mem::take(&mut self.playback) {
      PlaybackWorker::Running {
        cancel,
        worker,
        sound,
        ..
      } => (cancel, worker, sound),
      PlaybackWorker::Failed(sound) => return Ok(Some(sound)),
      PlaybackWorker::Stopped => return Ok(None),
    };
    drop(cancel);
    let Ok(()) = LocalPlayback::run(sound.wanting(Wanted::Stopped));

    match workers.join(worker) {
      Ok(()) => {}
      Err(_panicked) => console_core_logging::warn!("the video worker stopped before closing"),
    }

    Ok(Some(sound))
  }
}

impl Drop for Film {
  fn drop(&mut self) {
    let Ok(_sound) = self.stop_worker(&HostWorkers::default());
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
  let Ok(made) = console_media_pictures::fit_within(shown, room);
  let Ok(drawn) = picture.color_pixels_at(made, cores);

  drawn.into_strided()
}

struct VideoCompute {
  device: Vulkan,
  shader: PathBuf,
}

impl VideoCompute {
  fn configured() -> Result<Option<Self>, Never> {
    let Ok(configured) = LocalPlaces::run(console_device_locations::video_compute());
    Ok(configured.map(|paths| {
      let Ok(device) = Vulkan::new(paths.worker);
      Self {
        device,
        shader: paths.shader,
      }
    }))
  }
}

fn play(
  showing: &Showing,
  film: &console_media_film_decoding::Film,
  clock: &Clock,
  control: &Control,
  services: &(impl Workers + MonotonicClock<Instant = Instant>),
) -> Result<(), Never> {
  let Ok(going) = state(control);

  match going {
    Going::Off => return Ok(()),
    Going::On => {}
  }

  let Ok(cues) = cues(&showing.film, film, showing.captions);
  let pictures = film.pictures(showing.from, services);

  let mut frames = match pictures {
    Ok(Some(pictures_2)) => pictures_2,
    Ok(None) => return ended(control),
    Err(fault) => {
      console_core_logging::warn!("starting video playback: {fault}");

      return ended(control);
    }
  };

  let Ok(compute) = VideoCompute::configured();
  let Ok(initial) = Playback::initialize(&(), None);
  let mut presenter = Presenter {
    showing,
    clock,
    control,
    time: services,
    cues,
    compute,
    progress: initial.state,
  };
  let played =
    console_core_iteration::iterate((&mut presenter, &mut frames), |(player, source)| {
      let Ok(step) = player.advance(source);
      Ok(match step {
        Step::Halt(stop) => Step::Halt(stop),
        Step::Again(()) => Step::Again((player, source)),
      })
    });
  let Ok(()) = console_media_film_decoding::run_shared(frames.close(), services);

  presenter.finish(played)
}

struct Presenter<'a, T> {
  showing: &'a Showing,
  clock: &'a Clock,
  control: &'a Control,
  time: &'a T,
  cues: Vec<Cue>,
  compute: Option<VideoCompute>,
  progress: Progress,
}

impl<T: MonotonicClock<Instant = Instant>> Presenter<'_, T> {
  fn advance(
    &mut self,
    source: &mut console_media_film_decoding::Pictures<'_>,
  ) -> Result<Step<(), Stop>, Never> {
    let Ok(going) = state(self.control);

    match going {
      Going::Off => return Ok(Step::Halt(Stop::TurnedOff)),
      Going::On => {}
    }

    let next =
      console_media_film_decoding::Effect::run(console_media_film_decoding::Pictures::next_picture(), source);

    match next {
      Ok(Some(picture)) => self.present(&picture),
      Ok(None) => Ok(Step::Halt(Stop::FilmOver)),
      Err(fault) => Ok(Step::Halt(Stop::DecodeFailed(fault))),
    }
  }

  fn present(&mut self, picture: &Picture) -> Result<Step<(), Stop>, Never> {
    let Ok(result) = self.put(picture);
    let frame = match result {
      Put::Off => return Ok(Step::Halt(Stop::TurnedOff)),
      Put::Late => progress::Frame::Late,
      Put::Shown(due) => {
        let Ok(second) = toward_zero_u64(due.0);
        progress::Frame::Shown(second)
      }
    };
    let Ok(notice) = Playback::apply_to(&mut self.progress, frame);

    match notice {
      Some(progress::Notice::Rows) => {
        let Ok(()) = console_panel_user_interface::frames::tell(
          console_panel_user_interface::frames::Notice::Rows,
        );
      }
      None => {}
    }

    Ok(Step::Again(()))
  }

  fn finish(&self, played: Result<Stop, console_core_iteration::Endless>) -> Result<(), Never> {
    let terminal = match played {
      Ok(stop) => stop,
      Err(fault) => {
        console_core_logging::warn!("video playback stopped unexpectedly: {fault}");

        return ended(self.control);
      }
    };

    let Ok(()) = shown_terminal(self.progress.skipped, &terminal);

    shown_with_terminal(self.control, terminal)
  }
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

impl<T: MonotonicClock<Instant = Instant>> Presenter<'_, T> {
  fn put(&mut self, picture: &Picture) -> Result<Put, Never> {
    let a_frame = 1.0 / self.showing.rate.0;
    let Ok(due) = picture.at();
    let Ok(still) = until_due(
      self.clock,
      self.control,
      Due {
        at: Seconds(due),
        early: Seconds(a_frame / 2.0),
        tempo: self.showing.tempo,
      },
      self.time,
    );

    match still {
      Going::Off => return Ok(Put::Off),
      Going::On => {}
    }

    let Ok(still_2) = state(self.control);

    match still_2 {
      Going::Off => return Ok(Put::Off),
      Going::On => {}
    }

    self.due_frame(picture, Seconds(due), Seconds(a_frame))
  }

  fn due_frame(
    &mut self,
    picture: &Picture,
    due: Seconds,
    duration: Seconds,
  ) -> Result<Put, Never> {
    let Ok(now) = self.clock.now().run(&mut self.time);

    match (now.0 - due.0).partial_cmp(&(duration.0 * 2.0)) {
      Some(Ordering::Greater) => return Ok(Put::Late),
      Some(Ordering::Less) | Some(Ordering::Equal) | None => {}
    }

    self.display(picture, due)
  }

  fn display(&mut self, picture: &Picture, due: Seconds) -> Result<Put, Never> {
    let Ok(said) = console_core_subtitle_files::showing(&self.cues, due);
    let Ok(room) = console_panel_user_interface::frames::device_room(&self.showing.film);

    match (said.as_slice(), room) {
      ([], Some(available)) => {
        let Ok(stored) = put_on_device(
          self.showing,
          self.control,
          picture,
          available,
          &mut self.compute,
        );

        match stored {
          DeviceOutput::Off => return Ok(Put::Off),
          DeviceOutput::Stored => return Ok(Put::Shown(due)),
          DeviceOutput::UseCpu => {}
        }
      }
      ([], None) | ([_, ..], _) => {}
    }

    self.cpu_frame(picture, due, said)
  }

  fn cpu_frame(&self, picture: &Picture, due: Seconds, said: Vec<String>) -> Result<Put, Never> {
    let Ok(pixels) = drawn(picture, self.showing.size, self.showing.cores);
    let Ok(going) = state(self.control);

    match going {
      Going::Off => return Ok(Put::Off),
      Going::On => {}
    }

    let Ok(()) = console_panel_user_interface::frames::insert(&self.showing.film, pixels, said);

    Ok(Put::Shown(due))
  }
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
  let Ok(result) = export_frame(showing, control, picture, room, accelerator);

  match result {
    Some(outcome) => Ok(outcome),
    None => {
      *compute = None;
      Ok(DeviceOutput::UseCpu)
    }
  }
}

fn export_frame(
  showing: &Showing,
  control: &Control,
  picture: &Picture,
  room: Size<u32>,
  accelerator: &VideoCompute,
) -> Result<Option<DeviceOutput>, Never> {
  let Ok(source) = picture.size();
  let Ok(size) = console_media_pictures::fit_within(source, room);
  let frame = match picture.export_pixels_at(
    size,
    showing.cores,
    &accelerator.device,
    &accelerator.shader,
  ) {
    Ok(frame) => frame,
    Err(fault) => {
      console_core_logging::warn!("using CPU video frames after Vulkan export failed: {fault}");
      return Ok(None);
    }
  };
  let Ok(going) = state(control);

  match going {
    Going::Off => return Ok(Some(DeviceOutput::Off)),
    Going::On => {}
  }

  let Ok(inserted) = console_panel_user_interface::frames::insert_device(
    &showing.film,
    frame.fd,
    frame.size,
    frame.stride,
  );

  let Ok(outcome) = device_output(inserted);
  Ok(Some(outcome))
}

fn device_output(
  inserted: console_panel_user_interface::frames::DeviceInsertion,
) -> Result<DeviceOutput, Never> {
  Ok(match inserted {
    console_panel_user_interface::frames::DeviceInsertion::Stored => DeviceOutput::Stored,
    console_panel_user_interface::frames::DeviceInsertion::NotTargeted => DeviceOutput::UseCpu,
  })
}

enum Stop {
  FilmOver,
  TurnedOff,
  DecodeFailed(console_media_film_decoding::FilmError),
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
    let clock = Clock {
      audio: None,
      from: Seconds(10.0),
      tempo: Tempo(1.5),
      began,
    };

    assert_eq!(clock.now().run(&mut &FixedClock(began)), Ok(Seconds(10.0)));
    assert_eq!(clock.now().run(&mut &FixedClock(later)), Ok(Seconds(13.0)));

    let Ok(sound) = LocalPlayback::run(Sounding::new(|_progress| Ok(())));
    let Ok(position) = sound.position_reader();
    let movie = Clock {
      audio: Some(position),
      ..clock
    };
    drop(sound);
    assert_eq!(movie.now().run(&mut &FixedClock(later)), Ok(Seconds(13.0)));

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

    assert!((heard.rate.0 - 25.0).abs() < 0.5, "{:?}", heard.rate);
    assert!((heard.seconds.0 - 2.0).abs() < 0.1, "{:?}", heard.seconds);
    assert_eq!((heard.sound, heard.words), (Sound::Audible, 0));

    let Ok(at_2) = paths::fixture("with-subtitles.av1.mkv");
    let Ok(worded) = LocalFilmFiles::run(facts(&at_2));
    let worded_2 = worded.ok_or("a film with words in it is a film")?;

    assert_eq!((worded_2.sound, worded_2.words), (Sound::Silent, 1));

    let not_a_film = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

    assert!(matches!(LocalFilmFiles::run(facts(&not_a_film)), Ok(None)));

    Ok(())
  }

  #[test]
  fn inspection_audio_and_picture_reads_survive_removal_of_the_original_name()
  -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-session"),
    )?;
    let at = folder.join("movie.webm");
    let Ok(fixture) = paths::fixture("red-then-blue.vp9.webm");
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::copy(&fixture, &at))?;
    let Ok(details) = LocalFilmFiles::run(facts(&at));
    let movie = details.ok_or("no film")?.opened;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_file(&at))?;

    let Ok(cores) = Cores::one();
    let mut audio = console_music_playback::decoding::soundtrack(movie.clone(), 0.0.into())?;
    let first = console_media_film_decoding::run_shared(
      console_media_film_decoding::Film::first_picture(&cores),
      movie.as_ref(),
    )?;
    assert!(first.is_some());
    let mut sought = console_music_playback::decoding::soundtrack(movie, 1.0.into())?;
    check_audio(&mut audio)?;
    check_audio(&mut sought)?;
    check_audio(&mut audio)
  }

  fn check_audio(
    decoder: &mut console_music_playback::decoding::Decoding,
  ) -> Result<(), Box<dyn Error>> {
    let Ok(block) = console_music_playback::decoding::Decoding::decoded().run(decoder);
    let block = block.ok_or("no soundtrack samples")?;
    assert_eq!(block.format.rate, 48_000);
    assert!(!block.samples.is_empty());
    Ok(())
  }

  #[test]
  fn the_indexed_movie_and_streaming_reader_decode_the_same_aac_samples()
  -> Result<(), Box<dyn Error>> {
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
      .parent()
      .ok_or("missing crate parent")?
      .join("console-core-audio-decoding-base-media-container/tests/fixtures/av.mp4");
    let opened = LocalFilmFiles::run(console_media_film_decoding::open(&at))?;
    let movie = Arc::new(opened.ok_or("missing movie")?);
    let mut indexed = console_music_playback::decoding::soundtrack(movie, 0.0.into())?;
    let mut stream = LocalFiles::run(console_music_playback::decoding::opened(&at, 0.0.into()))?;
    for _ in 0..3 {
      let Ok(packet) = console_music_playback::decoding::Decoding::decoded().run(&mut indexed);
      let Ok(reference) = console_music_playback::decoding::Decoding::decoded().run(&mut stream);
      assert!(packet.is_some());
      assert_eq!(packet, reference);
    }
    Ok(())
  }

  #[test]
  fn subtitles_come_from_the_film_first_and_then_from_a_file_beside_it()
  -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-words"),
    )?;
    let at = folder.join("holiday.mkv");
    let Ok(inside) = paths::fixture("with-subtitles.av1.mkv");

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::copy(
      &inside, &at,
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &folder.join("holiday.srt"),
      b"1\n00:00:00,100 --> 00:00:00,900\nBeside it\n",
    ))?;

    let opened = console_media_film_decoding::LocalFilmFiles::run(console_media_film_decoding::open(&at))?;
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

  fn observe_frame(at: &Path, room: Size<u32>, seen: &mut Vec<Vec<u8>>) -> Result<(), Never> {
    let Ok(current) = console_panel_user_interface::frames::current(at, room);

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
    let Ok(film) = LocalVideoPlayback::run(cores, Film::start(asked, &facts_2, room, sound));
    let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(20));
    let mut observations: (Vec<Vec<u8>>, Vec<Vec<String>>) = (Vec::new(), Vec::new());

    let Ok(over) = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_handed(
      patience,
      &mut observations,
      |(seen, heard)| {
        let Ok(()) = observe_frame(&at, room, seen);
        let Ok(said) = console_panel_user_interface::frames::said(&at);

        heard.extend((!heard.contains(&said)).then_some(said));

        let Ok(ended) = film.ended();

        Ok(match ended {
          Ended::Yes => console_operating_system_waiting::Ready::Yes,
          Ended::No => console_operating_system_waiting::Ready::NotYet,
        })
      },
    ));
    let Ok(Seconds(heard_at)) = SystemMonotonicClock::run(film.at());

    drop(film);

    let (seen, heard) = observations;

    assert_eq!(
      over,
      console_operating_system_waiting::Outcome::Happened,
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
