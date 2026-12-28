//! The full-screen shortcut used by the controller and keyboard.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, ExitCode, ExitStatus, Output, Stdio};

use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{Installed, Program, installed};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_internal_programs::{
  CLIPBOARD_COPY_TEXT, InternalProgram, LocalInternalPrograms,
};
use console_core_never::Never;
use console_core_temporary_directories::{LocalTemporaryDirectories, private};
use console_core_time::Duration;
use console_notifications_client::delivery::{Action, Options};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system::{Effect, screen_capture};
use console_program_lifetime::{LocalChildren, capture_output, let_go, wait_for_exit};

#[path = "console-screenshot/private_image.rs"]
mod private_image;

const TEXT_STDOUT: u64 = 4 * 1024 * 1024;
const TEXT_STDERR: u64 = 256 * 1024;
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
  move |(capture_service, sharing): &mut (Capture, Sharing)| match arguments.split_first() {
    Some((word, rest)) => match word.to_str() {
      Some("area") => area(rest, capture_service),
      Some("text") => text(rest, capture_service),
      Some(_) | None => notice(arguments, capture_service, sharing),
    },
    None => capture(capture_service, None),
  }
}

fn notice<Capture: screen_capture::Service, Sharing: ScreenshotSharing>(
  arguments: &[OsString],
  capture_service: &mut Capture,
  sharing: &mut Sharing,
) -> io::Result<()> {
  match arguments {
    [] => capture(capture_service, None),
    [word, path] => noted(word, path, sharing),
    [_] | [_, _, _, ..] => Err(io::Error::other("invalid screenshot arguments")),
  }
}

fn noted(
  word: &OsString,
  path: &OsString,
  sharing: &mut impl ScreenshotSharing,
) -> io::Result<()> {
  match word.to_str() {
    Some("--share-image") => share(Path::new(path), sharing),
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
  }
}

fn area(words: &[OsString], service: &mut impl screen_capture::Service) -> io::Result<()> {
  let selected = region(words)?;

  capture(service, Some(selected))
}

fn text(words: &[OsString], service: &mut impl screen_capture::Service) -> io::Result<()> {
  let path = selection_file(words, service)?;
  let said = recognize(&path)?;

  publish(&said)
}

fn selection_file(
  words: &[OsString],
  service: &mut impl screen_capture::Service,
) -> io::Result<PathBuf> {
  let selected = region(words)?;
  let picture = screen_capture::png(Some(selected)).run(service)?;
  let folder = LocalTemporaryDirectories::run(private("console-text"))
    .map_err(|fault| io::Error::other(fault.to_string()))?;
  let path = folder.join("selection.png");
  let _stored = console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
    &path, &picture,
  ))
  .map_err(io::Error::other)?;

  Ok(path)
}

fn recognize(path: &Path) -> io::Result<String> {
  let Ok(mut reading) = Program::Tesseract.command();
  reading
    .arg(path)
    .args(["stdout", "--psm", "6", "-l", "eng+nld+fra"]);
  let read = capture_command(CaptureBudget {
    time: Duration::from_secs(30),
    stdout_bytes: TEXT_STDOUT,
    stderr_bytes: TEXT_STDERR,
  })
  .run(&mut reading)?;

  accepted(read)
}

fn accepted(read: Output) -> io::Result<String> {
  match read.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(io::Error::other(format!(
        "tesseract exited with {}",
        read.status
      )));
    }
  }

  let said = String::from_utf8(read.stdout).map_err(io::Error::other)?;
  let trimmed = said.trim_end();

  match trimmed.as_bytes() {
    [] => Err(io::Error::other("no text found in the selection")),
    [_, ..] => Ok(trimmed.to_string()),
  }
}

fn publish(said: &str) -> io::Result<()> {
  match copy_text(said) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("text capture clipboard: {fault}");
    }
  }

  println!("{said}");

  Ok(())
}

fn copy_text(said: &str) -> io::Result<()> {
  let Ok(mut copying) = LocalInternalPrograms::run(InternalProgram::Clipboard.command());
  copying
    .arg(CLIPBOARD_COPY_TEXT.spelling)
    .stdin(Stdio::piped());
  let mut clipboard = let_go().run(&mut copying)?;
  let Ok(input) = clipboard.take_stdin();
  let written = write_clipboard(input, said);
  let status = clipboard.wait().run(&mut LocalChildren)?;

  finish_copy(written, status)
}

fn write_clipboard(input: Option<ChildStdin>, said: &str) -> io::Result<()> {
  match input {
    Some(mut stream) => stream.write_all(said.as_bytes()),
    None => Err(io::Error::other("clipboard opened no text stream")),
  }
}

fn finish_copy(written: io::Result<()>, status: ExitStatus) -> io::Result<()> {
  let _written = written?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "clipboard copy exited with {status}"
    ))),
  }
}

struct Edges<'a> {
  left: &'a OsString,
  top: &'a OsString,
  across: &'a OsString,
  down: &'a OsString,
}

fn region(words: &[OsString]) -> io::Result<Rectangle<i64>> {
  let (x, y, width, height) = measured(words)?;

  Ok(Rectangle {
    origin: Point { x, y },
    size: Size { width, height },
  })
}

fn measured(words: &[OsString]) -> io::Result<(i64, i64, i64, i64)> {
  match words {
    [left, top, across, down] => corners(Edges {
      left,
      top,
      across,
      down,
    }),
    _ => Err(io::Error::other("area and text take X Y WIDTH HEIGHT")),
  }
}

fn corners(edges: Edges<'_>) -> io::Result<(i64, i64, i64, i64)> {
  let x = number(edges.left)?;
  let y = number(edges.top)?;
  let width = extent(edges.across)?;
  let height = extent(edges.down)?;

  Ok((x, y, width, height))
}

fn number(said: &OsString) -> io::Result<i64> {
  let text = match said.to_str() {
    Some(text) => text,
    None => return Err(io::Error::other("a selection edge is not text")),
  };

  text
    .parse()
    .map_err(|_| io::Error::other(format!("{text} is not a screen position")))
}

fn extent(said: &OsString) -> io::Result<i64> {
  let size = number(said)?;

  match size {
    1.. => Ok(size),
    _ => Err(io::Error::other("a selection needs a width and a height")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_selection_is_four_edges() -> io::Result<()> {
    let words = ["10", "20", "30", "40"]
      .into_iter()
      .map(OsString::from)
      .collect::<Vec<_>>();
    let selected = region(&words)?;

    assert_eq!(
      selected,
      Rectangle {
        origin: Point { x: 10, y: 20 },
        size: Size {
          width: 30,
          height: 40,
        },
      }
    );

    match region(&[]) {
      Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::Other),
      Ok(_) => return Err(io::Error::other("accepted an empty selection")),
    }

    Ok(())
  }
}

fn capture(
  service: &mut impl screen_capture::Service,
  region: Option<Rectangle<i64>>,
) -> io::Result<()> {
  let shot = screen_capture::screenshot(region).run(service)?;
  println!("{}", shot.path.display());

  match shot.announce().run(service) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("couldn’t announce screenshot: {fault}"),
  }

  Ok(())
}

fn announce(path: &Path, message: &str, sharing: &mut impl ScreenshotSharing) -> io::Result<()> {
  let Ok(installed) = sharing.available(Program::LocalSend);
  let Ok(action) = offered(path, installed);
  let answer = posted(message, action, sharing)?;

  chosen(path, action, &answer, sharing)
}

fn offered(path: &Path, installed: Installed) -> Result<Option<Action<'static>>, Never> {
  Ok(match (path.is_absolute(), path.to_str(), installed) {
    (true, Some(_), Installed::Yes) => Some(SEND),
    (true, Some(_), Installed::No)
    | (true, None, Installed::Yes | Installed::No)
    | (false, _, Installed::Yes | Installed::No) => None,
  })
}

fn posted(
  message: &str,
  action: Option<Action<'static>>,
  sharing: &mut impl ScreenshotSharing,
) -> io::Result<Output> {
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
    Some(0) => Ok(answer),
    Some(_) | None => Err(io::Error::other(format!(
      "notification exited with {}",
      answer.status
    ))),
  }
}

fn chosen(
  path: &Path,
  action: Option<Action<'static>>,
  answer: &Output,
  sharing: &mut impl ScreenshotSharing,
) -> io::Result<()> {
  let selected = std::str::from_utf8(&answer.stdout).map_err(io::Error::other)?;

  match (action, selected.trim()) {
    (Some(_), SEND_KEY) => share(path, sharing),
    (Some(_) | None, _) => Ok(()),
  }
}

fn share(path: &Path, sharing: &mut impl ScreenshotSharing) -> io::Result<()> {
  match private_image::send(path, sharing) {
    Ok(()) => Ok(()),
    Err(fault) => {
      let Ok(mut failed) = Options::default().command(
        "Could not share a private PNG. The original was not sent.",
        None,
      );
      let _posted = sharing.wait(&mut failed);
      Err(fault)
    }
  }
}

fn launch_sender(path: &Path, sharing: &mut impl ScreenshotSharing) -> io::Result<()> {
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
    Some(_) | None => Err(io::Error::other(format!(
      "LocalSend launch exited with {status}"
    ))),
  }
}
