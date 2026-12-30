//! An extraction is published by a successful rename. Collisions choose
//! another name, and every terminal path through a staging directory cleans it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_files::paths::ChildName;
use console_application_files::places::Is;
use console_application_files::unzipping::{self, Candidates, Lift};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

pub(super) const CONTENTS: &str = "contents";

pub(super) struct Destination<'a> {
  pub(super) folder: &'a Path,
  pub(super) stem: &'a str,
}

pub(super) struct Extraction<'a>(std::marker::PhantomData<&'a ()>);

pub(super) struct Staging<'a> {
  folder: &'a Path,
  remaining: Candidates<'a>,
  staging: PathBuf,
}

pub(super) struct Publication<'a> {
  staging: Staging<'a>,
  source: PathBuf,
}

pub(super) enum State<'a> {
  Working(Work<'a>),
  Cleaning(ExitCode),
  Finished(ExitCode),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
  Detail(String),
  Full,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
  File(FileTask),
  Notify(Failure),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FileTask {
  Reserve,
  Extract(PathBuf),
  Inspect(PathBuf),
  Publish {
    source: PathBuf,
    destination: PathBuf,
  },
  Clean(PathBuf),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::File(FileTask::Extract(_)) => &[Service::FileSystem, Service::Process],
      Self::File(
        FileTask::Reserve | FileTask::Inspect(_) | FileTask::Publish { .. } | FileTask::Clean(_),
      ) => &[Service::FileSystem],
      Self::Notify(_) => &[Service::Notifications],
    })
  }
}

pub(super) enum Renamed {
  Published,
  Occupied,
  Failed(String),
}

pub(super) enum Report {
  Reserved(io::Result<PathBuf>),
  Extracted(Result<(), Failure>),
  Inspected(Vec<(OsString, Is)>),
  Renamed(Renamed),
  Cleaned,
}

#[doc = "Owner = The extraction driver owns the staging directory and candidate destination names."]
#[doc = "Lifetime = 1 archive until reservation fails or cleanup is acknowledged."]
#[doc = "Cost = 1 file operation and at most one failure notification per report."]
#[doc = "Failure = Report a reservation failure without cleanup and clean any acquired staging directory on later failure."]
#[doc = "Recovery = Try the next candidate on an occupied destination without overwriting an existing file."]
#[doc = "Late events = Only reports matching the active phase can advance work and finished extractions ignore reports."]
#[doc = "Authorize Initialize by the destination owner -> File"]
#[doc = "Authorize Reserved by the staging allocator -> File, Notify"]
#[doc = "Authorize Extracted by the archive process driver -> File, Notify"]
#[doc = "Authorize Inspected by the staging inspector -> File, Notify"]
#[doc = "Authorize Renamed by the no-replace publisher -> File, Notify"]
#[doc = "Authorize Cleaned by the staging owner -> none"]
impl<'a> MultiEffectMachine for Extraction<'a> {
  type Input = Destination<'a>;
  type State = State<'a>;
  type Request = Report;
  type Effect = Effect;

  fn initialize(
    input: &Destination<'a>,
    _previous: Option<State<'a>>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State<'a>, Never> {
    let Ok(remaining) = unzipping::candidates(input.stem);
    let Ok(()) = effects.offer(Effect::File(FileTask::Reserve));

    Ok(State::Working(Work::Reserving(input.folder, remaining)))
  }

  fn handle(
    state: State<'a>,
    report: Report,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State<'a>, Never> {
    match state {
      State::Working(work) => advance(work, report, effects),
      State::Cleaning(code) => cleaned_state(code, &report),
      State::Finished(code) => Ok(State::Finished(code)),
    }
  }
}

pub(super) enum Work<'a> {
  Reserving(&'a Path, Candidates<'a>),
  Extracting(Staging<'a>),
  Inspecting(Staging<'a>),
  Publishing(Publication<'a>),
}

fn advance<'a>(
  work: Work<'a>,
  report: Report,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  match work {
    Work::Reserving(folder, remaining) => reserving(folder, remaining, report, effects),
    Work::Extracting(staging) => extracting(staging, report, effects),
    Work::Inspecting(staging) => inspecting(staging, report, effects),
    Work::Publishing(job) => publishing_state(job, report, effects),
  }
}

fn reserving<'a>(
  folder: &'a Path,
  remaining: Candidates<'a>,
  report: Report,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  match report {
    Report::Reserved(Ok(staging)) => {
      let Ok(()) = effects.offer(Effect::File(FileTask::Extract(staging.clone())));

      Ok(State::Working(Work::Extracting(Staging {
        folder,
        remaining,
        staging,
      })))
    }
    Report::Reserved(Err(fault)) => {
      let Ok(()) = effects.offer(Effect::Notify(Failure::Detail(format!(
        "{}: {fault}",
        folder.display()
      ))));

      Ok(State::Finished(ExitCode::FAILURE))
    }
    Report::Extracted(_) | Report::Inspected(_) | Report::Renamed(_) | Report::Cleaned => {
      Ok(State::Working(Work::Reserving(folder, remaining)))
    }
  }
}

fn extracting<'a>(
  staging: Staging<'a>,
  report: Report,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  match report {
    Report::Extracted(Ok(())) => {
      let Ok(()) = effects.offer(Effect::File(FileTask::Inspect(
        staging.staging.join(CONTENTS),
      )));

      Ok(State::Working(Work::Inspecting(staging)))
    }
    Report::Extracted(Err(fault)) => failed(staging.staging, fault, effects),
    Report::Reserved(_) | Report::Inspected(_) | Report::Renamed(_) | Report::Cleaned => {
      Ok(State::Working(Work::Extracting(staging)))
    }
  }
}

fn inspecting<'a>(
  staging: Staging<'a>,
  report: Report,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  match report {
    Report::Inspected(entries) => publication(staging, &entries, effects),
    Report::Reserved(_) | Report::Extracted(_) | Report::Renamed(_) | Report::Cleaned => {
      Ok(State::Working(Work::Inspecting(staging)))
    }
  }
}

fn publishing_state<'a>(
  job: Publication<'a>,
  report: Report,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  match report {
    Report::Renamed(Renamed::Occupied) => publish(job, effects),
    Report::Renamed(Renamed::Published) => clean(job.staging.staging, ExitCode::SUCCESS, effects),
    Report::Renamed(Renamed::Failed(fault)) => {
      failed(job.staging.staging, Failure::Detail(fault), effects)
    }
    Report::Reserved(_) | Report::Extracted(_) | Report::Inspected(_) | Report::Cleaned => {
      Ok(State::Working(Work::Publishing(job)))
    }
  }
}

fn cleaned_state<'a>(code: ExitCode, report: &Report) -> Result<State<'a>, Never> {
  Ok(match report {
    Report::Cleaned => State::Finished(code),
    Report::Reserved(_) | Report::Extracted(_) | Report::Inspected(_) | Report::Renamed(_) => {
      State::Cleaning(code)
    }
  })
}

fn publication<'a>(
  staging: Staging<'a>,
  entries: &[(OsString, Is)],
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  let Ok(lift) = unzipping::lifting(entries);
  let contents = staging.staging.join(CONTENTS);
  let source = match lift {
    Lift::TheFolderInside(name) => match ChildName::new(&name) {
      Ok(child) => contents.join(child),
      Err(fault) => return failed(staging.staging, Failure::Detail(fault.to_string()), effects),
    },
    Lift::None => contents,
  };

  publish(Publication { staging, source }, effects)
}

fn publish<'a>(
  mut job: Publication<'a>,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  let next = job
    .staging
    .remaining
    .find_map(|name| match ChildName::new(&name) {
      Ok(child) => Some(job.staging.folder.join(child)),
      Err(_invalid_name) => None,
    });

  match next {
    Some(destination) => {
      let Ok(()) = effects.offer(Effect::File(FileTask::Publish {
        source: job.source.clone(),
        destination,
      }));

      Ok(State::Working(Work::Publishing(job)))
    }
    None => failed(job.staging.staging, Failure::Full, effects),
  }
}

fn failed<'a>(
  staging: PathBuf,
  failure: Failure,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  let Ok(()) = effects.offer(Effect::Notify(failure));

  clean(staging, ExitCode::FAILURE, effects)
}

fn clean<'a>(
  staging: PathBuf,
  code: ExitCode,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State<'a>, Never> {
  let Ok(()) = effects.offer(Effect::File(FileTask::Clean(staging)));

  Ok(State::Cleaning(code))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_occupied_destination_retries_before_cleaning() {
    let folder = Path::new("/downloads");
    let staging = folder.join(".unzip-1");
    let target = Destination {
      folder,
      stem: "example",
    };
    let Ok(start) = Extraction::initial_transition(&target, None);
    let Ok(extract) = Extraction::transition(start.state, Report::Reserved(Ok(staging.clone())));
    let Ok(inspect) = Extraction::transition(extract.state, Report::Extracted(Ok(())));
    let Ok(first) = Extraction::transition(inspect.state, Report::Inspected(Vec::new()));
    assert_eq!(
      first.effects,
      [Effect::File(FileTask::Publish {
        source: staging.join(CONTENTS),
        destination: folder.join("example"),
      })]
    );
    let Ok(late) = Extraction::transition(first.state, Report::Cleaned);
    assert!(late.effects.is_empty());
    let Ok(retry) = Extraction::transition(late.state, Report::Renamed(Renamed::Occupied));
    assert_eq!(
      retry.effects,
      [Effect::File(FileTask::Publish {
        source: staging.join(CONTENTS),
        destination: folder.join("example 2"),
      })]
    );
    let Ok(cleaning) = Extraction::transition(retry.state, Report::Renamed(Renamed::Published));
    assert_eq!(cleaning.effects, [Effect::File(FileTask::Clean(staging))]);
    let Ok(done) = Extraction::transition(cleaning.state, Report::Cleaned);
    assert!(matches!(done.state, State::Finished(code) if code == ExitCode::SUCCESS));
  }

  #[test]
  fn a_failed_extraction_cleans_up_without_publishing() {
    let Ok(started) = Extraction::initial_transition(
      &Destination {
        folder: Path::new("/downloads"),
        stem: "example",
      },
      None,
    );
    assert_eq!(started.effects, [Effect::File(FileTask::Reserve)]);
    let staging = PathBuf::from("/downloads/.unzip-1");
    let Ok(extracting) =
      Extraction::transition(started.state, Report::Reserved(Ok(staging.clone())));
    assert_eq!(
      extracting.effects,
      [Effect::File(FileTask::Extract(staging.clone()))]
    );
    let Ok(cleaning) = Extraction::transition(
      extracting.state,
      Report::Extracted(Err(Failure::Detail("bad archive".to_string()))),
    );
    assert_eq!(
      cleaning.effects,
      [
        Effect::Notify(Failure::Detail("bad archive".to_string())),
        Effect::File(FileTask::Clean(staging))
      ]
    );
    let Ok(done) = Extraction::transition(cleaning.state, Report::Cleaned);
    assert!(matches!(done.state, State::Finished(code) if code == ExitCode::FAILURE));
  }
}
