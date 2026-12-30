//! Program preparation returns artifacts before the device stages files. The
//! same staging path accepts local builds and artifacts supplied by a release.

use std::marker::PhantomData;
use std::path::PathBuf;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::{Unapplied, build::Programs, manifest::BuildName};

pub(crate) struct Input<'a> {
  pub(crate) programs: Programs,
  pub(crate) names: &'a [BuildName<'a>],
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Artifact {
  pub(crate) built: PathBuf,
  pub(crate) live: String,
}

pub(crate) enum State {
  Preparing,
  Staging,
  Finished(Result<Vec<String>, Unapplied>),
}

pub(crate) enum Effect<'a> {
  Build(&'a [BuildName<'a>]),
  UsePrebuilt(&'a [BuildName<'a>]),
  Stage(Vec<Artifact>),
}

impl EffectDependencies for Effect<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Build(_) => &[Service::Process, Service::FileSystem],
      Self::UsePrebuilt(_) | Self::Stage(_) => &[Service::FileSystem],
    })
  }
}

pub(crate) enum Report {
  Prepared(Result<Vec<Artifact>, Unapplied>),
  Staged(Result<Vec<String>, Unapplied>),
}

pub(crate) struct ProgramStaging<'a>(PhantomData<&'a ()>);

#[doc = "Reject unknown services."]
#[doc = "Owner = the staging job owns the prepared programs"]
#[doc = "Lifetime = 1 turn per staging report"]
#[doc = "Cost = 1 build or prebuilt selection per job"]
#[doc = "Failure = stop before staging on preparation failure"]
#[doc = "Recovery = start again with a fresh program list"]
#[doc = "Late events = discard reports outside the matching phase"]
#[doc = "Authorize Initialize by manifest driver -> Build, UsePrebuilt"]
#[doc = "Authorize Prepared by artifact provider -> Stage"]
#[doc = "Authorize Staged by staging driver -> none"]
impl<'a> SingleEffectMachine for ProgramStaging<'a> {
  type Input = Input<'a>;
  type State = State;
  type Request = Report;
  type Effect = Effect<'a>;

  fn initialize(
    input: &Input<'a>,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    let names = match input.names {
      [] => {
        return Ok(SingleTransition {
          state: State::Finished(Ok(Vec::new())),
          effect: None,
        });
      }
      requested => requested,
    };
    let prepare = match input.programs {
      Programs::Compile => Effect::Build(names),
      Programs::Prebuilt => Effect::UsePrebuilt(names),
    };

    Ok(SingleTransition {
      state: State::Preparing,
      effect: Some(prepare),
    })
  }

  fn handle(state: State, reply: Report) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    let (next, effect) = match (state, reply) {
      (State::Preparing, Report::Prepared(Ok(artifacts))) => {
        (State::Staging, Some(Effect::Stage(artifacts)))
      }
      (State::Preparing, Report::Prepared(Err(fault))) => (State::Finished(Err(fault)), None),
      (State::Staging, Report::Staged(result)) => (State::Finished(result), None),
      (unchanged, _) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn compiled_and_prebuilt_programs_use_the_same_staging_effect() -> Result<(), Unapplied> {
    let name = BuildName::parse("console")?;
    let names = [name];

    for programs in [Programs::Compile, Programs::Prebuilt] {
      let Ok(first) = ProgramStaging::initialize(
        &Input {
          programs,
          names: &names,
        },
        None,
      );
      assert!(matches!(
        (programs, first.effect),
        (Programs::Compile, Some(Effect::Build(_)))
          | (Programs::Prebuilt, Some(Effect::UsePrebuilt(_)))
      ));

      let artifacts = vec![Artifact {
        built: PathBuf::from("target/release/console"),
        live: "/usr/local/bin/console".to_string(),
      }];
      let Ok(prepared) = ProgramStaging::handle(first.state, Report::Prepared(Ok(artifacts)));
      assert!(matches!(prepared.effect, Some(Effect::Stage(staged)) if staged.len() == 1));

      let Ok(complete) = ProgramStaging::handle(
        prepared.state,
        Report::Staged(Ok(vec!["/usr/local/bin/console".to_string()])),
      );
      assert!(
        matches!(complete.state, State::Finished(Ok(written)) if written == ["/usr/local/bin/console"])
      );
    }

    Ok(())
  }

  #[test]
  fn no_builds_finish_without_preparing_or_staging() {
    let input = Input {
      programs: Programs::Compile,
      names: &[],
    };
    let Ok(empty) = ProgramStaging::initialize(&input, None);
    assert!(matches!(empty.state, State::Finished(Ok(ref written)) if written.is_empty()));
    assert!(empty.effect.is_none());

    let Ok(late) = ProgramStaging::handle(empty.state, Report::Prepared(Ok(Vec::new())));
    assert!(matches!(late.state, State::Finished(Ok(written)) if written.is_empty()));
    assert!(late.effect.is_none());
  }

  #[test]
  fn a_failed_build_cannot_stage_artifacts() -> Result<(), Unapplied> {
    let name = BuildName::parse("console")?;
    let names = [name];
    let Ok(first) = ProgramStaging::initialize(
      &Input {
        programs: Programs::Compile,
        names: &names,
      },
      None,
    );
    let Ok(failed) =
      ProgramStaging::handle(first.state, Report::Prepared(Err(Unapplied::CargoRefused)));

    assert!(failed.effect.is_none());
    assert!(matches!(
      failed.state,
      State::Finished(Err(Unapplied::CargoRefused))
    ));

    Ok(())
  }
}
