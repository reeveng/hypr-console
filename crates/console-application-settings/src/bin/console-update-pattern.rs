//! Approve Console updates with the lock screen’s credential controls.

use console_core_color::palette::Wearing;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::{
  InternalProgram, SYSTEM_UPGRADE_ARGUMENT, SYSTEM_UPGRADE_HELPER, SYSTEM_UPGRADE_REQUEST,
};
use console_core_iteration::reject::*;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_device_lock_configuration::{LocalPreferences, Method};
use console_panel_user_interface::ui::theme::{LocalPalette, worn};
use std::error::Error;
use std::path::Path;
use std::process::{ExitCode, Output, Stdio};

#[path = "console-update-pattern/dialog.rs"]
mod dialog;

use dialog::Proof;

const WHO: &str = "console-update-pattern";

type DialogError = Box<dyn Error>;

struct Notice<'a> {
  title: &'a str,
  message: &'a str,
}

#[derive(Clone, Copy)]
struct Approval<'a> {
  request: Request<'a>,
  release: &'a str,
  title: &'static str,
  verb: &'static str,
  completed: &'static str,
}

#[derive(Clone, Copy)]
enum Request<'a> {
  Release(&'a str),
  SystemUpgrade,
}

enum Selection {
  Pattern,
  Choose,
}

impl Proof {
  fn text(&self) -> Result<&str, DialogError> {
    match self {
      Self::Pattern(secret) => {
        let Ok(text) = secret.as_str();
        Ok(text)
      }
      Self::Password(secret) => {
        let text = secret.text()?;
        Ok(text)
      }
      Self::Fingerprint => Ok(""),
    }
  }
}

enum Attempt {
  Finished,
  Retry {
    method: Method,
    feedback: &'static str,
  },
}

fn main() -> ExitCode {
  let Ok(arguments) = console_application_settings::command::arguments(std::env::args());
  let Ok(parsed) = selected(&arguments);
  let Ok(code) = run(parsed);

  code
}

fn run(parsed: Option<(Approval<'_>, Selection)>) -> Result<ExitCode, Never> {
  let (approval, selection) = match parsed {
    Some(request) => request,
    None => {
      eprintln!(
        "Usage: {WHO} [--choose] RELEASE_TAG | --undo TARGET RELEASE | --choose-undo TARGET RELEASE | --system-upgrade"
      );

      return Ok(ExitCode::FAILURE);
    }
  };
  let result = approve(approval, selection);

  finish(approval, result)
}

fn finish(approval: Approval<'_>, result: Result<(), DialogError>) -> Result<ExitCode, Never> {
  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      let Ok(code) = failed(approval, fault);

      code
    }
  })
}

fn failed(approval: Approval<'_>, fault: DialogError) -> Result<ExitCode, Never> {
  let message = fault.to_string();
  let title = match approval.request {
    Request::SystemUpgrade => "System upgrade failed",
    Request::Release(_) => "Console update failed",
  };
  eprintln!("{WHO}: {message}");
  let Ok(()) = notice(Notice {
    title,
    message: &message,
  });

  Ok(ExitCode::FAILURE)
}

struct Flagged<'a> {
  flag: &'a str,
  tag: &'a str,
}

struct RestoreWords<'a> {
  flag: &'a str,
  target: &'a str,
  label: &'a str,
}

fn selected(arguments: &[String]) -> Result<Option<(Approval<'_>, Selection)>, Never> {
  let Ok(chosen) = chosen_action(arguments);
  let (request, selection) = match chosen {
    Some(pair) => pair,
    None => return Ok(None),
  };
  let Ok(approval) = approval_for(request);

  Ok(Some((approval, selection)))
}

fn chosen_action(arguments: &[String]) -> Result<Option<(Action<'_>, Selection)>, Never> {
  match arguments {
    [tag] => one_argument(tag),
    [flag, tag] => choose_install(Flagged { flag, tag }),
    [flag, target, label] => choose_restore(RestoreWords {
      flag,
      target,
      label,
    }),
    _other => Ok(None),
  }
}

fn one_argument(tag: &str) -> Result<Option<(Action<'_>, Selection)>, Never> {
  Ok(Some(match tag {
    "--system-upgrade" => (Action::SystemUpgrade, Selection::Pattern),
    _other => (Action::Install(tag), Selection::Pattern),
  }))
}

fn choose_install(words: Flagged<'_>) -> Result<Option<(Action<'_>, Selection)>, Never> {
  Ok(match words.flag {
    "--choose" => Some((Action::Install(words.tag), Selection::Choose)),
    _other => None,
  })
}

fn choose_restore(words: RestoreWords<'_>) -> Result<Option<(Action<'_>, Selection)>, Never> {
  Ok(match words.flag {
    "--undo" => Some((
      Action::Restore {
        target: words.target,
        label: words.label,
      },
      Selection::Pattern,
    )),
    "--choose-undo" => Some((
      Action::Restore {
        target: words.target,
        label: words.label,
      },
      Selection::Choose,
    )),
    _other => None,
  })
}

fn approval_for(request: Action<'_>) -> Result<Approval<'_>, Never> {
  Ok(match request {
    Action::Install(tag) => Approval {
      request: Request::Release(tag),
      release: tag,
      title: "Install Console update",
      verb: "Install",
      completed: "Console update installed",
    },
    Action::Restore { target, label } => Approval {
      request: Request::Release(target),
      release: label,
      title: "Undo last update",
      verb: "Restore",
      completed: "Previous Console release restored",
    },
    Action::SystemUpgrade => Approval {
      request: Request::SystemUpgrade,
      release: "All system repository packages",
      title: "Upgrade system packages",
      verb: "Upgrade",
      completed: "System packages are up to date",
    },
  })
}

enum Action<'a> {
  Install(&'a str),
  Restore { target: &'a str, label: &'a str },
  SystemUpgrade,
}

fn approve(approval: Approval<'_>, selection: Selection) -> Result<(), DialogError> {
  let methods = methods_for(selection)?;
  let wearing = LocalPalette::run(worn())?;
  let Ok(preferred) = LocalPreferences::run(console_device_lock_configuration::preferred());
  let first = dialog::Selection {
    methods: &methods,
    preferred,
    feedback: None,
  };
  let turned = iterate(first, |current| attempt_step(approval, current, &wearing))?;

  turned
}

fn methods_for(selection: Selection) -> Result<Vec<Method>, DialogError> {
  match selection {
    Selection::Pattern => Ok(vec![Method::Pattern]),
    Selection::Choose => available_methods(),
  }
}

fn attempt_step<'a>(
  approval: Approval<'_>,
  current: dialog::Selection<'a>,
  wearing: &Wearing,
) -> Result<Step<dialog::Selection<'a>, Result<(), DialogError>>, Never> {
  Ok(match attempt(approval, current, wearing) {
    Ok(Attempt::Finished) => Step::Halt(Ok(())),
    Ok(Attempt::Retry { method, feedback }) => Step::Again(dialog::Selection {
      preferred: Some(method),
      feedback: Some(feedback),
      ..current
    }),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

fn available_methods() -> Result<Vec<Method>, DialogError> {
  use console_program_lifetime::Effect;

  let Ok(updater) = InternalProgram::Update.path();
  let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
  let output = console_program_lifetime::capture_output().run(sudo.args([
    "-n",
    "--",
    updater,
    "--approval-status",
  ]))?;

  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(DialogError::from(
        "Could not check which update approval methods are available",
      ));
    }
  }

  let reported = std::str::from_utf8(&output.stdout)?;
  Ok(
    Method::ALL
      .into_iter()
      .reject(|method| {
        let Ok(key) = method.key();
        !reported.lines().any(|line| line == key)
      })
      .collect(),
  )
}

fn attempt(
  approval: Approval<'_>,
  selection: dialog::Selection<'_>,
  wearing: &Wearing,
) -> Result<Attempt, DialogError> {
  let entered = dialog::prompt(approval, selection, wearing)?;
  let proof = match entered {
    Some(proof) => proof,
    None => return Ok(Attempt::Finished),
  };

  match &proof {
    Proof::Fingerprint => {
      let Ok(()) = notice(Notice {
        title: approval.title,
        message: "Touch the fingerprint reader",
      });
    }
    Proof::Password(_) | Proof::Pattern(_) => {}
  }

  submit_result(approval, &proof)
}

fn submit_result(approval: Approval<'_>, proof: &Proof) -> Result<Attempt, DialogError> {
  let result = console_program_lifetime::LocalChildren::run(submit(approval.request, proof))?;

  match result.status.code() {
    Some(0) => finished_install(approval),
    Some(_) | None => retry_or_fail(proof, &result),
  }
}

fn finished_install(approval: Approval<'_>) -> Result<Attempt, DialogError> {
  let Ok(()) = notice(Notice {
    title: approval.completed,
    message: approval.release,
  });

  Ok(Attempt::Finished)
}

fn retry_or_fail(proof: &Proof, result: &Output) -> Result<Attempt, DialogError> {
  let stderr = std::str::from_utf8(&result.stderr)?;
  let message = match stderr.trim().lines().last() {
    Some(line) => line,
    None => "The installer stopped.",
  };
  let reason = match message.strip_prefix("console-update: ") {
    Some(reason) => reason,
    None => message,
  };

  feedback_for(proof, reason)
}

fn feedback_for(proof: &Proof, reason: &str) -> Result<Attempt, DialogError> {
  let feedback = match reason {
    "administrator authentication was not accepted" => {
      "Authentication was not accepted. Try again."
    }
    "the update pattern did not match" => "Pattern did not match. Try again.",
    "wait a few seconds before trying the update pattern again" => {
      "Wait a few seconds, then try again."
    }
    _other => return Err(DialogError::from(reason.to_owned())),
  };
  let Ok(method) = proof.method();

  Ok(Attempt::Retry { method, feedback })
}

#[must_use = "this effect does nothing until it is run"]
fn submit<'a, Dependency: console_program_lifetime::Children>(
  request: Request<'a>,
  proof: &'a Proof,
) -> impl console_program_lifetime::Effect<Output, DialogError, Dependency> + use<'a, Dependency>
{
  move |children: &mut Dependency| submit_with(request, proof, children)
}

struct Launch<'a> {
  updater: &'a str,
  command: &'a str,
  target: &'a str,
  key: Option<&'a str>,
}

fn submit_with(
  request: Request<'_>,
  proof: &Proof,
  children: &mut impl console_program_lifetime::Children,
) -> Result<Output, DialogError> {
  use console_program_lifetime::Effect;

  let plan = launch_plan(request, proof)?;
  let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
  sudo
    .args(["-n", "--", plan.updater, plan.command])
    .stdin(Stdio::piped())
    .stderr(Stdio::piped());
  let mut child = console_program_lifetime::let_go().run(&mut sudo)?;
  let text = proof.text()?;
  let Ok(held) = child.take_stdin();
  let mut pipe = held.ok_or("the installer did not open an input pipe")?;
  let sent = write_proof(&mut pipe, &plan, text);
  drop(pipe);

  waited(child, children, sent)
}

fn launch_plan<'a>(request: Request<'a>, proof: &'a Proof) -> Result<Launch<'a>, DialogError> {
  let Ok(release_updater) = InternalProgram::Update.path();
  let Ok(method) = proof.method();

  match (request, method) {
    (Request::SystemUpgrade, Method::Pattern) => Ok(Launch {
      updater: SYSTEM_UPGRADE_HELPER,
      command: SYSTEM_UPGRADE_ARGUMENT,
      target: SYSTEM_UPGRADE_REQUEST,
      key: None,
    }),
    (Request::SystemUpgrade, Method::Fingerprint | Method::Password) => Err(DialogError::from(
      "System upgrades require the enrolled pattern",
    )),
    (Request::Release(target), Method::Pattern) => Ok(Launch {
      updater: release_updater,
      command: "--install-with-pattern",
      target,
      key: None,
    }),
    (Request::Release(target), Method::Fingerprint | Method::Password) => {
      let Ok(key) = method.key();

      Ok(Launch {
        updater: release_updater,
        command: "--install-with-approval",
        target,
        key: Some(key),
      })
    }
  }
}

fn waited(
  child: console_program_lifetime::Detached,
  children: &mut impl console_program_lifetime::Children,
  sent: std::io::Result<()>,
) -> Result<Output, DialogError> {
  use console_program_lifetime::Effect;

  let result = child.wait_with_output().run(children)?;
  accept_sent(sent, &result)?;

  Ok(result)
}

fn write_proof(
  pipe: &mut impl std::io::Write,
  plan: &Launch<'_>,
  text: &str,
) -> std::io::Result<()> {
  match plan.key {
    Some(method_key) => writeln!(pipe, "{}\n{method_key}\n{text}", plan.target),
    None => writeln!(pipe, "{}\n{text}", plan.target),
  }
}

fn accept_sent(sent: std::io::Result<()>, result: &Output) -> Result<(), DialogError> {
  match result.status.code() {
    Some(0) => {
      sent?;

      Ok(())
    }
    Some(_) | None => Ok(()),
  }
}

fn notice(
  Notice { title, message }: Notice<'_>,
) -> ::core::result::Result<(), ::console_core_never::Never> {
  let Ok(mut notify) =
    console_notifications_client::delivery::Options::default().command(title, Some(message));
  let _status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut notify);
  ::core::result::Result::Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn system_updates_only_accept_the_pattern_and_no_package_arguments() {
    let flag = "--system-upgrade".to_owned();
    let Ok(selected_action) = selected(std::slice::from_ref(&flag));
    assert!(matches!(
      selected_action,
      Some((
        Approval {
          request: Request::SystemUpgrade,
          ..
        },
        Selection::Pattern
      ))
    ));
    assert!(matches!(selected(&[flag, "extra".to_owned()]), Ok(None)));
  }
}
