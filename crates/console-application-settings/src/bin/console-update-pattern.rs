//! Approve Console updates with the lock screen’s credential controls.

use console_core_color::palette::Wearing;
use console_core_external_programs::Program;
use console_core_internal_programs::{
  InternalProgram, SYSTEM_UPGRADE_ARGUMENT, SYSTEM_UPGRADE_HELPER, SYSTEM_UPGRADE_REQUEST,
};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_lock_screen::Method;
use console_panel_user_interface::ui::theme::{LocalPalette, worn};
use std::error::Error;
use std::io::Write;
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
  let arguments: Vec<_> = std::env::args().skip(1).collect();
  let Ok(parsed) = selected(&arguments);
  let (approval, selection) = match parsed {
    Some(request) => request,
    None => {
      eprintln!(
        "Usage: {WHO} [--choose] RELEASE_TAG | --undo TARGET RELEASE | --choose-undo TARGET RELEASE | --system-upgrade"
      );
      return ExitCode::FAILURE;
    }
  };

  let result = approve(approval, selection);

  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      let message = fault.to_string();
      let title = match approval.request {
        Request::SystemUpgrade => "System upgrade failed",
        Request::Release(_) => "Console update failed",
      };
      eprintln!("{WHO}: {message}");
      let ::core::result::Result::Ok(()) = notice(Notice {
        title,
        message: &message,
      });
      ExitCode::FAILURE
    }
  }
}

fn selected(arguments: &[String]) -> Result<Option<(Approval<'_>, Selection)>, Never> {
  let (request, selection) = match arguments {
    [tag] => match tag.as_str() {
      "--system-upgrade" => (Action::SystemUpgrade, Selection::Pattern),
      _ => (Action::Install(tag), Selection::Pattern),
    },
    [flag, tag] => match flag.as_str() {
      "--choose" => (Action::Install(tag), Selection::Choose),
      _ => return Ok(None),
    },
    [flag, target, label] => match flag.as_str() {
      "--undo" => (Action::Restore { target, label }, Selection::Pattern),
      "--choose-undo" => (Action::Restore { target, label }, Selection::Choose),
      _ => return Ok(None),
    },
    _ => return Ok(None),
  };
  let approval = match request {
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
  };
  Ok(Some((approval, selection)))
}

enum Action<'a> {
  Install(&'a str),
  Restore { target: &'a str, label: &'a str },
  SystemUpgrade,
}

fn approve(approval: Approval<'_>, selection: Selection) -> Result<(), DialogError> {
  let methods = match selection {
    Selection::Pattern => vec![Method::Pattern],
    Selection::Choose => available_methods()?,
  };
  let wearing = LocalPalette::run(worn())?;
  let Ok(preferred) =
    console_lock_screen::LocalPreferences::run(console_lock_screen::preferred());
  let first = dialog::Selection {
    methods: &methods,
    preferred,
    feedback: None,
  };

  iterate(first, |current| {
    Ok(match attempt(approval, current, &wearing) {
      Ok(Attempt::Finished) => Step::Halt(Ok(())),
      Ok(Attempt::Retry { method, feedback }) => Step::Again(dialog::Selection {
        preferred: Some(method),
        feedback: Some(feedback),
        ..current
      }),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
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
      .filter(|method| {
        let Ok(key) = method.key();
        reported.lines().any(|line| line == key)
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
    Some(0) => {
      let Ok(()) = notice(Notice {
        title: approval.completed,
        message: approval.release,
      });
      return Ok(Attempt::Finished);
    }
    Some(_) | None => {}
  }

  let stderr = std::str::from_utf8(&result.stderr)?;
  let message = match stderr.trim().lines().last() {
    Some(line) => line,
    None => "The installer stopped.",
  };
  let reason = match message.strip_prefix("console-update: ") {
    Some(reason) => reason,
    None => message,
  };

  let feedback = match reason {
    "administrator authentication was not accepted" => {
      "Authentication was not accepted. Try again."
    }
    "the update pattern did not match" => "Pattern did not match. Try again.",
    "wait a few seconds before trying the update pattern again" => {
      "Wait a few seconds, then try again."
    }
    _ => return Err(DialogError::from(reason.to_owned())),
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

fn submit_with(
  request: Request<'_>,
  proof: &Proof,
  children: &mut impl console_program_lifetime::Children,
) -> Result<Output, DialogError> {
  use console_program_lifetime::Effect;

  let Ok(release_updater) = InternalProgram::Update.path();
  let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
  let Ok(method) = proof.method();
  let (updater, command, target, key) = match (request, method) {
    (Request::SystemUpgrade, Method::Pattern) => (
      SYSTEM_UPGRADE_HELPER,
      SYSTEM_UPGRADE_ARGUMENT,
      SYSTEM_UPGRADE_REQUEST,
      None,
    ),
    (Request::SystemUpgrade, Method::Fingerprint | Method::Password) => {
      return Err(DialogError::from(
        "System upgrades require the enrolled pattern",
      ));
    }
    (Request::Release(target), Method::Pattern) => {
      (release_updater, "--install-with-pattern", target, None)
    }
    (Request::Release(target), Method::Fingerprint | Method::Password) => {
      let Ok(key) = method.key();
      (
        release_updater,
        "--install-with-approval",
        target,
        Some(key),
      )
    }
  };
  sudo
    .args(["-n", "--", updater, command])
    .stdin(Stdio::piped())
    .stderr(Stdio::piped());
  let mut child = console_program_lifetime::let_go().run(&mut sudo)?;
  let text = proof.text()?;
  let Ok(held) = child.take_stdin();
  let mut pipe = held.ok_or("the installer did not open an input pipe")?;
  let sent = match key {
    Some(method_key) => writeln!(pipe, "{target}\n{method_key}\n{text}"),
    None => writeln!(pipe, "{target}\n{text}"),
  };
  drop(pipe);
  let result = child.wait_with_output().run(children)?;

  match result.status.code() {
    Some(0) => {
      sent?;
    }
    Some(_) | None => {}
  }

  Ok(result)
}

fn notice(
  Notice { title, message }: Notice<'_>,
) -> ::core::result::Result<(), ::console_core_never::Never> {
  let Ok(mut notify) =
    console_notifications::delivery::Options::default().command(title, Some(message));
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
