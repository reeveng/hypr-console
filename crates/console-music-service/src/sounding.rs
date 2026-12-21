//! Sound, as a pipe with this program at the head of it.
//!
//! [`decoding`] reads one song out as plain samples and the audio stream plays
//! them. Between them is a loop in a thread of its own, and that loop is
//! every control this player has: pausing ends the pipe, position is how much
//! has been written, and stopping is a pipe that closes. None of the three is a
//! question asked of someone else's program, which is what made every one of
//! kew's answers a thing to be waited for rather than read.
//!
//! **A pause that keeps the pipe keeps the machine awake.** Not writing was
//! the cheaper pause and it left the playback stream open, which
//! is a sink PipeWire will not suspend: the graph goes on running, the codec
//! stays powered, and a handheld with the music paused draws what a handheld
//! playing music draws. So a pause ends the sink, lets the song go, and keeps
//! the one thing that cannot be worked out again, which is where in the song
//! it got to. Starting again is a seek, which this file has to do anyway.
//!
//! **A song also keeps the machine from sleeping**, which is the other sense of
//! the word and a different mechanism entirely. The desktop suspends itself ten
//! minutes after the screen goes dark, and somebody who put the device down
//! with a track running asked for the dark and not for the silence. So playing
//! takes a logind `sleep` lock and pausing or stopping lets it go, held from
//! here because this is the one place that knows which of the three the player
//! is in. It is deliberately not an `idle` lock: hypridle reads those once for
//! the whole of its config, so an idle lock would hold the panel lit as well,
//! and the panel is what a handheld actually spends its battery on.
//! `console-awake` is the rest of that argument.
//!
//! What is kept is what was heard rather than what was written. The samples in
//! the pipe and in the playback buffer go with the stream, so folding the raw
//! count into the offset would step over [`AHEAD`] of music every time someone
//! pressed pause. Taking it off costs at worst a third of a second heard twice,
//! which is the direction to be wrong in.
//!
//! A seek is a run begun again: the song opened and its container asked for
//! the second, and a sink started for it. Opening a file costs little now that
//! no program is started to read it, so a run is one shape however it began
//! rather than a running decoder told to go somewhere else.
//!
//! What position is, exactly. Frames are counted as they are written, a frame
//! being one sample for each channel, at the rate the song was made at. What
//! has been written is not what has been heard: the pipe and the audio service
//! each buffer samples, so the count runs ahead
//! of the speaker by an amount that is bounded rather than known. [`AHEAD`] is
//! that amount, named once and taken off, and the answer is held at the offset
//! the run began from rather than allowed to walk back behind it in the first
//! moments, when the pipe is not yet full and the count is honest. A player
//! that reported the count raw would draw a scrub bar a third of a second ahead
//! of the music for the whole song, which is visible on a bar the width of a
//! handheld; one that took it off with nothing yet in the pipe would step back
//! a third of a second at every pause, every seek and every song. Paused there
//! is no pipe to be ahead of at all, so what is reported is the offset itself.
//!
//! **A tempo is the file's time and not the speaker's.** A film at twice its
//! speed is [`stretching`] between the decoder and the pipe, so what is
//! written is ordinary samples at an ordinary rate and a second of them is two
//! seconds of the film. The position multiplies what was heard by the tempo
//! and nothing else changes, which is why the music player, which never asks
//! for one, reads the same numbers it always read.
//!
//! **A song can be loaded without being played.** [`Sounding::ready`] is
//! [`Sounding::play`] with the wanting the other way round and no one woken:
//! the thread is left waiting, the offset is held, and the next press is a
//! resume rather than a start. That is what the player comes up holding when
//! the last song it played is remembered, because a device switched on in
//! someone's bag must not begin making a noise on its own.
//!
//! **What a press costs is written down here rather than worked out later.** The
//! stretch someone feels is between asking for a song and hearing one, and it
//! is spent in three places this thread can see: opening the song, starting
//! the sink, and the first samples decoded out of one and taken by the other.
//! So the stopwatch is [`one`]'s own and it ends at the first write, not at the
//! end of the song, and a run that never reaches a first write -- a song that
//! would not open, a press overtaken by the next one --
//! writes nothing, because no one waited for a sound that never came.
//!
//! Losing the output checkpoints the same position as a pause and releases
//! the sleep inhibitor. Each retry belongs to the original playback turn.
//! A new track, pause, seek or shutdown wakes the worker out of backoff.
//!
//! The thread decides nothing about music. It is told a song and an offset, and
//! it carries samples until someone says otherwise or the song ends. When a
//! song ends it says so and stops there, and each whole second it carries it
//! says that too, because the clock under a song is the one thing nobody else
//! can see moving: what plays next is the playlist's business, the playlist belongs to the main thread, and a thread that reached
//! across to it would be the shape of fault kew had -- one list walked by
//! whoever got there first.

#[doc = "Uses no services."]
mod output;

use crate::Seconds;
use crate::decoding::{self, Block, Decoding, Format};
use crate::loudness::{self, AlbumGain, Analysis, LocalLoudness};
use crate::stretching::Stretching;
pub use console_audio_streams::PlaybackApp;
use console_audio_streams::{
  LocalAudio, Media, Pcm, PlaybackStream, Sample, play_stream, run_shared,
};
use console_awake::{Effect, InhibitReason, InhibitResult, Inhibitor, LocalInhibitor, Staying};
use console_core_iteration::{Endless, Step};
use console_core_never::Never;
use console_core_number_conversion::{Float, index};
use console_core_time::Duration;
use console_response_times::{LocalTiming, Wait, Waiting};
use console_waiting::clock::{Clock, LiveClock};
use output::{Observation, Output, Work};
use std::cmp::Ordering;
use std::io::{self, ErrorKind};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use console_concurrency::{HostWorkers, Worker, Workers};

const LATENCY: Duration = Duration::from_millis(50);

const AHEAD: Seconds = Seconds(0.383);

const PIPE_WAIT: Duration = Duration::from_millis(100);

const STALLED: Duration = Duration::from_secs(3);

const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

const UNTOLD: u32 = 48_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wanted {
  Playing,
  Paused,
  #[default]
  Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ready {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Payload {
  On,
  Hold,
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
  Ended,
  ASecondPlayed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Crossed {
  ASecond,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reached {
  End,
  Requested,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "tempo is a dimensionless playback rate ratio"
  )
)]
pub struct Tempo(pub f64);

impl Default for Tempo {
  fn default() -> Tempo {
    Tempo(1.0)
  }
}

#[derive(Debug, Clone, Copy, Default)]
enum TrackGain {
  #[default]
  Pending,
  Live,
  Fixed(f64),
}

#[derive(Debug, Clone, Default)]
struct Task {
  song: Option<PathBuf>,
  from: Seconds,
  tempo: Tempo,
  gain: TrackGain,
  turn: u64,
}

#[doc = "Lock rank 1."]
#[derive(Debug)]
struct State {
  job: Task,
  wanted: Wanted,
  output: Output,
  rate: u32,
  written: u64,
  lifetime: Lifetime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifetime {
  Running,
  Closing,
  Closed,
}

impl Default for State {
  fn default() -> State {
    State {
      job: Task::default(),
      wanted: Wanted::default(),
      output: Output::Available,
      rate: UNTOLD,
      written: 0,
      lifetime: Lifetime::Running,
    }
  }
}

#[doc = "Lock rank 2."]
struct SleepInhibitor {
  active: Option<Staying>,
}

struct Playback {
  awake: Mutex<SleepInhibitor>,
  state: Mutex<State>,
  woken: Condvar,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Sounding owns the worker and closes its rendezvous before joining; both endpoints need to observe playback position and requests until shutdown"
  )
)]
pub struct Sounding {
  telling: Arc<Playback>,
  worker: Option<Worker>,
}

pub struct LocalPlayback;

impl LocalPlayback {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl Workers for LocalPlayback {
  type StartError = io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    HostWorkers.parallelism()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
    HostWorkers.start(name, work)
  }
}

impl Inhibitor for LocalPlayback {
  fn start(
    &mut self,
    command: &mut std::process::Command,
  ) -> io::Result<console_operating_system_process_supervision_local::BoundToParent> {
    LocalInhibitor.start(command)
  }
}

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the video clock reads a weak view of playback and cannot keep its Sounding owner or worker alive"
  )
)]
pub struct PositionReader {
  playback: Weak<Playback>,
}

impl PositionReader {
  pub fn position(&self) -> Result<Option<f64>, Never> {
    let playback = match self.playback.upgrade() {
      Some(playback) => playback,
      None => return Ok(None),
    };
    let Ok(state) = lock(&playback.state);

    match state.lifetime {
      Lifetime::Running => {
        let Ok(Seconds(position)) = position_of(&state);

        Ok(Some(position))
      }
      Lifetime::Closing | Lifetime::Closed => Ok(None),
    }
  }
}

impl Sounding {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: Workers, TellProgress>(
    telling_progress: TellProgress,
  ) -> impl Effect<Sounding, Never, Dependency>
  where
    TellProgress: Fn(Progress) -> Result<(), Never> + Send + 'static,
  {
    Self::for_app(PlaybackApp::Music, telling_progress)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn for_app<Dependency: Workers, TellProgress>(
    app: PlaybackApp,
    telling_progress: TellProgress,
  ) -> impl Effect<Sounding, Never, Dependency>
  where
    TellProgress: Fn(Progress) -> Result<(), Never> + Send + 'static,
  {
    move |workers: &mut Dependency| Self::start(app, telling_progress, workers)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "only the Sounding owner and its joined worker hold the two endpoints of this private rendezvous"
    )
  )]
  fn start<TellProgress>(
    app: PlaybackApp,
    telling_progress: TellProgress,
    workers: &impl Workers,
  ) -> Result<Sounding, Never>
  where
    TellProgress: Fn(Progress) -> Result<(), Never> + Send + 'static,
  {
    let telling = Arc::new(Playback {
      state: Mutex::new(State::default()),
      woken: Condvar::new(),
      awake: Mutex::new(SleepInhibitor { active: None }),
    });
    let carrying = Arc::clone(&telling);

    let worker = workers.start("music samples".to_string(), move || {
      let Ok(()) = pumping(&carrying, app, &telling_progress);

      drop(telling_progress);

      let Ok(mut state) = lock(&carrying.state);

      state.lifetime = Lifetime::Closed;
      carrying.woken.notify_all();
    });
    let worker_2 = match worker {
      Ok(worker_3) => Some(worker_3),
      Err(fault) => {
        console_core_logging::warn!("could not start the audio worker: {fault}");

        let Ok(mut state) = lock(&telling.state);

        state.lifetime = Lifetime::Closed;

        None
      }
    };

    Ok(Sounding {
      telling,
      worker: worker_2,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn play<Dependency: Inhibitor, Position>(
    &self,
    song: &Path,
    from: Position,
  ) -> impl Effect<(), Never, Dependency>
  where
    Seconds: From<Position>,
  {
    self.play_at(song, from, Tempo::default())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn play_at<Dependency: Inhibitor, Position>(
    &self,
    song: &Path,
    from: Position,
    tempo: Tempo,
  ) -> impl Effect<(), Never, Dependency>
  where
    Seconds: From<Position>,
  {
    move |inhibitor: &mut Dependency| {
      let Ok(()) = self.taking(
        song,
        Seconds::from(from),
        tempo,
        Wanted::Playing,
        None,
        inhibitor,
      );

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn ready<Dependency: Inhibitor, Position>(
    &self,
    song: &Path,
    from: Position,
  ) -> impl Effect<(), Never, Dependency>
  where
    Seconds: From<Position>,
  {
    self.ready_with_gain(song, Seconds::from(from), None)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn play_album_track<Dependency: Inhibitor>(
    &self,
    song: &Path,
    from: Seconds,
    gain: Option<AlbumGain>,
  ) -> impl Effect<(), Never, Dependency> {
    move |inhibitor: &mut Dependency| {
      let Ok(()) = self.taking(
        song,
        from,
        Tempo::default(),
        Wanted::Playing,
        gain,
        inhibitor,
      );
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn ready_with_gain<Dependency: Inhibitor>(
    &self,
    song: &Path,
    at: Seconds,
    gain: Option<AlbumGain>,
  ) -> impl Effect<(), Never, Dependency> {
    move |inhibitor: &mut Dependency| {
      self.taking(song, at, Tempo::default(), Wanted::Paused, gain, inhibitor)
    }
  }

  fn taking(
    &self,
    song: &Path,
    from: Seconds,
    tempo: Tempo,
    wanted: Wanted,
    album_gain: Option<AlbumGain>,
    inhibitor: &mut impl Inhibitor,
  ) -> Result<(), Never> {
    let Ok(mut state) = lock(&self.telling.state);

    state.job = Task {
      song: Some(song.to_path_buf()),
      from,
      tempo,
      gain: match album_gain {
        Some(AlbumGain(gain)) => TrackGain::Fixed(gain),
        None => TrackGain::Pending,
      },
      turn: state.job.turn.saturating_add(1),
    };
    state.wanted = wanted;
    state.output = Output::Available;
    state.written = 0;

    drop(state);

    self.telling.woken.notify_all();
    self.telling.minding(inhibitor)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn seek<Dependency: Inhibitor, Position>(
    &self,
    to: Position,
  ) -> impl Effect<(), Never, Dependency>
  where
    Seconds: From<Position>,
  {
    move |inhibitor: &mut Dependency| {
      let Seconds(destination) = Seconds::from(to);
      let Ok(state) = lock(&self.telling.state);
      let song = state.job.song.clone();
      let tempo = state.job.tempo;

      drop(state);

      match song {
        Some(song_2) => self
          .play_at::<Dependency, Seconds>(&song_2, Seconds(destination.max(0.0)), tempo)
          .run(inhibitor),
        None => Ok(()),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wanting<Dependency: Inhibitor>(
    &self,
    wanted: Wanted,
  ) -> impl Effect<(), Never, Dependency> {
    move |inhibitor: &mut Dependency| {
      let Ok(mut state) = lock(&self.telling.state);

      let Ok(()) = request(&mut state, wanted);

      drop(state);
      self.telling.woken.notify_all();

      self.telling.minding(inhibitor)
    }
  }

  pub fn desired(&self) -> Result<Wanted, Never> {
    let Ok(state) = lock(&self.telling.state);

    Ok(state.wanted)
  }

  pub fn song(&self) -> Result<Option<PathBuf>, Never> {
    let Ok(state) = lock(&self.telling.state);

    Ok(state.job.song.clone())
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "downgrading the playback rendezvous gives video a clock while keeping shutdown with Sounding"
    )
  )]
  pub fn position_reader(&self) -> Result<PositionReader, Never> {
    Ok(PositionReader {
      playback: Arc::downgrade(&self.telling),
    })
  }

  pub fn position(&self) -> Result<f64, Never> {
    let Ok(Seconds(position)) = self.telling.position();

    Ok(position)
  }

  pub fn completed(&self) -> Result<Completion, Never> {
    let Ok(state) = lock(&self.telling.state);

    Ok(match (state.wanted, state.output) {
      (Wanted::Playing, Output::Ended) => Completion::Ended,
      _still_active => Completion::Pending,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completion {
  Ended,
  Pending,
}

#[derive(Debug, PartialEq, Eq)]
enum Sleep {
  Inhibit,
  Allow,
}

impl State {
  #[doc = "The audio client can accept buffered samples before connecting."]
  fn output_progress(&mut self) -> Result<Option<Work>, Never> {
    match self.output {
      Output::Available | Output::Ended => Ok(None),
      Output::Recovering => {
        let Ok(heard) = played_position(self, AHEAD);

        match heard.0.partial_cmp(&self.job.from.0) {
          Some(Ordering::Greater) => self.output.observe(Observation::Audio),
          Some(Ordering::Equal | Ordering::Less) | None => Ok(None),
        }
      }
    }
  }

  fn sleep(&self) -> Result<Sleep, Never> {
    let Ok(playable) = ready(self);

    Ok(match (self.lifetime, playable, self.output) {
      (Lifetime::Running, Ready::Yes, Output::Available) => Sleep::Inhibit,
      (Lifetime::Closing | Lifetime::Closed, _, _)
      | (_, Ready::No, _)
      | (_, _, Output::Recovering | Output::Ended) => Sleep::Allow,
    })
  }
}

impl Playback {
  fn perform(&self, work: Option<Work>) -> Result<(), Never> {
    match work {
      Some(Work::UpdateSleep) => self.minding(&mut LocalInhibitor),
      None => Ok(()),
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "playback state precedes the inhibitor slot and both locks are released before requesting or releasing an inhibitor"
    )
  )]
  fn minding(&self, inhibitor: &mut impl Inhibitor) -> Result<(), Never> {
    let Ok(state) = lock(&self.state);
    let Ok(mut awake) = recovered(self.awake.lock());

    let Ok(sleep) = state.sleep();

    match (sleep, awake.active.is_some()) {
      (Sleep::Inhibit, true) => return Ok(()),
      (Sleep::Allow, _) => {
        let no_longer_needed = awake.active.take();

        drop(awake);
        drop(state);
        drop(no_longer_needed);

        return Ok(());
      }
      (Sleep::Inhibit, false) => {}
    }

    drop(awake);
    drop(state);

    let Ok(asked) = console_awake::inhibit(InhibitReason::FromSleeping).run(inhibitor);

    match asked {
      InhibitResult::Acquired(staying) => {
        let Ok(now) = lock(&self.state);
        let Ok(mut current_lock) = recovered(self.awake.lock());

        let Ok(next) = now.sleep();

        match (next, current_lock.active.is_none()) {
          (Sleep::Inhibit, true) => current_lock.active = Some(staying),
          _no_lock_is_needed => {}
        }
      }
      InhibitResult::Failed(said) => console_core_logging::warn!("{said}"),
    }

    Ok(())
  }

  fn position(&self) -> Result<Seconds, Never> {
    let Ok(state) = lock(&self.state);
    position_of(&state)
  }
}

fn position_of(state: &State) -> Result<Seconds, Never> {
  let latency = match state.wanted {
    Wanted::Playing => AHEAD,
    Wanted::Paused | Wanted::Stopped => Seconds::default(),
  };

  played_position(state, latency)
}

impl Sounding {
  #[doc = "Signal the audio worker and join it through the executor once it acknowledges shutdown."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn close<Executor: Workers>(mut self) -> impl Effect<(), Never, Executor> {
    move |workers: &mut Executor| self.stop_output(workers)
  }

  fn stop_output(&mut self, workers: &impl Workers) -> Result<(), Never> {
    let worker = match self.worker.take() {
      Some(worker) => worker,
      None => return Ok(()),
    };
    let Ok(mut state) = lock(&self.telling.state);

    match state.lifetime {
      Lifetime::Running => state.lifetime = Lifetime::Closing,
      Lifetime::Closing | Lifetime::Closed => {}
    }

    self.telling.woken.notify_all();

    let stopped = self
      .telling
      .woken
      .wait_timeout_while(state, SHUTDOWN_WAIT, |current| {
        current.lifetime != Lifetime::Closed
      });
    let Ok((state_2, _elapsed)) = recovered(stopped);
    let lifetime = state_2.lifetime;

    drop(state_2);
    let Ok(()) = self.telling.minding(&mut LocalInhibitor);

    match lifetime {
      Lifetime::Closed => match workers.join(worker) {
        Ok(()) => {}
        Err(_panicked) => console_core_logging::warn!("the audio worker failed during shutdown"),
      },
      Lifetime::Running | Lifetime::Closing => {
        console_core_logging::warn!(
          "the audio worker did not acknowledge shutdown within two seconds"
        );
      }
    }

    Ok(())
  }
}

impl Drop for Sounding {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      |player: &mut Self| player.stop_output(&HostWorkers),
      self,
      "an abandoned player must signal closure and wait for acknowledgement before joining the stopped worker",
    );
  }
}

fn request(state: &mut State, wanted: Wanted) -> Result<(), Never> {
  match (state.wanted, wanted) {
    (Wanted::Playing, Wanted::Paused) => {
      let Ok(()) = rebase_position(state);

      state.job.turn = state.job.turn.saturating_add(1);
      state.output = match state.output {
        Output::Ended | Output::Available => Output::Available,
        Output::Recovering => Output::Recovering,
      };
    }
    (_, Wanted::Stopped) => {
      state.job.song = None;
      state.job.turn = state.job.turn.saturating_add(1);
      state.output = Output::Available;
    }
    _same_job => {}
  }

  state.wanted = wanted;

  Ok(())
}

fn played_position(state: &State, Seconds(ahead): Seconds) -> Result<Seconds, Never> {
  let Ok(written) = state.written.float();
  let carried = (written / f64::from(state.rate.max(1)) - ahead) * state.job.tempo.0;

  Ok(Seconds(
    (state.job.from.0 + carried).max(state.job.from.0).max(0.0),
  ))
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the mutex guards only the short playback state updates and is released before callbacks, blocking I/O, and waiting for the worker"
  )
)]
fn lock<T>(what: &Mutex<T>) -> Result<MutexGuard<'_, T>, Never> {
  recovered(what.lock())
}

fn recovered<T>(guard: std::sync::LockResult<T>) -> Result<T, Never> {
  Ok(match guard {
    Ok(held) => held,
    Err(poisoned) => poisoned.into_inner(),
  })
}

fn pumping(
  telling: &Playback,
  app: PlaybackApp,
  progress: &dyn Fn(Progress) -> Result<(), Never>,
) -> Result<(), Never> {
  let pumped = console_core_iteration::iterate((), |()| {
    let Ok(job) = wait_for_task(telling);
    let mut current = match job {
      Some(current) => current,
      None => return Ok(Step::Halt(())),
    };
    let turn = current.turn;
    let Ok(clock) = LiveClock::started();
    let Ok(reached) = with_output(
      telling,
      &mut current,
      |attempt| match attempt.song.as_deref() {
        Some(song) => one(telling, attempt, song, app, progress),
        None => Ok(Reached::Requested),
      },
      || clock.elapsed(),
      |gap| wait_for_output(telling, turn, gap),
    );

    match reached {
      Reached::End => {
        let Ok(completed) = mark_ended(telling, turn);

        match completed {
          Completion::Ended => {
            let Ok(()) = progress(Progress::Ended);
          }
          Completion::Pending => {}
        }
      }
      Reached::Requested => {}
    }

    Ok(Step::Again(()))
  });

  match pumped {
    Ok(()) | Err(Endless) => Ok(()),
  }
}

fn with_output(
  telling: &Playback,
  current: &mut Task,
  play: impl Fn(&Task) -> io::Result<Reached>,
  elapsed: impl FnMut() -> Result<Duration, Never>,
  wait: impl Fn(Duration) -> Result<(), Never>,
) -> Result<Reached, Never> {
  let Ok(reached) = console_core_reconnect::retry_with(
    current,
    |job| match play(job) {
      Ok(done) => ControlFlow::Break(done),
      Err(fault) => {
        let Ok(mut state) = lock(&telling.state);
        let Ok(payload) = carry(&state, job.turn);

        match payload {
          Payload::Hold | Payload::Stop => return ControlFlow::Break(Reached::Requested),
          Payload::On => {}
        }

        let Ok(work) = state.output.observe(Observation::Lost);
        let Ok(()) = rebase_position(&mut state);
        job.from = state.job.from;
        job.gain = state.job.gain;
        drop(state);

        match work {
          Some(Work::UpdateSleep) => {
            console_core_logging::warn!("audio output interrupted: {fault}, retrying");
          }
          None => {}
        }

        let Ok(()) = telling.perform(work);
        ControlFlow::Continue(())
      }
    },
    elapsed,
    |job, gap| {
      let Ok(()) = wait(gap);
      let Ok(payload) = carrying_on(telling, job.turn);

      match payload {
        Payload::On => ControlFlow::Continue(()),
        Payload::Hold | Payload::Stop => ControlFlow::Break(Reached::Requested),
      }
    },
  );

  Ok(match reached {
    Some(done) => done,
    None => Reached::Requested,
  })
}

fn wait_for_output(telling: &Playback, turn: u64, gap: Duration) -> Result<(), Never> {
  let Ok(state) = lock(&telling.state);
  let waited = telling.woken.wait_timeout_while(state, gap, |current| {
    let Ok(payload) = carry(current, turn);
    payload == Payload::On
  });
  let Ok((_state, _elapsed)) = recovered(waited);

  Ok(())
}

fn wait_for_task(telling: &Playback) -> Result<Option<Task>, Never> {
  let Ok(state) = lock(&telling.state);
  let ready_to_run = telling.woken.wait_while(state, |current| {
    let Ok(available) = ready(current);

    current.lifetime == Lifetime::Running && available == Ready::No
  });
  let Ok(held) = recovered(ready_to_run);

  Ok(match held.lifetime {
    Lifetime::Running => Some(held.job.clone()),
    Lifetime::Closing | Lifetime::Closed => None,
  })
}

fn ready(state: &State) -> Result<Ready, Never> {
  Ok(match state.job.song {
    None => Ready::No,
    Some(ref _song) => match state.wanted {
      Wanted::Playing => match state.output {
        Output::Ended => Ready::No,
        Output::Available | Output::Recovering => Ready::Yes,
      },
      Wanted::Paused | Wanted::Stopped => Ready::No,
    },
  })
}

fn rebase_position(state: &mut State) -> Result<(), Never> {
  let Ok(got) = played_position(state, AHEAD);

  state.job.from = got;
  state.written = 0;

  Ok(())
}

fn mark_ended(telling: &Playback, turn: u64) -> Result<Completion, Never> {
  let Ok(mut state) = lock(&telling.state);
  let Ok(carrying) = carry(&state, turn);

  match carrying {
    Payload::On => {
      let Ok(work) = state.output.observe(Observation::End);
      drop(state);
      let Ok(()) = telling.perform(work);

      Ok(Completion::Ended)
    }
    Payload::Hold | Payload::Stop => Ok(Completion::Pending),
  }
}

fn one(
  telling: &Playback,
  job: &Task,
  song: &Path,
  app: PlaybackApp,
  progress: &dyn Fn(Progress) -> Result<(), Never>,
) -> io::Result<Reached> {
  let Ok(mut waiting) = LocalTiming::run(Waiting::here(Wait {
    who: "music-player",
    what: "sounding",
  }));

  let mut decoding =
    match console_core_atomic_writes::LocalFiles::run(decoding::opened(song, job.from)) {
      Ok(decoding) => decoding,
      Err(fault) => {
        console_core_logging::warn!("{}: {fault}", song.display());

        return Ok(Reached::End);
      }
    };

  let Ok(first) = decoding::Decoding::decoded().run(&mut decoding);

  let first_3 = match first {
    Some(first_2) => first_2,
    None => return Ok(Reached::End),
  };

  let Ok(()) = LocalTiming::run(waiting.mark("decoder"));
  let Ok(gain) = choose_gain(telling, job, song);
  let indexed_gain = match gain {
    TrackGain::Fixed(multiplier) => Some(multiplier),
    TrackGain::Live => None,
    TrackGain::Pending => return Ok(Reached::Requested),
  };
  let Ok(()) = LocalTiming::run(waiting.mark("loudness"));
  let Ok(carrying) = began(telling, job.turn, first_3.format.rate);

  match carrying {
    Payload::On => {}
    Payload::Hold | Payload::Stop => return Ok(Reached::Requested),
  }

  let input = sink(first_3.format, app, indexed_gain)?;

  let Ok(()) = LocalTiming::run(waiting.mark("sink"));
  let Ok(stretching) = stretching(&first_3, job.tempo);
  let channels = first_3.format.channels.max(1);
  let pouring = Pouring {
    decoding,
    into: input,
    stretching,
    channels,
    waiting: Some(first_3),
    sounded: Some(waiting),
  };

  let poured = console_core_iteration::iterate(pouring, |pouring_2| {
    poured(telling, job.turn, progress, pouring_2)
  });

  match poured {
    Ok(reached) => reached,
    Err(_endless) => Ok(Reached::Requested),
  }
}

fn choose_gain(telling: &Playback, job: &Task, song: &Path) -> Result<TrackGain, Never> {
  match job.gain {
    known @ (TrackGain::Live | TrackGain::Fixed(_)) => return Ok(known),
    TrackGain::Pending => {}
  }

  let Ok(analysis) = LocalLoudness::run(loudness::before_playback(song, || {
    let Ok(request) = carrying_on(telling, job.turn);

    match request {
      Payload::On => loudness::Request::Continue,
      Payload::Hold | Payload::Stop => loudness::Request::Cancel,
    }
  }));
  let gain = match analysis {
    Analysis::Indexed(gain) => TrackGain::Fixed(gain),
    Analysis::Unavailable => TrackGain::Live,
    Analysis::Interrupted => return Ok(TrackGain::Pending),
  };
  let Ok(mut state) = lock(&telling.state);

  match state.job.turn.cmp(&job.turn) {
    Ordering::Equal => {
      state.job.gain = gain;

      Ok(gain)
    }
    Ordering::Less | Ordering::Greater => Ok(TrackGain::Pending),
  }
}

fn stretching(first: &Block, tempo: Tempo) -> Result<Option<Stretching>, Never> {
  match tempo {
    Tempo(1.0) => Ok(None),
    other => {
      let Ok(stretching) = Stretching::new(first.format, other);

      Ok(Some(stretching))
    }
  }
}

fn began(telling: &Playback, turn: u64, rate: u32) -> Result<Payload, Never> {
  let Ok(mut state) = lock(&telling.state);
  let Ok(carrying) = carry(&state, turn);

  match carrying {
    Payload::On => state.rate = rate,
    Payload::Hold | Payload::Stop => {}
  }

  Ok(carrying)
}

struct Pouring {
  decoding: Decoding,
  into: PlaybackStream,
  stretching: Option<Stretching>,
  channels: u32,
  waiting: Option<Block>,
  sounded: Option<Waiting>,
}

impl Pouring {
  fn heard(&mut self) -> Result<Option<Vec<f32>>, Never> {
    let next = match self.waiting.take() {
      Some(block) => Some(block),
      None => {
        let Ok(next) = decoding::Decoding::decoded().run(&mut self.decoding);

        next
      }
    };

    Ok(match (next, self.stretching.as_mut()) {
      (Some(block), None) => Some(block.samples),
      (Some(block), Some(stretching)) => {
        let Ok(laid) = stretching.stretched(&block.samples);

        Some(laid)
      }
      (None, _) => None,
    })
  }
}

fn poured(
  telling: &Playback,
  turn: u64,
  progress: &dyn Fn(Progress) -> Result<(), Never>,
  mut pouring: Pouring,
) -> Result<Step<Pouring, io::Result<Reached>>, Never> {
  let Ok(carry) = carrying_on(telling, turn);

  match carry {
    Payload::Hold | Payload::Stop => return Ok(Step::Halt(Ok(Reached::Requested))),
    Payload::On => {}
  }

  let Ok(heard) = pouring.heard();

  let samples = match heard {
    Some(samples) => samples,
    None => return Ok(Step::Halt(Ok(Reached::End))),
  };
  let bytes: Vec<u8> = samples
    .iter()
    .flat_map(|sample| sample.to_le_bytes())
    .collect();

  match write_samples(telling, turn, &bytes, |pending| {
    run_shared(
      PlaybackStream::write_some(pending, PIPE_WAIT),
      &pouring.into,
    )
  }) {
    Ok(Delivered::Yes) => {}
    Ok(Delivered::Interrupted) => return Ok(Step::Halt(Ok(Reached::Requested))),
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(written) = console_core_number_conversion::fitted::<_, u64>(samples.len());

  let frames = match written.checked_div(u64::from(pouring.channels)) {
    Some(frames) => frames,
    None => 0,
  };

  let Ok(crossed) = wrote(telling, turn, Frames(frames));

  match crossed {
    Crossed::ASecond => {
      let Ok(()) = progress(Progress::ASecondPlayed);
    }
    Crossed::None => {}
  }

  match pouring.sounded.take() {
    Some(mut waiting) => {
      let Ok(()) = LocalTiming::run(waiting.mark("first"));
      let Ok(()) = LocalTiming::run(waiting.done_if_felt());
    }
    None => {}
  }

  Ok(Step::Again(pouring))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivered {
  Yes,
  Interrupted,
}

fn write_samples(
  telling: &Playback,
  turn: u64,
  bytes: &[u8],
  write: impl Fn(&[u8]) -> io::Result<u32>,
) -> io::Result<Delivered> {
  let written = console_core_iteration::iterate((bytes, Duration::ZERO), |(pending, stalled)| {
    let Ok(carrying) = carrying_on(telling, turn);

    match (carrying, pending) {
      (Payload::Hold | Payload::Stop, _) => return Ok(Step::Halt(Ok(Delivered::Interrupted))),
      (Payload::On, []) => return Ok(Step::Halt(Ok(Delivered::Yes))),
      (Payload::On, [_, ..]) => {}
    }

    Ok(match write(pending) {
      Ok(0) => Step::Halt(Err(io::Error::from(ErrorKind::WriteZero))),
      Ok(count) => {
        let Ok(length) = index(count);

        match pending.get(length..) {
          Some(rest) => Step::Again((rest, Duration::ZERO)),
          None => Step::Halt(Err(io::Error::from(ErrorKind::InvalidData))),
        }
      }
      Err(fault) => match (
        fault.kind() == ErrorKind::TimedOut,
        matches!(fault.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock),
      ) {
        (_, true) => Step::Again((pending, stalled)),
        (true, false) => {
          let waited = stalled.saturating_add(PIPE_WAIT);

          match waited.cmp(&STALLED) {
            Ordering::Less => Step::Again((pending, waited)),
            Ordering::Equal | Ordering::Greater => Step::Halt(Err(fault)),
          }
        }
        (false, false) => Step::Halt(Err(fault)),
      },
    })
  });

  match written {
    Ok(delivered) => delivered,
    Err(_endless) => Ok(Delivered::Interrupted),
  }
}

struct Frames(u64);

fn wrote(telling: &Playback, turn: u64, Frames(frames): Frames) -> Result<Crossed, Never> {
  let Ok(mut state) = lock(&telling.state);
  let Ok(carrying) = carry(&state, turn);

  match carrying {
    Payload::On => {}
    Payload::Hold | Payload::Stop => return Ok(Crossed::None),
  }

  let a_second = u64::from(state.rate);
  let before = state.written.checked_div(a_second);

  state.written = state.written.saturating_add(frames);

  let crossed = match before.cmp(&state.written.checked_div(a_second)) {
    Ordering::Equal => Crossed::None,
    Ordering::Less | Ordering::Greater => Crossed::ASecond,
  };
  let Ok(restored) = state.output_progress();
  drop(state);

  let Ok(()) = telling.perform(restored);

  Ok(crossed)
}

fn carrying_on(telling: &Playback, turn: u64) -> Result<Payload, Never> {
  let Ok(state) = lock(&telling.state);

  carry(&state, turn)
}

fn carry(state: &State, turn: u64) -> Result<Payload, Never> {
  match (state.lifetime, state.job.turn.cmp(&turn)) {
    (Lifetime::Running, Ordering::Equal) => {}
    (Lifetime::Running, Ordering::Less | Ordering::Greater)
    | (Lifetime::Closing | Lifetime::Closed, _) => return Ok(Payload::Stop),
  }

  Ok(match (state.wanted, state.output) {
    (Wanted::Stopped, _) | (_, Output::Ended) => Payload::Stop,
    (Wanted::Playing, Output::Available | Output::Recovering) => Payload::On,
    (Wanted::Paused, _) => Payload::Hold,
  })
}

fn sink(
  format: Format,
  app: PlaybackApp,
  indexed_gain: Option<f64>,
) -> std::io::Result<PlaybackStream> {
  LocalAudio::run(play_stream(
    Pcm {
      rate_hz: format.rate,
      channels: format.channels,
      sample: Sample::F32,
    },
    Media {
      app,
      indexed_gain,
      latency: LATENCY,
    },
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  const RATE: u32 = 44_100;

  const A_SECOND: u64 = 44_100;

  fn at(from: Seconds, wanted: Wanted, written: u64) -> Result<Playback, Never> {
    Ok(Playback {
      state: Mutex::new(State {
        job: Task {
          song: Some(PathBuf::from("a-song.flac")),
          from,
          tempo: Tempo::default(),
          gain: TrackGain::Pending,
          turn: 1,
        },
        wanted,
        output: Output::Available,
        rate: RATE,
        written,
        lifetime: Lifetime::Running,
      }),
      woken: Condvar::new(),
      awake: Mutex::new(SleepInhibitor { active: None }),
    })
  }

  #[test]
  fn a_lost_output_reopens_at_the_heard_position_and_backs_off_until_it_recovers() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND.saturating_mul(10));
    let Ok(current) = lock(&telling.state);
    let mut task = current.job.clone();
    drop(current);
    let attempts = std::cell::Cell::new(Vec::new());
    let gaps = std::cell::Cell::new(Vec::new());
    let Ok(reached) = with_output(
      &telling,
      &mut task,
      |job| {
        let mut history = attempts.take();
        history.push(job.from);
        let Ok(count) = console_core_number_conversion::fitted::<_, u32>(history.len());
        attempts.set(history);

        match count {
          1 => {
            let _ = write_samples(&telling, job.turn, &[1], |_| {
              Err(io::Error::from(ErrorKind::BrokenPipe))
            })?;
            Ok(Reached::End)
          }
          2 => Err(io::Error::from(ErrorKind::ConnectionRefused)),
          _ => Ok(Reached::End),
        }
      },
      || Ok(Duration::ZERO),
      |gap| {
        let Ok(held) = lock(&telling.state);
        assert_eq!(held.sleep(), Ok(Sleep::Allow));
        assert_eq!(held.written, 0);
        assert_eq!(held.output, Output::Recovering);
        let mut delays = gaps.take();
        delays.push(gap);
        gaps.set(delays);
        Ok(())
      },
    );

    assert_eq!(reached, Reached::End);
    let heard = Seconds(30.0 + (10.0 - AHEAD.0));
    assert_eq!(attempts.into_inner(), [Seconds(30.0), heard, heard]);
    assert_eq!(
      gaps.into_inner(),
      [Duration::from_secs(1), Duration::from_secs(2)]
    );
  }

  #[test]
  fn completion_allows_sleep_even_before_the_playlist_reacts() {
    let Ok(telling) = at(Seconds(0.0), Wanted::Playing, A_SECOND);
    assert_eq!(mark_ended(&telling, 1), Ok(Completion::Ended));
    assert_eq!(wrote(&telling, 1, Frames(A_SECOND)), Ok(Crossed::None));
    assert_eq!(mark_ended(&telling, 1), Ok(Completion::Pending));
    let Ok(held) = lock(&telling.state);
    assert_eq!(held.output, Output::Ended);
    assert_eq!(held.sleep(), Ok(Sleep::Allow));
    assert_eq!(held.written, A_SECOND);
    assert_eq!(ready(&held), Ok(Ready::No));
  }

  #[test]
  fn a_play_request_without_a_song_allows_sleep() {
    let mut state = State::default();
    let Ok(()) = request(&mut state, Wanted::Playing);
    assert_eq!(state.sleep(), Ok(Sleep::Allow));
  }

  #[test]
  fn buffered_writes_alone_do_not_prevent_sleep_during_recovery() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, 1);
    let Ok(mut state) = lock(&telling.state);
    state.output = Output::Recovering;
    assert_eq!(state.output_progress(), Ok(None));
    assert_eq!(state.sleep(), Ok(Sleep::Allow));
    state.written = A_SECOND;
    assert_eq!(state.output_progress(), Ok(Some(Work::UpdateSleep)));
    assert_eq!(state.sleep(), Ok(Sleep::Inhibit));
    assert_eq!(state.output_progress(), Ok(None));
  }

  #[test]
  fn a_pause_during_recovery_cancels_the_reopen_and_preserves_the_checkpoint() {
    let Ok(telling) = at(Seconds(5.0), Wanted::Playing, A_SECOND);
    let Ok(current) = lock(&telling.state);
    let mut task = current.job.clone();
    drop(current);
    let Ok(reached) = with_output(
      &telling,
      &mut task,
      |_| Err(io::Error::from(ErrorKind::BrokenPipe)),
      || Ok(Duration::ZERO),
      |_| {
        let Ok(mut held) = lock(&telling.state);
        request(&mut held, Wanted::Paused)
      },
    );

    assert_eq!(reached, Reached::Requested);
    assert_eq!(telling.position(), Ok(Seconds(5.0 + (1.0 - AHEAD.0))));
    assert_eq!(
      wrote(&telling, task.turn, Frames(A_SECOND)),
      Ok(Crossed::None)
    );
    let Ok(held) = lock(&telling.state);
    assert_eq!(held.output, Output::Recovering);
    assert_eq!(held.sleep(), Ok(Sleep::Allow));
  }

  #[test]
  fn an_old_output_failure_cannot_rebase_a_seek() {
    let Ok(telling) = at(Seconds(5.0), Wanted::Playing, A_SECOND);
    let Ok(current) = lock(&telling.state);
    let mut task = current.job.clone();
    drop(current);
    let waited = std::cell::Cell::new(false);
    let Ok(reached) = with_output(
      &telling,
      &mut task,
      |_| {
        let Ok(mut held) = lock(&telling.state);
        held.job.turn = 2;
        held.job.from = Seconds(70.0);
        held.written = 0;
        Err(io::Error::from(ErrorKind::BrokenPipe))
      },
      || Ok(Duration::ZERO),
      |_| {
        waited.set(true);
        Ok(())
      },
    );
    assert!(!waited.get());

    assert_eq!(reached, Reached::Requested);
    let Ok(held) = lock(&telling.state);
    assert_eq!(held.job.from, Seconds(70.0));
    assert_eq!(held.sleep(), Ok(Sleep::Inhibit));
  }

  #[test]
  fn short_stalls_are_tolerated_but_a_wedged_output_is_reopened() {
    let Ok(telling) = at(Seconds(0.0), Wanted::Playing, 0);
    let attempts = std::cell::Cell::new(0_u32);
    let stalled = write_samples(&telling, 1, &[1, 2], |pending| {
      let count = attempts.get().saturating_add(1);
      attempts.set(count);

      match (count, pending) {
        (2, [1, 2]) => Ok(1),
        _ => Err(io::Error::from(ErrorKind::TimedOut)),
      }
    });
    assert_eq!(
      stalled.map_err(|fault| fault.kind()),
      Err(ErrorKind::TimedOut)
    );
    assert_eq!(
      PIPE_WAIT.saturating_mul(attempts.take().saturating_sub(2)),
      STALLED
    );
  }

  #[test]
  fn a_write_that_carries_the_song_past_a_whole_second_says_so_and_one_within_it_does_not() {
    let Ok(telling) = at(Seconds(0.0), Wanted::Playing, A_SECOND.saturating_sub(10));

    assert_eq!(wrote(&telling, 1, Frames(5)), Ok(Crossed::None));
    assert_eq!(wrote(&telling, 1, Frames(10)), Ok(Crossed::ASecond));
    assert_eq!(wrote(&telling, 1, Frames(10)), Ok(Crossed::None));
  }

  #[test]
  fn a_pause_stops_carrying_rather_than_standing_there_holding_the_pipe() {
    let Ok(telling) = at(Seconds(0.0), Wanted::Paused, 0);
    let Ok(carry) = carrying_on(&telling, 1);

    assert_eq!(carry, Payload::Hold);
  }

  #[test]
  fn what_is_kept_at_a_pause_is_what_was_heard_and_not_what_was_written() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND.saturating_mul(10));
    let Ok(mut state) = lock(&telling.state);
    let Ok(()) = request(&mut state, Wanted::Paused);

    assert!(
      (state.job.from.0 - (40.0 - AHEAD.0)).abs() < 0.001,
      "{}",
      state.job.from.0
    );
    assert_eq!(state.written, 0);
  }

  #[test]
  fn the_position_reader_ends_with_the_audio_owner() {
    let Ok(sound) = LocalPlayback::run(Sounding::new(|_progress| Ok(())));
    let Ok(position) = sound.position_reader();

    assert_eq!(position.position(), Ok(Some(0.0)));
    drop(sound);
    assert_eq!(position.position(), Ok(None));
  }

  #[test]
  fn a_paused_position_is_the_offset_itself_rather_than_a_third_of_a_second_before_it() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Paused, 0);
    let Ok(Seconds(where_it_is)) = telling.position();

    assert!((where_it_is - 30.0).abs() < 0.001, "{where_it_is}");
  }

  #[test]
  fn pausing_twice_over_does_not_walk_back_through_the_song() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND.saturating_mul(10));
    let Ok(mut state) = lock(&telling.state);
    let Ok(()) = request(&mut state, Wanted::Paused);
    let once = state.job.from.0;
    let Ok(()) = request(&mut state, Wanted::Paused);

    assert!(
      (state.job.from.0 - once).abs() < 0.001,
      "{once} then {}",
      state.job.from.0
    );
  }

  #[test]
  fn a_playing_position_still_stands_where_the_speaker_is() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND.saturating_mul(10));
    let Ok(Seconds(where_it_is)) = telling.position();

    assert!(
      (where_it_is - (40.0 - AHEAD.0)).abs() < 0.001,
      "{where_it_is}"
    );
  }

  #[test]
  fn at_twice_the_speed_a_second_heard_is_two_seconds_of_the_film() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND.saturating_mul(10));
    let Ok(mut state) = lock(&telling.state);

    state.job.tempo = Tempo(2.0);
    drop(state);

    let Ok(Seconds(where_it_is)) = telling.position();

    assert!(
      (where_it_is - (30.0 + (10.0 - AHEAD.0) * 2.0)).abs() < 0.001,
      "{where_it_is}"
    );
  }

  #[test]
  fn a_cancelled_run_cannot_write_into_the_resumed_run() {
    let Ok(telling) = at(Seconds(30.0), Wanted::Playing, A_SECOND);
    let Ok(mut state) = lock(&telling.state);
    let Ok(()) = request(&mut state, Wanted::Paused);
    let Ok(()) = request(&mut state, Wanted::Playing);

    drop(state);

    assert_eq!(wrote(&telling, 1, Frames(A_SECOND)), Ok(Crossed::None));
    assert_eq!(mark_ended(&telling, 1), Ok(Completion::Pending));

    let Ok(current) = lock(&telling.state);

    assert_eq!(current.written, 0);
    assert_eq!(current.output, Output::Available);
  }

  #[test]
  fn closing_an_idle_player_releases_its_callback_when_the_effect_runs() {
    let (notify, closed) = std::sync::mpsc::sync_channel::<()>(1);
    let Ok(sounding) = LocalPlayback::run(Sounding::new(move |_progress| {
      let _held_until_the_worker_exits = &notify;

      Ok(())
    }));

    assert!(sounding.worker.is_some());
    let close = sounding.close();
    assert!(matches!(
      closed.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    let Ok(()) = LocalPlayback::run(close);
    assert!(matches!(
      closed.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
  }

  #[test]
  fn dropping_an_idle_player_closes_its_worker_callback() {
    let (notify, closed) = std::sync::mpsc::sync_channel::<()>(1);
    let Ok(sounding) = LocalPlayback::run(Sounding::new(move |_progress| {
      let _held_until_the_worker_exits = &notify;

      Ok(())
    }));

    assert!(sounding.worker.is_some());
    drop(sounding);

    assert!(matches!(
      closed.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
  }
}
