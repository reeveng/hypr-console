//! Which hearing this device should be using, measured on this device.
//!
//!     voice-compare --record     say the sixteen clips, once
//!     voice-compare --models     fetch the models
//!     voice-compare --build      build the second engine, which is slow
//!     voice-compare --fetch      both of those
//!     voice-compare              read every clip with every model
//!  This runs ON the handheld, as the person whose session it is -- not as root
//! over ssh. Recording needs the microphone, and the microphone belongs to a
//! PipeWire that belongs to a session.  What is here is everything that touches
//! this machine, and it is the three effects
//! `console_input_dictation::comparing` decided but could not name: engines
//! that are binaries at paths rather than programs on the machine, a run that
//! has to be timed rather than only answered, and a recording that one press
//! begins and the next one ends.

use console_device_external_programs::{LocalPrograms, Programs};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use console_media_audio_streams::{Effect, LocalAudio, Recording};
use console_operating_system_atomic_writes::{LocalFiles, Reader, Stored, filesystem, read};
use console_core_never::Never;
use console_core_time::{ElapsedTime, MonotonicClock, monotonic_time};
use console_input_dictation::comparing::{
  COMMAND, Candidate, CommandPath, Compare, CompareEffect, CompareEvent, Comparison, Found,
  NonTextPath, Task, Timing, Where,
};
use console_input_dictation::{RECORDING_FORMAT, RECORDING_STOP_TIMEOUT};

use console_operating_system::program_runtime::commands::{COMMAND_BUDGET, capture_stdout};
use console_operating_system::program_runtime::{Clock, Interpreter};
use console_program_contract::Event;

const TRIES: u32 = 3;

const NAMED: &str = "/proc/sys/kernel/hostname";

struct Machine<Files> {
  files: Files,
  recording: Option<Clip>,
}

struct Clip {
  child: Recording,
  path: PathBuf,
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum RecordingError {
    Active(at: PathBuf) => ("already recording {}", at.display()),
    Inactive => "there is no recording to stop",
    Start(at: PathBuf, error: io::Error) =>
      ("could not start recording {}: {error}", at.display()),
    Stop(at: PathBuf, error: io::Error) =>
      ("could not finish recording {}: {error}", at.display()),
    ExitedEarly(at: PathBuf, status: ExitStatus) =>
      ("the recorder for {} exited before it was asked to stop ({status})", at.display()),
    Exited(at: PathBuf, status: ExitStatus) =>
      ("the recorder for {} exited with {status}", at.display()),
  }
}

impl std::error::Error for RecordingError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Start(_, error) | Self::Stop(_, error) => Some(error),
      Self::Active(_) | Self::Inactive | Self::ExitedEarly(_, _) | Self::Exited(_, _) => None,
    }
  }
}

impl Clip {
  fn start(path: &Path) -> Result<Self, RecordingError> {
    let child = LocalAudio::run(Recording::start(RECORDING_FORMAT, path))
      .map_err(|error| RecordingError::Start(path.to_path_buf(), error))?;

    Ok(Self {
      child,
      path: path.to_path_buf(),
    })
  }

  fn stop(self) -> Result<(), RecordingError> {
    let Self { mut child, path } = self;
    let already_exited = Effect::run(Recording::try_wait(), &mut child)
      .map_err(|error| RecordingError::Stop(path.clone(), error))?;

    match already_exited {
      Some(status) => return Err(RecordingError::ExitedEarly(path, status)),
      None => {}
    }

    let status = LocalAudio::run(child.finish(RECORDING_STOP_TIMEOUT))
      .map_err(|error| RecordingError::Stop(path.clone(), error))?;

    Self::stop_with_path(path, status)
  }

  fn stop_with_path(path: PathBuf, status: ExitStatus) -> Result<(), RecordingError> {
    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(RecordingError::Exited(path, status)),
    }
  }
}

impl<Files: filesystem::FileSystem> Interpreter for Machine<Files> {
  type Event = CompareEvent;
  type Effect = CompareEffect;
  type Error = RecordingError;

  fn interpret(
    &mut self,
    acts: &CompareEffect,
    clock: &Clock,
  ) -> Result<Vec<Event<CompareEvent>>, RecordingError> {
    let event = self.perform(acts, clock)?;
    Ok(vec![Event::Custom(event)])
  }

  fn finish(&mut self) -> Result<(), RecordingError> {
    match self.recording.take() {
      Some(recording) => recording.stop(),
      None => Ok(()),
    }
  }
}

impl<Files: filesystem::FileSystem> Machine<Files> {
  fn perform(
    &mut self,
    acts: &CompareEffect,
    clock: &Clock,
  ) -> Result<CompareEvent, RecordingError> {
    match acts {
      CompareEffect::Look(every) => {
        let mut seen = Vec::with_capacity(every.len());

        for at in every {
          let Ok(found) = probe(at.as_ref()).run(&mut self.files);
          seen.push(Candidate {
            at: at.clone(),
            is: found,
          });
        }

        Ok(CompareEvent::Looked(seen))
      }
      CompareEffect::Ran(arguments) => {
        let Ok(said) = run_stderr(arguments);
        Ok(CompareEvent::Output(said))
      }
      CompareEffect::Timed(arguments) => {
        let Ok(took) = timed::<Clock>(|| transcribe(arguments)).run(&mut &*clock);
        Ok(CompareEvent::Timed(took))
      }
      CompareEffect::StartRecording(into) => self.start_recording(into),
      CompareEffect::StopRecording => self.stop_recording(),
    }
  }

  fn start_recording(&mut self, into: &Path) -> Result<CompareEvent, RecordingError> {
    match &self.recording {
      Some(recording) => return Err(RecordingError::Active(recording.path.clone())),
      None => {}
    }

    let started = Clip::start(into)?;
    self.recording = Some(started);

    Ok(CompareEvent::RecordingStarted)
  }

  fn stop_recording(&mut self) -> Result<CompareEvent, RecordingError> {
    let recording = self.recording.take().ok_or(RecordingError::Inactive)?;
    recording.stop()?;

    Ok(CompareEvent::RecordingStopped)
  }
}

#[must_use = "run the probe with the comparison filesystem"]
fn probe<Files: filesystem::FileSystem>(at: &Path) -> impl Effect<Found, Never, Files> {
  use std::os::unix::fs::PermissionsExt;

  move |files: &mut Files| {
    Ok(match filesystem::metadata(at).run(files) {
      Err(_not_there) => Found::Absent,
      Ok(what) => match (what.is_file(), what.permissions().mode() & 0o111) {
        (true, 0) | (false, _) => Found::There,
        (true, _) => Found::Runnable,
      },
    })
  }
}

fn starting(arguments: &[String]) -> Result<Option<Command>, Never> {
  let first = match arguments.first() {
    Some(first) => first,
    None => return Ok(None),
  };

  let Ok(mut starting) = console_device_external_programs::command_for(first);

  starting.args(arguments.iter().skip(1));

  Ok(Some(starting))
}

fn run_stderr(arguments: &[String]) -> Result<String, Never> {
  let Ok(starting) = starting(arguments);

  Ok(match starting {
    None => String::new(),
    Some(mut starting_2) => {
      match Effect::run(console_program_lifetime::capture_output(), &mut starting_2) {
        Err(_would_not_start) => String::new(),
        Ok(done) => {
          let Ok(stdout) = output_text(done.stdout, "stdout");
          let Ok(stderr) = output_text(done.stderr, "stderr");

          format!("{stdout}{stderr}")
        }
      }
    }
  })
}

fn transcribe(arguments: &[String]) -> Result<String, Never> {
  let Ok(command) = starting(arguments);
  let mut engine = match command {
    None => return Ok(String::new()),
    Some(engine) => engine,
  };

  match capture_stdout(COMMAND_BUDGET).run(engine.stdin(Stdio::null())) {
    Err(_would_not_start) => Ok(String::new()),
    Ok(done) => output_text(done.stdout, "stdout"),
  }
}

#[must_use = "run the trials with the comparison clock"]
fn timed<'clock, Source: MonotonicClock<Instant: ElapsedTime> + 'clock>(
  mut transcribe: impl FnMut() -> Result<String, Never>,
) -> impl Effect<Timing, Never, &'clock Source> {
  move |clock: &mut &'clock Source| {
    let Ok((first, mut said)) = trial(*clock, &mut transcribe);
    let mut best = first;

    for _ in 1..TRIES {
      let Ok((elapsed, words)) = trial(*clock, &mut transcribe);
      best = best.min(elapsed);
      said = words;
    }

    Ok(Timing { first, best, said })
  }
}

fn trial<Source: MonotonicClock<Instant: ElapsedTime>>(
  mut clock: &Source,
  transcribe: &mut impl FnMut() -> Result<String, Never>,
) -> Result<(u128, String), Never> {
  let Ok(start) = monotonic_time::<Source>().run(&mut clock);
  let Ok(said) = transcribe();
  let Ok(end) = monotonic_time::<Source>().run(&mut clock);
  Ok((end.time_since_or_zero(start).as_millis(), said))
}

fn output_text(bytes: Vec<u8>, stream: &str) -> Result<String, Never> {
  Ok(match String::from_utf8(bytes) {
    Ok(text) => text,
    Err(fault) => {
      eprintln!("voice-compare: the engine's {stream} was not UTF-8: {fault}");

      String::new()
    }
  })
}

fn here(files: &mut impl Reader) -> Result<String, Never> {
  let Ok(held) = read(Path::new(NAMED)).run(files);

  Ok(match held {
    Stored::Text(said) => said.trim().to_string(),
    Stored::Absent => String::new(),
    Stored::Failed(fault) => {
      eprintln!("voice-compare: {NAMED}: {fault}");

      String::new()
    }
  })
}

fn stamped(programs: &mut impl Programs) -> Result<String, Never> {
  let Ok(asking) = console_device_external_programs::Program::Date.arguments(&["+%Y-%m-%d-%H%M"]);

  Ok(
    match console_device_external_programs::capture_output(&asking).run(programs) {
      Ok(said) => said.trim().to_string(),
      Err(_unprinted) => String::new(),
    },
  )
}

fn main() -> ExitCode {
  let Ok(kept) = console_input_dictation::models_path();

  let kept_3 = match kept {
    Some(kept_2) => kept_2,
    None => {
      eprintln!("voice-compare: nothing says where the recordings are kept");

      return ExitCode::FAILURE;
    }
  };

  let words: Vec<String> = std::env::args().skip(1).collect();

  let job = match console_core_arguments::read(&COMMAND, &words).and_then(|line| Task::of(&line))
  {
    Ok(job) => job,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let mut machine = Machine {
    recording: None,
    files: LocalFiles,
  };
  let input = match comparison(kept_3, job).run(&mut (LocalFiles, LocalPrograms)) {
    Ok(input) => input,
    Err(fault) => {
      eprintln!("voice-compare: {fault}");
      return ExitCode::FAILURE;
    }
  };

  let Ok(code) =
    console_operating_system::program_runtime::run::<Compare, _>(COMMAND.name, &input)
      .run(&mut machine);
  code
}

#[must_use = "prepare the comparison with the supplied hostname and timestamp providers"]
fn comparison<Files: Reader, Commands: Programs>(
  kept: PathBuf,
  job: Task,
) -> impl Effect<Comparison, NonTextPath, (Files, Commands)> {
  move |(files, commands): &mut (Files, Commands)| {
    let directory = CommandPath::new(kept)?;
    let Ok(host) = here(files);
    let Ok(stamp) = stamped(commands);
    Ok(Comparison {
      at: Where {
        kept: directory,
        host,
        stamp,
      },
      job,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use std::cell::Cell;

  struct ManualClock(Cell<Duration>);

  impl MonotonicClock for ManualClock {
    type Instant = Duration;

    fn now(&self) -> Result<Duration, Never> {
      Ok(self.0.get())
    }
  }

  #[test]
  fn trials_are_deferred_and_report_the_first_fastest_and_final_transcript() {
    let clock = ManualClock(Cell::new(Duration::ZERO));
    let mut trials = [(9, "first"), (12, "second"), (18, "last")].into_iter();
    let elapsed = &clock.0;
    let run = timed::<ManualClock>(move || match trials.next() {
      Some((at, answer)) => {
        elapsed.set(Duration::from_millis(at));
        Ok(answer.to_owned())
      }
      None => Ok(String::new()),
    });

    assert_eq!(clock.0.get(), Duration::ZERO);
    let Ok(result) = run.run(&mut &clock);
    assert_eq!(
      result,
      Timing {
        first: 9,
        best: 3,
        said: "last".to_owned()
      }
    );
  }
}
