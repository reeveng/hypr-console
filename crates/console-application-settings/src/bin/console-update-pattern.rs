//! Approve Console updates with the lock screen’s credential controls.

use console_core_color::palette::Wearing;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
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
  request: &'a str,
  release: &'a str,
  title: &'static str,
  verb: &'static str,
  completed: &'static str,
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
        "Usage: {WHO} [--choose] RELEASE_TAG | --undo TARGET RELEASE | --choose-undo TARGET RELEASE"
      );
      return ExitCode::FAILURE;
    }
  };

  let result = approve(approval, selection);

  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      let message = fault.to_string();
      eprintln!("{WHO}: {message}");
      let ::core::result::Result::Ok(()) = notice(Notice {
        title: "Console update failed",
        message: &message,
      });
      ExitCode::FAILURE
    }
  }
}

fn selected(arguments: &[String]) -> Result<Option<(Approval<'_>, Selection)>, Never> {
  let (request, selection) = match arguments {
    [tag] => (Action::Install(tag), Selection::Pattern),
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
      request: tag,
      release: tag,
      title: "Install Console update",
      verb: "Install",
      completed: "Console update installed",
    },
    Action::Restore { target, label } => Approval {
      request: target,
      release: label,
      title: "Undo last update",
      verb: "Restore",
      completed: "Previous Console release restored",
    },
  };
  Ok(Some((approval, selection)))
}

enum Action<'a> {
  Install(&'a str),
  Restore { target: &'a str, label: &'a str },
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
  let outcome = iterate(first, |current| {
    Ok(match attempt(approval, current, &wearing) {
      Ok(Attempt::Finished) => Step::Halt(Ok(())),
      Ok(Attempt::Retry { method, feedback }) => Step::Again(dialog::Selection {
        preferred: Some(method),
        feedback: Some(feedback),
        ..current
      }),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?;
  outcome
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

#[must_use]
fn submit<'a, Dependency: console_program_lifetime::Children>(
  request: &'a str,
  proof: &'a Proof,
) -> impl console_program_lifetime::Effect<Output, DialogError, Dependency> + use<'a, Dependency>
{
  move |children: &mut Dependency| submit_with(request, proof, children)
}

fn submit_with(
  request: &str,
  proof: &Proof,
  children: &mut impl console_program_lifetime::Children,
) -> Result<Output, DialogError> {
  use console_program_lifetime::Effect;

  let Ok(updater) = InternalProgram::Update.path();
  let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
  let Ok(method) = proof.method();
  let (command, key) = match method {
    Method::Pattern => ("--install-with-pattern", None),
    Method::Fingerprint | Method::Password => {
      let Ok(key) = method.key();
      ("--install-with-approval", Some(key))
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
    Some(method_key) => writeln!(pipe, "{request}\n{method_key}\n{text}"),
    None => writeln!(pipe, "{request}\n{text}"),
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
