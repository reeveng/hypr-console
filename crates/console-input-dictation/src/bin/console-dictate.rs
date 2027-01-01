//! Speak, and have it typed.
//!
//! One press starts listening and the next one writes down what was said, so
//! the same button is the whole of it: there is nothing to hold and nothing to
//! aim at, which is what a button on the back of a device has to be.
//!
//! **Both presses say what they cost.** The first is the machine getting a
//! microphone running, which is a wait someone stands through wondering
//! whether the button did anything; the second is the whole of the model's
//! work, which is the longest thing this desktop asks of the processor with a
//! person waiting on it. Neither number can be had by standing at a terminal
//! with a stopwatch -- the press is on the back of the device -- so both are
//! written down where they happen, and the second one names its stretches, so a
//! sentence that took a while is answered by which of the model, the recording
//! or the typing took it.
//!
//! The recording is what says which press this is. A file in the runtime
//! directory holds the microphone's own process, and a press that finds it
//! stops. Nothing is remembered anywhere else, so a session that ends in the
//! middle of a sentence leaves a desktop that is not listening rather than one
//! that thinks it still is.

use console_core_computer_concepts::Equality;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use console_media_audio_streams::{LocalAudio, finish_recording, record_wav};
use console_core_arguments::{Presence, Reason, ValidationError};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::Stored;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, portable::Effect};
#[doc = "Uses no services."]
#[path = "console-dictate/transcript.rs"]
mod transcript;
use console_input_dictation::{
  BUILD, COMMAND, FETCH, Note, RECORDING_FORMAT, VoiceActivity, cloning, compiling, configuring,
  detect_speech, fetching, languages, making, model, recording_path, serialize_note, taking,
  tidy, told_by, typing, whisper, whisper_arguments, whisper_binary,
};
use console_operating_system::files::transactions::EntryKind;
use console_operating_system::files::transactions::{
  descriptor_metadata, open_path_descriptor, open_readable_directory,
};
use console_operating_system::program_runtime::background_job::{BackgroundJobs, queue};
use console_operating_system::program_runtime::commands::{COMMAND_BUDGET, capture_stdout};
use console_program_contract::background_job::{Pausable, Work};
use console_program_lifetime::let_go;
use console_program_response_times::{LocalTiming, Wait, Waiting};
use transcript::{Reply, Transcript};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
  Fetch,
  Build,
  Dictate,
}

fn task(words: &[String]) -> Result<Task, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(fetch) = line.presence(FETCH);
  let Ok(build) = line.presence(BUILD);

  match (fetch, build) {
    (Presence::Present, Presence::Absent) => Ok(Task::Fetch),
    (Presence::Absent, Presence::Present) => Ok(Task::Build),
    (Presence::Absent, Presence::Absent) => Ok(Task::Dictate),
    (Presence::Present, Presence::Present) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(BUILD.spelling.to_string()));

      Err(refusal)
    }
  }
}

#[must_use]
fn prepared(result: Result<(), impl std::fmt::Display>) -> Result<ExitCode, Never> {
  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      let Ok(()) = report(
        "setup",
        Failure {
          summary: "Couldn’t set up dictation",
          body: &fault.to_string(),
        },
      );
      ExitCode::FAILURE
    }
  })
}

fn ensure_model() -> io::Result<()> {
  let Ok(path) = model();
  let location = path.ok_or(io::ErrorKind::NotFound)?;

  let present = artifact(&location)?;

  match present {
    Artifact::Ready => Ok(()),
    Artifact::Absent => {
      queue::batch(&[
        Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel),
        Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine),
      ])?;
      queue::run_and_wait(&Work::BuiltIn(
        console_program_contract::background_job::BuiltInJob::DictationModel,
      ))
    }
  }
}

fn ensure_engine() -> io::Result<()> {
  let Ok(path) = whisper();
  let location = path.ok_or(io::ErrorKind::NotFound)?;

  let present = artifact(&location)?;

  match present {
    Artifact::Ready => Ok(()),
    Artifact::Absent => queue::run_and_wait(&Work::BuiltIn(
      console_program_contract::background_job::BuiltInJob::DictationEngine,
    )),
  }
}

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  match (asked.first().map(String::as_str), asked.len()) {
    (Some("--prepare-model"), 1) => {
      let Ok(code) = prepared(fetched());
      return code;
    }
    (Some("--prepare-engine"), 1) => {
      let Ok(code) = prepared(built());
      return code;
    }
    _ => {}
  }

  let Ok(exit) = match task(&asked) {
    Ok(request) => execute(request),
    Err(refusal) => {
      let Ok(code) = refusal.print();
      Ok(ExitCode::from(code))
    }
  };

  exit
}

fn execute(request: Task) -> Result<ExitCode, Never> {
  match request {
    Task::Fetch => prepared(ensure_model().and_then(|()| ensure_engine())),
    Task::Build => prepared(ensure_engine()),
    Task::Dictate => {
      let Ok(()) = main_for_dictate();
      Ok(ExitCode::SUCCESS)
    }
  }
}

fn main_for_dictate() -> core::result::Result<(), Never> {
  match dictate().run(&mut (LocalAudio, LocalFiles)) {
    Ok(()) => {}
    Err(fault) => {
      let Ok(()) = report(
        "microphone",
        Failure {
          summary: "Couldn't finish the microphone request",
          body: &fault.to_string(),
        },
      );
    }
  }

  Ok(())
}

struct Recorder {
  process: OwnedFd,
  press: u32,
}

struct Recorded {
  at: PathBuf,
  waited: Waiting,
}

#[must_use = "this effect does nothing until it is run"]
fn dictate() -> impl Effect<(), io::Error, (LocalAudio, LocalFiles)> {
  |(audio, files): &mut (LocalAudio, LocalFiles)| {
    let recording = microphone(audio, files)?;

    match recording {
      Some(recorded) => {
        let mut context = (recorded, files);
        let result = Transcript::program((), None, 4, perform).run(&mut context);

        match result {
          Ok(Transcript::Finished) => {}
          Ok(
            Transcript::Preparing
            | Transcript::Transcribing
            | Transcript::Delivering
            | Transcript::Cleaning,
          )
          | Err(_) => return Err(io::Error::other("dictation stopped before cleanup")),
        }

        let Ok(()) = LocalTiming::run(context.0.waited.finish());
        let Ok(()) = console_program_response_times::LocalJournal::run(console_program_response_times::flush());
      }
      None => {}
    }

    Ok(())
  }
}

fn microphone(audio: &mut LocalAudio, files: &mut LocalFiles) -> io::Result<Option<Recorded>> {
  let Ok(note) = taking();
  let parent = note
    .parent()
    .ok_or_else(|| io::Error::other("nowhere to keep the recording"))?;

  let acquired = lock_directory(parent)?;
  let _held_during_transition = match acquired {
    Some(lock) => lock,
    None => {
      let Ok(()) = notify("The microphone is finishing the previous request", BRIEFLY);

      return Ok(None);
    }
  };

  let active = holder(&note, files)?;

  microphone_with_active(audio, &note, active)
}

fn microphone_with_active(
  audio: &mut LocalAudio,
  note: &PathBuf,
  active: Option<Recorder>,
) -> io::Result<Option<Recorded>> {
  match active {
    Some(recorder) => {
      let Ok(mut waited) = LocalTiming::run(Waiting::on(Wait {
        who: "console-dictate",
        what: "writing it down",
      }));

      stop(&recorder.process).run(audio)?;
      remove_file(note)?;

      let Ok(()) = LocalTiming::run(waited.mark("stopped"));
      let Ok(at) = recording_path(recorder.press);

      Ok(Some(Recorded { at, waited }))
    }
    None => {
      listen(note).run(audio)?;

      Ok(None)
    }
  }
}

fn holder(at: &Path, files: &mut LocalFiles) -> io::Result<Option<Recorder>> {
  let Ok(held) = console_operating_system_atomic_writes::read(at).run(files);
  let note = match held {
    Stored::Text(note) => note,
    Stored::Absent => return Ok(None),
    Stored::Failed(fault) => return Err(io::Error::other(fault)),
  };

  recorder_from_note(&note)
}

fn recorder_from_note(note: &str) -> io::Result<Option<Recorder>> {
  let Ok(told) = told_by(note);
  let (pid, press) = match told {
    Some((pid @ 1.., press)) => (pid, press),
    Some((..=0, _)) | None => return Ok(None),
  };
  let process = identify_recorder(pid)?;

  match process {
    Some(active) => verify_recorder(
      Recorder {
        process: active,
        press,
      },
      note.split_whitespace().nth(2),
    ),
    None => Ok(None),
  }
}

fn identify_recorder(raw: i32) -> io::Result<Option<OwnedFd>> {
  use console_operating_system::processes::{observe_exit, when_present};
  let pid = std::num::NonZeroI32::new(raw)
    .ok_or_else(|| io::Error::other("the recorder has no process ID"))?;
  when_present(observe_exit(pid))
}

fn verify_recorder(recorder: Recorder, inode: Option<&str>) -> io::Result<Option<Recorder>> {
  let expected = match inode {
    Some(number) => number,
    None => return Ok(Some(recorder)),
  };
  let identity = expected.parse::<u64>().map_err(io::Error::other)?;

  matching_recorder(recorder, identity)
}

fn matching_recorder(recorder: Recorder, identity: u64) -> io::Result<Option<Recorder>> {
  let named = descriptor_metadata(&recorder.process)?;

  Ok(match Equality::from(named.inode == identity) {
    Equality::Equal => Some(recorder),
    Equality::Unequal => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
fn listen(note_at: &Path) -> impl Effect<(), io::Error, LocalAudio> {
  move |audio: &mut LocalAudio| {
    let Ok(mut waiting) = LocalTiming::run(Waiting::on(Wait {
      who: "console-dictate",
      what: "listening",
    }));
    let press = std::process::id();
    let Ok(into) = recording_path(press);

    let mut child = record_wav(RECORDING_FORMAT, &into).run(audio)?;
    let Ok(recorder) = child.id();
    let saved = save_recorder(Note { recorder, press }, note_at);

    match saved {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = stop_unregistered(&mut child);
        return Err(fault);
      }
    }

    let Ok(()) = LocalTiming::run(waiting.mark("microphone"));
    let Ok(()) = notify("Listening", UNTIL_IT_CHANGES);
    let Ok(()) = LocalTiming::run(waiting.finish());
    let Ok(()) = console_program_response_times::LocalJournal::run(console_program_response_times::flush());

    Ok(())
  }
}

fn stop_unregistered(child: &mut console_program_lifetime::Detached) -> Result<(), Never> {
  use console_program_lifetime::LocalChildren;

  match LocalChildren::run(child.kill()) {
    Ok(()) => match LocalChildren::run(child.wait()) {
      Ok(_ended) => {}
      Err(why) => eprintln!("console-dictate: reaping the unregistered recorder: {why}"),
    },
    Err(why) => eprintln!("console-dictate: stopping the unregistered recorder: {why}"),
  }

  Ok(())
}

fn save_recorder(note: Note, at: &Path) -> io::Result<()> {
  let raw = i32::try_from(note.recorder).map_err(io::Error::other)?;
  let pid = std::num::NonZeroI32::new(raw)
    .ok_or_else(|| io::Error::other("the recorder has no process ID"))?;
  let process = console_operating_system::processes::observe_exit(pid)?;
  let named = descriptor_metadata(&process)?;
  let Ok(record) = serialize_note(note);
  let identified = format!("{record} {}", named.inode);

  LocalFiles::run(console_operating_system_atomic_writes::whole(at, identified.as_bytes()))
    .map_err(io::Error::other)
}

#[must_use = "this effect does nothing until it is run"]
fn perform<'files>(
  task: transcript::Task,
) -> impl Effect<Reply, Never, (Recorded, &'files mut LocalFiles)> {
  move |(recording, files): &mut (Recorded, &'files mut LocalFiles)| match task {
    transcript::Task::Prepare => prepare_model(),
    transcript::Task::Transcribe => recording.recognize(*files),
    transcript::Task::Silence => {
      let Ok(()) = notify("No speech detected", BRIEFLY);
      Ok(Reply::Delivered)
    }
    transcript::Task::Type(words) => recording.deliver(&words),
    transcript::Task::Clean => {
      let Ok(()) = clean_file(&recording.at);
      Ok(Reply::Cleaned)
    }
  }
}

fn prepare_model() -> Result<Reply, Never> {
  Ok(match ensure_model() {
    Ok(()) => Reply::Ready,
    Err(why) => {
      let Ok(()) = report(
        "model",
        Failure {
          summary: "Couldn't download the language",
          body: &why.to_string(),
        },
      );
      Reply::Failed
    }
  })
}

impl Recorded {
  fn recognize(&mut self, files: &mut LocalFiles) -> Result<Reply, Never> {
    let Ok(()) = LocalTiming::run(self.waited.mark("model"));
    let Ok(()) = notify("Transcribing…", UNTIL_IT_CHANGES);

    Ok(match transcribe(&self.at).run(files) {
      Ok(words) => {
        let Ok(()) = LocalTiming::run(self.waited.mark("heard"));
        Reply::Text(words)
      }
      Err(why) => {
        let Ok(()) = notify("Couldn't understand that", BRIEFLY);
        let Ok(()) = report(
          "hearing",
          Failure {
            summary: "Couldn't understand that",
            body: &why.to_string(),
          },
        );
        Reply::Failed
      }
    })
  }

  fn deliver(&mut self, words: &str) -> Result<Reply, Never> {
    let Ok(letters) = console_core_number_conversion::fitted::<_, u64>(words.chars().count());
    let Ok(()) = self.waited.counted("letters", letters);
    let Ok(()) = write(words);
    let Ok(()) = LocalTiming::run(self.waited.mark("typed"));
    let Ok(()) = notify(words, BRIEFLY);
    Ok(Reply::Delivered)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn stop(process: &OwnedFd) -> impl Effect<(), io::Error, LocalAudio> {
  move |audio: &mut LocalAudio| {
    finish_recording(
      process.as_fd(),
      console_input_dictation::RECORDING_STOP_TIMEOUT,
    )
    .run(audio)
    .map_err(|error| match error.kind().cmp(&io::ErrorKind::TimedOut) {
      ::core::cmp::Ordering::Equal => io::Error::new(
        io::ErrorKind::TimedOut,
        "the microphone has not finished saving the recording",
      ),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => error,
    })
  }
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum DictationError {
    Machine(fault: std::io::Error) => "{fault}",
    NoModel => "nothing says where the model is kept",
    NoProgram(what: &'static str) => "there is no program to {what} with",
    CommandFailed(name: &'static str, status: std::process::ExitStatus) =>
      "{name} said no: {status}",
    Transcript(fault: std::string::FromUtf8Error) =>
      "the transcription was not UTF-8: {fault}",
    Nowhere => "nowhere to keep it",
  }
}

impl std::error::Error for DictationError {}

#[must_use = "this effect does nothing until it is run"]
fn transcribe(recorded: &Path) -> impl Effect<String, DictationError, LocalFiles> {
  move |files: &mut LocalFiles| {
    let wav = console_operating_system_atomic_writes::filesystem::read(recorded)
      .run(files)
      .map_err(DictationError::Machine)?;

    let Ok(heard) = detect_speech(&wav);

    match heard {
      VoiceActivity::Silence => return Ok(String::new()),
      VoiceActivity::Speech => {}
    }

    let arguments = recognition_arguments(recorded)?;
    recognize_words(&arguments)
  }
}

fn recognition_arguments(recorded: &Path) -> Result<Vec<OsString>, DictationError> {
  let Ok(engine) = engine();
  let Ok(model) = model();
  let selected = model.ok_or(DictationError::NoModel)?;
  let Ok(language) = languages::current();
  let Ok(arguments) = whisper_arguments(&engine, &selected, recorded, &language);
  Ok(arguments)
}

fn recognize_words(arguments: &[OsString]) -> Result<String, DictationError> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(DictationError::NoProgram("hear")),
  };

  let answered = console_program_lifetime::Effect::run(
    capture_stdout(COMMAND_BUDGET),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    }
    .args(rest)
    .stdin(Stdio::null()),
  )
  .map_err(DictationError::Machine)?;

  decoded_words(answered)
}

fn decoded_words(answered: std::process::Output) -> Result<String, DictationError> {
  match answered.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(DictationError::CommandFailed(
        "whisper-cli",
        answered.status,
      ));
    }
  }

  let transcript = String::from_utf8(answered.stdout).map_err(DictationError::Transcript)?;
  let Ok(tidy) = tidy(&transcript);

  Ok(tidy)
}

fn write(words: &str) -> Result<(), Never> {
  let Ok(arguments) = typing(words);

  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => {
      let Ok(()) = report(
        "typing",
        Failure {
          summary: "Couldn't type the words",
          body: "No typing app is installed.",
        },
      );

      return Ok(());
    }
  };

  write_program(program, rest)
}

fn write_program(program: &str, rest: &[String]) -> Result<(), Never> {
  match console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    }
    .args(rest),
  ) {
    Err(why) => {
      let Ok(()) = report(
        "typing",
        Failure {
          summary: "Couldn't type the words",
          body: &why.to_string(),
        },
      );
    }
    Ok(status) => match status.code() {
      Some(0) => (),
      Some(_) | None => {
        let Ok(()) = report(
          "typing",
          Failure {
            summary: "Couldn't type the words",
            body: &status.to_string(),
          },
        );
      }
    },
  }

  Ok(())
}

fn engine() -> Result<PathBuf, Never> {
  let Ok(ours) = whisper();

  match ours {
    Some(ours_2) => match artifact(&ours_2) {
      Ok(Artifact::Ready) => return Ok(ours_2),
      Ok(Artifact::Absent) => {}
      Err(fault) => eprintln!("console-dictate: opening {}: {fault}", ours_2.display()),
    },
    None => {}
  }

  engine_whisper_cli()
}

fn engine_whisper_cli() -> Result<PathBuf, Never> {
  match console_program_lifetime::Effect::run(
    &Pausable::Schedule(Work::BuiltIn(
      console_program_contract::background_job::BuiltInJob::DictationEngine,
    )),
    &mut BackgroundJobs,
  ) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-dictate: starting setup: {fault}"),
  }

  let Ok(whisper_cli) = Program::WhisperCli.name();

  Ok(PathBuf::from(whisper_cli))
}

enum Artifact {
  Ready,
  Absent,
}

fn artifact(at: &Path) -> io::Result<Artifact> {
  let file = match open_path_descriptor(at) {
    Ok(file) => file,
    Err(fault) => match console_core_computer_concepts::Equality::from(
      fault.kind() == io::ErrorKind::NotFound,
    ) {
      console_core_computer_concepts::Equality::Equal => return Ok(Artifact::Absent),
      console_core_computer_concepts::Equality::Unequal => return Err(io::Error::from(fault)),
    },
  };
  checked_artifact(at, &file)
}

fn checked_artifact(at: &Path, file: &std::fs::File) -> io::Result<Artifact> {
  let facts = descriptor_metadata(file)?;

  match facts.kind {
    EntryKind::Regular => Ok(Artifact::Ready),
    EntryKind::Other => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      format!("{} is not a regular file", at.display()),
    )),
  }
}

fn lock_directory(at: &Path) -> io::Result<Option<OwnedFd>> {
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(at))?;

  let directory = open_readable_directory(at)?;

  match console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::try_lock(),
    &directory,
  ) {
    Ok(()) => Ok(Some(OwnedFd::from(directory))),
    Err(std::fs::TryLockError::WouldBlock) => Ok(None),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

use console_operating_system_atomic_writes::filesystem::missing_is_gone;

fn remove_file(at: &Path) -> io::Result<()> {
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(at),
  )
  .or_else(missing_is_gone)
}

fn remove_tree(at: &Path) -> io::Result<()> {
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    at,
  ))
  .or_else(missing_is_gone)
}

fn clean_file(at: &Path) -> Result<(), Never> {
  match remove_file(at) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-dictate: removing {}: {fault}", at.display()),
  }

  Ok(())
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum BuildError {
    NoWhisper => "nothing says where whisper is kept",
    Nowhere => "nowhere to keep it",
    Machine(fault: std::io::Error) => "{fault}",
    NoStep => "a step of the build named no program to run",
    NoProgram(program: OsString, fault: std::io::Error) =>
      ("{} could not be run: {fault}", program.display()),
    CommandFailed(program: OsString, status: std::process::ExitStatus) =>
      ("{} said no: {status}", program.display()),
  }
}

impl std::error::Error for BuildError {}

fn built() -> Result<(), BuildError> {
  let Ok(path) = whisper();
  let ours = path.ok_or(BuildError::NoWhisper)?;

  let present = artifact(&ours).map_err(BuildError::Machine)?;

  match present {
    Artifact::Ready => return Ok(()),
    Artifact::Absent => {}
  }

  built_lock_directory(ours)
}

fn built_lock_directory(ours: PathBuf) -> Result<(), BuildError> {
  let parent = ours.parent().ok_or(BuildError::Nowhere)?;

  let acquired = lock_directory(&parent.join(".engine-setup")).map_err(BuildError::Machine)?;
  let _held_during_build = match acquired {
    Some(lock) => lock,
    None => return Ok(()),
  };
  built_with_ours(&ours)
}

fn built_with_ours(ours: &PathBuf) -> Result<(), BuildError> {
  let present_after_lock = artifact(ours).map_err(BuildError::Machine)?;

  match present_after_lock {
    Artifact::Ready => Ok(()),
    Artifact::Absent => build(ours),
  }
}

fn build(ours: &Path) -> Result<(), BuildError> {
  let at = build_remove_tree()?;

  let Ok(()) = notify("Setting up dictation…", UNTIL_IT_CHANGES);
  let prepared = prepare_engine(&at, ours);

  match remove_tree(&at) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-dictate: removing {}: {fault}", at.display()),
  }

  prepared?;

  let Ok(()) = notify("Dictation is ready", BRIEFLY);

  Ok(())
}

fn build_remove_tree() -> Result<PathBuf, BuildError> {
  let Ok(at) = making();

  remove_tree(&at).map_err(BuildError::Machine)?;

  match at.parent() {
    Some(parent) => LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      parent,
    ))
    .map_err(BuildError::Machine)?,
    None => {}
  }

  Ok(at)
}

fn prepare_engine(at: &Path, ours: &Path) -> Result<(), BuildError> {
  let Ok(clone_command) = cloning(at);
  let Ok(configure_command) = configuring(at);
  let Ok(compile_command) = compiling(at);

  for arguments in [clone_command, configure_command, compile_command] {
    prepare_arguments(&arguments)?;
  }

  let coming = ours.with_extension("coming");
  let Ok(made) = whisper_binary(at);
  let stage = LocalFiles::run(console_operating_system_atomic_writes::filesystem::copy(made, &coming))
    .and_then(|_copied_bytes| {
      LocalFiles::run(console_operating_system_atomic_writes::filesystem::rename(
        &coming, ours,
      ))
    });

  match stage {
    Ok(()) => Ok(()),
    Err(fault) => {
      let Ok(()) = clean_file(&coming);

      Err(BuildError::Machine(fault))
    }
  }
}

fn prepare_arguments(arguments: &[OsString]) -> Result<(), BuildError> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(BuildError::NoStep),
  };

  let answered = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    }
    .args(rest)
    .stdin(Stdio::null())
    .stdout(Stdio::null()),
  )
  .map_err(|why| BuildError::NoProgram(program.clone(), why))?;

  (answered.success())
    .then_some(())
    .ok_or_else(|| BuildError::CommandFailed(program.clone(), answered))?;
  Ok(())
}

fn fetched() -> Result<(), DictationError> {
  let Ok(model) = model();

  let model_3 = model.ok_or(DictationError::NoModel)?;

  let present = artifact(&model_3).map_err(DictationError::Machine)?;

  match present {
    Artifact::Ready => return Ok(()),
    Artifact::Absent => {}
  }

  fetched_with_model(model_3)
}

fn fetched_with_model(model_3: PathBuf) -> Result<(), DictationError> {
  let parent = model_3.parent().ok_or(DictationError::Nowhere)?;

  let acquired = lock_directory(parent).map_err(DictationError::Machine)?;
  let _held_during_download = match acquired {
    Some(lock) => lock,
    None => {
      return Err(DictationError::Machine(io::Error::new(
        io::ErrorKind::WouldBlock,
        "another dictation setup request is running",
      )));
    }
  };
  fetched_with_parent(&model_3, parent)
}

fn fetched_with_parent(model_3: &PathBuf, parent: &Path) -> Result<(), DictationError> {
  let present_after_lock = artifact(model_3).map_err(DictationError::Machine)?;

  match present_after_lock {
    Artifact::Ready => Ok(()),
    Artifact::Absent => {
      let Ok(()) = notify("Downloading the language…", UNTIL_IT_CHANGES);
      let coming = parent.join("coming.bin");
      let downloaded = download(model_3, &coming);

      match downloaded {
        Ok(()) => Ok(()),
        Err(fault) => {
          let Ok(()) = clean_file(&coming);

          Err(fault)
        }
      }
    }
  }
}

fn download(model: &Path, coming: &Path) -> Result<(), DictationError> {
  let Ok(arguments) = fetching(coming);
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(DictationError::NoProgram("fetch the words")),
  };

  let answered = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    }
    .args(rest),
  )
  .map_err(DictationError::Machine)?;

  (answered.success())
    .then_some(())
    .ok_or(DictationError::CommandFailed("curl", answered))?;

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::rename(
    coming, model,
  ))
  .map_err(DictationError::Machine)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Until(u32);

const UNTIL_IT_CHANGES: Until = Until(0);

const BRIEFLY: Until = Until(2_000);

fn notify(what: &str, until: Until) -> Result<(), Never> {
  let options = console_notifications_client::delivery::Options {
    app_name: Some("Dictation"),
    icon: Some("audio-input-microphone"),
    expire_ms: Some(until.0),
    urgency: console_notifications_client::delivery::Urgency::Low,
    synchronous_key: Some("console-dictate"),
    ..Default::default()
  };
  let Ok(mut saying) = options.command(what, None);

  saying
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());

  background(&mut saying, "showing a notification")
}

fn background(command: &mut Command, doing: &str) -> Result<(), Never> {
  match console_program_lifetime::Effect::run(let_go(), command) {
    Ok(_runs_after_this_press) => {}
    Err(fault) => eprintln!("console-dictate: {doing}: {fault}"),
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Failure<'a> {
  summary: &'a str,
  body: &'a str,
}

fn report(kind: &str, fault: Failure<'_>) -> Result<(), Never> {
  let Failure { summary, body } = fault;

  eprintln!("console-dictate: {summary}: {body}");

  console_notifications_client::LocalNotifications::run(
    console_notifications_client::saying::report(
      console_notifications_client::Application("Dictation"),
      kind,
      console_notifications_client::saying::Content { summary, body },
    ),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn recorder_notes_accept_the_existing_format_and_refuse_a_reused_identity() -> io::Result<()> {
    let Ok(pid) = console_operating_system::processes::current_number();
    let process = console_operating_system::processes::observe_exit(pid)?;
    check_process(pid, &process)
  }

  #[cfg(test)]
  fn check_process(pid: std::num::NonZero<i32>, process: &OwnedFd) -> io::Result<()> {
    let named = descriptor_metadata(process)?;
    let legacy = format!("{} 42", pid.get());
    let matching = format!("{legacy} {}", named.inode);
    let different = format!("{legacy} {}", named.inode ^ 1);
    let old = recorder_from_note(&legacy)?;
    let current = recorder_from_note(&matching)?;
    let reused = recorder_from_note(&different)?;
    let not_a_process = recorder_from_note("-1 42")?;

    assert_eq!(old.map(|one| one.press), Some(42));
    assert_eq!(current.map(|one| one.press), Some(42));
    assert!(reused.is_none());
    assert!(not_a_process.is_none());

    Ok(())
  }
}
