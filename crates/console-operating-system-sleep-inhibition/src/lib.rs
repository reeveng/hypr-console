//! Hold a local systemd inhibitor until the owning process releases it.
//! An installation blocks idle, sleep and shutdown. Playing music blocks
//! sleep alone so the display can still dim. Closing the pipe releases the
//! child process and its lock, including when the parent exits unexpectedly.

use console_core_never::Never;
use console_core_words::Words;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
pub use console_operating_system::Effect;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Words)]
pub enum InhibitReason {
  #[words(
    what = "shutdown:sleep:idle",
    who = "console apply",
    why = "installing the desktop"
  )]
  FromStopping,
  #[words(what = "sleep", who = "console music", why = "a song is playing")]
  FromSleeping,
  #[words(
    what = "sleep:idle",
    who = "console-deploy",
    why = "a deploy from another machine is under way"
  )]
  FromDeploying,
  #[words(
    what = "sleep:idle",
    who = "console-check",
    why = "the checks are being pressed from another machine"
  )]
  FromChecking,
}

#[derive(Debug)]
pub struct Staying {
  holding: Option<BoundToParent>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InhibitResult {
  Acquired(Staying),
  Failed(String),
}

impl Staying {
  pub fn new(holding: BoundToParent) -> Self {
    Self {
      holding: Some(holding),
    }
  }
}

impl PartialEq for Staying {
  fn eq(&self, _: &Self) -> bool {
    false
  }
}

impl Eq for Staying {}

pub trait Inhibitor {
  fn start(&mut self, command: &mut Command) -> std::io::Result<BoundToParent>;
}

pub struct LocalInhibitor;

impl LocalInhibitor {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Inhibitor for LocalInhibitor {
  fn start(&mut self, command: &mut Command) -> std::io::Result<BoundToParent> {
    alongside().run(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn inhibit<InhibitorService: Inhibitor>(
  kept: InhibitReason,
) -> impl Effect<InhibitResult, Never, InhibitorService> {
  move |inhibitor: &mut InhibitorService| {
    let Ok(mut asking) = Program::SystemdInhibit.command();
    let Ok(cat) = Program::Cat.name();
    let Ok(what) = kept.what();
    let Ok(who) = kept.who();
    let Ok(why) = kept.why();

    asking
      .args([
        &format!("--what={what}"),
        &format!("--who={who}"),
        &format!("--why={why}"),
        "--mode=block",
        cat,
      ])
      .stdin(Stdio::piped())
      .stdout(Stdio::null())
      .stderr(Stdio::null());

    Ok(match inhibitor.start(&mut asking) {
      Ok(holding) => InhibitResult::Acquired(Staying::new(holding)),
      Err(fault) => InhibitResult::Failed(format!(
        "the machine could not be asked to stay up ({fault}), so {why} will be interrupted \
             by a machine that stops underneath it"
      )),
    })
  }
}

impl Drop for Staying {
  fn drop(&mut self) {
    let mut holding = match self.holding.take() {
      Some(holding) => holding,
      None => return,
    };

    let Ok(writing) = holding.take_stdin();

    drop(writing);
  }
}

#[cfg(test)]
mod tests {
  use std::error::Error;

  use super::*;

  #[test]
  fn an_apply_is_kept_from_stopping_sleeping_and_going_idle() {
    let Ok(what) = InhibitReason::FromStopping.what();

    assert!(what.contains("shutdown"), "{what}");
    assert!(what.contains("sleep"), "{what}");
    assert!(what.contains("idle"), "{what}");
  }

  #[test]
  fn a_song_is_kept_from_sleeping_and_from_nothing_else() {
    let Ok(what) = InhibitReason::FromSleeping.what();

    assert_eq!(what, "sleep");
  }

  #[test]
  fn the_lid_is_left_to_whoever_shut_it() {
    let Ok(stopping) = InhibitReason::FromStopping.what();
    let Ok(sleeping) = InhibitReason::FromSleeping.what();

    assert!(!stopping.contains("lid"), "{stopping}");
    assert!(!sleeping.contains("lid"), "{sleeping}");
  }

  #[test]
  fn a_machine_that_cannot_be_asked_says_so_rather_than_failing() -> Result<(), Box<dyn Error>> {
    let Ok(taken) = taking_with("this-is-not-a-program-on-any-machine");

    let said = match taken {
      InhibitResult::Failed(said) => said,
      InhibitResult::Acquired(_) => {
        return Err(Box::from("a program that does not exist held a lock"));
      }
    };

    assert!(said.contains("stay up"), "{said}");

    Ok(())
  }

  fn taking_with(program: &str) -> Result<InhibitResult, Never> {
    let Ok(mut asking) = console_device_external_programs::command_for(program);
    asking.stdin(Stdio::piped());

    Ok(
      match console_operating_system::Effect::run(alongside(), &mut asking) {
        Ok(holding) => InhibitResult::Acquired(Staying {
          holding: Some(holding),
        }),
        Err(fault) => InhibitResult::Failed(format!(
          "the machine could not be asked to stay up ({fault}), so a song is playing will \
                 be interrupted by a machine that stops underneath it"
        )),
      },
    )
  }

  #[test]
  fn letting_go_ends_the_child_that_was_holding_it() -> Result<(), std::io::Error> {
    let Ok(mut asking) = Program::Cat.command();

    asking.stdin(Stdio::piped()).stdout(Stdio::null());

    let holding = console_operating_system::Effect::run(alongside(), &mut asking)?;

    let Ok(id) = holding.id();
    let staying = Staying {
      holding: Some(holding),
    };
    drop(staying);

    let metadata = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(format!("/proc/{id}/stat")),
    );

    match metadata {
      Ok(_) => {
        return Err(std::io::Error::other(
          "the child holding the lock outlived the lock",
        ));
      }
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    }

    Ok(())
  }
}
