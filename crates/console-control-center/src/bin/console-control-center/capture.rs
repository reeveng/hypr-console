use std::io::{self, Write};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::thread::Builder;

use console_core_external_programs::Program;
use console_core_geometry::Rectangle;
use console_core_internal_programs::{
  CLIPBOARD_COPY_TEXT, InternalProgram, InternalPrograms, LocalInternalPrograms,
};
use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system::program_runtime::commands::{
  CaptureBudget, capture_command, command_status,
};
use console_operating_system::{Effect, screen_capture};
use console_program_lifetime::{Detached, LocalChildren, let_go, threads};

const OCR_LANGUAGES: &str = "eng+nld+fra";
const OCR_BUDGET: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 4 * 1024 * 1024,
  stderr_bytes: 256 * 1024,
};

pub(super) enum Request {
  Text(Rectangle<i64>),
  Screenshot(Option<Rectangle<i64>>),
}

pub(super) trait Services {
  fn pictures(&mut self) -> &mut impl screen_capture::Service;

  fn clipboard(&mut self) -> &mut impl InternalPrograms;

  fn spawn(&mut self, command: &mut Command) -> io::Result<Detached>;

  fn wait(&mut self, child: &mut Detached) -> io::Result<ExitStatus>;

  fn read_text(&mut self, command: &mut Command) -> io::Result<Output>;

  fn say(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

pub(super) struct Local {
  pictures: screen_capture::Local,
  clipboard: LocalInternalPrograms,
  children: LocalChildren,
}

impl Default for Local {
  fn default() -> Self {
    Self {
      pictures: screen_capture::Local,
      clipboard: LocalInternalPrograms,
      children: LocalChildren,
    }
  }
}

impl Services for Local {
  fn pictures(&mut self) -> &mut impl screen_capture::Service {
    &mut self.pictures
  }

  fn clipboard(&mut self) -> &mut impl InternalPrograms {
    &mut self.clipboard
  }

  fn spawn(&mut self, command: &mut Command) -> io::Result<Detached> {
    let_go().run(command)
  }

  fn wait(&mut self, child: &mut Detached) -> io::Result<ExitStatus> {
    child.wait().run(&mut self.children)
  }

  fn read_text(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_command(OCR_BUDGET).run(command)
  }

  fn say(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    command_status(Duration::from_secs(10)).run(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn worker<Host: Services + Send + 'static, Threads: threads::ThreadService>(
  mut host: Host,
) -> impl Effect<SyncSender<Request>, io::Error, Threads> {
  move |threads: &mut Threads| {
    let (send, receive) = mpsc::sync_channel(0);
    let builder = Builder::new().name("screen-capture".to_string());
    let thread = threads::spawn(builder, move || {
      #[cfg_attr(
        dylint_lib = "explicit055_no_unbounded_loop",
        expect(
          explicit055_no_unbounded_loop,
          reason = "the receiver keeps capture available throughout the session and stops when Control Center drops its sole sender"
        )
      )]
      for request in receive {
        let Ok(()) = finish(request, &mut host);
      }
    })
    .run(threads)?;
    let Ok(()) = threads::let_go(thread);
    Ok(send)
  }
}

fn finish(request: Request, host: &mut impl Services) -> Result<(), Never> {
  match request {
    Request::Text(region) => finish_text(region, host),
    Request::Screenshot(region) => finish_screenshot(region, host),
  }
}

fn finish_text(region: Rectangle<i64>, host: &mut impl Services) -> Result<(), Never> {
  match capture(region, host) {
    Ok(Captured::Copied) => notify("Text copied to clipboard").run(host),
    Ok(Captured::Empty) => notify("No text found in the selection").run(host),
    Err(fault) => {
      console_core_logging::warn!("text capture: {fault}");
      notify("Couldn’t capture text").run(host)
    }
  }
}

fn finish_screenshot(
  region: Option<Rectangle<i64>>,
  host: &mut impl Services,
) -> Result<(), Never> {
  match screen_capture::screenshot(region).run(host.pictures()) {
    Ok(shot) => match shot.announce().run(host.pictures()) {
      Ok(()) => Ok(()),
      Err(fault) => {
        console_core_logging::warn!("couldn’t announce screenshot: {fault}");
        notify("Screenshot saved to Pictures").run(host)
      }
    },
    Err(fault) => {
      console_core_logging::warn!("screenshot: {fault}");
      notify("Couldn’t save screenshot").run(host)
    }
  }
}

enum Captured {
  Copied,
  Empty,
}

fn capture(region: Rectangle<i64>, host: &mut impl Services) -> io::Result<Captured> {
  let text = recognize(region, host)?;
  let trimmed = text.trim_end();

  match trimmed.as_bytes() {
    [] => return Ok(Captured::Empty),
    [_, ..] => {}
  }

  copy(trimmed, host)?;
  Ok(Captured::Copied)
}

fn recognize(region: Rectangle<i64>, host: &mut impl Services) -> io::Result<String> {
  let mut grim = screen_capture::stream(region).run(host.pictures())?;
  let Ok(picture) = grim.take_stdout();
  let Ok(mut reading) = Program::Tesseract.command();

  match picture {
    Some(stream) => {
      reading.stdin(stream);
    }
    None => return missing_image(&mut grim, host),
  }

  reading.args(["stdin", "stdout", "--psm", "6", "-l", OCR_LANGUAGES]);
  let text = host.read_text(&mut reading);
  drop(reading);
  let grabbed = host.wait(&mut grim);
  recognized(text, grabbed)
}

fn missing_image(grim: &mut Detached, host: &mut impl Services) -> io::Result<String> {
  match host.wait(grim) {
    Ok(_reaped) => {}
    Err(fault) => {
      console_core_logging::warn!("waiting for grim after missing image stream: {fault}");
    }
  }

  Err(io::Error::other("grim opened no image stream"))
}

fn recognized(text: io::Result<Output>, grabbed: io::Result<ExitStatus>) -> io::Result<String> {
  let output = text.map_err(|fault| io::Error::other(format!("tesseract: {fault}")))?;
  let image = grabbed?;
  check_status("grim", image)?;
  check_status("tesseract", output.status)?;
  String::from_utf8(output.stdout).map_err(io::Error::other)
}

fn copy(text: &str, host: &mut impl Services) -> io::Result<()> {
  let Ok(mut copying) = InternalProgram::Clipboard.command().run(host.clipboard());
  copying
    .arg(CLIPBOARD_COPY_TEXT.spelling)
    .stdin(Stdio::piped());
  let mut clipboard = host.spawn(&mut copying)?;
  let Ok(input) = clipboard.take_stdin();
  let written = match input {
    Some(mut input_2) => input_2.write_all(text.as_bytes()),
    None => Err(io::Error::other("clipboard opened no text stream")),
  };
  let status = host.wait(&mut clipboard)?;
  written?;

  check_status("clipboard copy", status)
}

fn check_status(program: &str, status: ExitStatus) -> io::Result<()> {
  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!("{program} exited with {status}"))),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn notify<Host: Services>(message: &str) -> impl Effect<(), Never, Host> {
  move |host: &mut Host| notify_with(message, host)
}

fn notify_with(message: &str, host: &mut impl Services) -> Result<(), Never> {
  let options = console_notifications_client::delivery::Options {
    app_name: Some("Console"),
    expire_ms: Some(2500),
    ..Default::default()
  };
  let Ok(mut saying) = options.command(message, None);
  saying.stdin(Stdio::null());
  let result = host.say(&mut saying);

  match result {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => {
        console_core_logging::warn!("screen capture notification exited with {status}")
      }
    },
    Err(fault) => console_core_logging::warn!("screen capture notification: {fault}"),
  }

  Ok(())
}
