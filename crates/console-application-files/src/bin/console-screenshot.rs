//! The full-screen shortcut used by the controller and keyboard.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus, Output, Stdio};

use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{Installed, Program, installed};
use console_core_never::Never;
use console_notifications::delivery::{Action, Options};
use console_operating_system_linux::{Effect, screen_capture};
use console_program_lifetime::{capture_output, wait_for_exit};

const SEND_KEY: &str = "send";
const SEND: Action<'static> = Action {
  key: SEND_KEY,
  label: "Send to device",
};

trait ScreenshotSharing {
  fn available(&mut self, device: Program) -> Result<Installed, Never>;

  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

struct LocalSharing;

impl ScreenshotSharing for LocalSharing {
  fn available(&mut self, device: Program) -> Result<Installed, Never> {
    let Ok(named) = device.name();
    LocalPrograms::run(installed(named))
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_output().run(command)
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }
}

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();

  match run(&arguments).run(&mut (screen_capture::Local, LocalSharing)) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("console-screenshot: {fault}");
      ExitCode::FAILURE
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run<Capture: screen_capture::Service, Sharing: ScreenshotSharing>(
  arguments: &[OsString],
) -> impl Effect<(), io::Error, (Capture, Sharing)> {
  move |(capture_service, sharing): &mut (Capture, Sharing)| match arguments {
    [] => capture(capture_service),
    [notice, path] => match notice.to_str() {
      Some("--notice-copied") => announce(
        Path::new(path),
        "Screenshot saved and copied to clipboard",
        sharing,
      ),
      Some("--notice-saved") => announce(
        Path::new(path),
        "Screenshot saved to Pictures. Clipboard unavailable.",
        sharing,
      ),
      Some(_) | None => Err(io::Error::other("invalid screenshot notice")),
    },
    [_] | [_, _, _, ..] => Err(io::Error::other("invalid screenshot arguments")),
  }
}

fn capture(service: &mut impl screen_capture::Service) -> io::Result<()> {
  let shot = screen_capture::screenshot(None).run(service)?;
  println!("{}", shot.path.display());

  match shot.announce().run(service) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("couldn’t announce screenshot: {fault}"),
  }

  Ok(())
}

fn announce(path: &Path, message: &str, sharing: &mut impl ScreenshotSharing) -> io::Result<()> {
  let Ok(installed) = sharing.available(Program::LocalSend);
  let action = match (path.is_absolute(), path.to_str(), installed) {
    (true, Some(_), Installed::Yes) => Some(SEND),
    _ => None,
  };
  let options = Options {
    app_name: Some("Console"),
    expire_ms: Some(10_000),
    ..Default::default()
  };
  let Ok(mut notice) = match action {
    Some(offered) => options.action_command(message, offered),
    None => options.command(message, None),
  };
  let answer = sharing.capture(notice.stdin(Stdio::null()))?;

  match answer.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(io::Error::other(format!(
        "notification exited with {}",
        answer.status
      )));
    }
  }

  let selected = std::str::from_utf8(&answer.stdout).map_err(io::Error::other)?;

  match (action, selected.trim()) {
    (Some(_), SEND_KEY) => share(path, sharing),
    (Some(_) | None, _) => Ok(()),
  }
}

fn share(path: &Path, sharing: &mut impl ScreenshotSharing) -> io::Result<()> {
  let Ok(program) = Program::LocalSend.name();
  let Ok(mut service) = Program::SystemdRun.command();
  service
    .args([
      "--user",
      "--quiet",
      "--collect",
      "--expand-environment=no",
      "--",
      program,
    ])
    .arg(path);
  let status = sharing.wait(&mut service)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
      let Ok(mut failed) = Options::default().command("Could not open LocalSend", None);
      let _posted = sharing.wait(&mut failed);
      Err(io::Error::other(format!(
        "LocalSend launch exited with {status}"
      )))
    }
  }
}
