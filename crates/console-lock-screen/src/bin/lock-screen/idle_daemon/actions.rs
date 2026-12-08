use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use console_compositor::{DispatchResult, DisplayPower};
use console_concurrency::{Latest, LatestValue, WorkerStopped};
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_lock_screen::idle::policy::Display;
use console_operating_system_linux::program_lifetime::{BoundToParent, alongside};
use console_operating_system_linux::program_runtime::commands::{CaptureBudget, capture_command};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

const ACTION_BUDGET: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 64 * 1024,
  stderr_bytes: 64 * 1024,
};

pub struct Actions {
  display: LatestValue<Display>,
  lock: Latest,
  suspend: Latest,
}

impl Actions {
  pub fn start() -> io::Result<Self> {
    let display = console_concurrency::HostWorkers::run(LatestValue::start(
      "idle-display".to_owned(),
      |next| report("changing the idle display state", show(next)),
    ))?;
    let lock =
      console_concurrency::HostWorkers::run(Latest::start("idle-lock".to_owned(), || {
        let Ok(mut command) = Program::Systemctl.command();
        command.args([
          "--user",
          "--no-block",
          "start",
          console_lock_screen::LOCK_SERVICE,
        ]);
        report("starting the session lock", run(command))
      }))?;
    let suspend =
      console_concurrency::HostWorkers::run(Latest::start("idle-suspend".to_owned(), || {
        let Ok(mut command) = Program::Systemctl.command();
        command.args([
          "--check-inhibitors=yes",
          "--no-ask-password",
          "--no-block",
          "suspend",
        ]);
        report("requesting automatic suspend", run(command))
      }))?;

    Ok(Self {
      display,
      lock,
      suspend,
    })
  }

  pub fn display(&mut self, next: Display) -> io::Result<()> {
    self
      .display
      .submit(next)
      .map_err(|WorkerStopped| io::Error::other("idle display worker stopped"))
  }

  pub fn lock(&self) -> io::Result<()> {
    schedule(&self.lock)
  }

  pub fn suspend(&self) -> io::Result<()> {
    schedule(&self.suspend)
  }

  pub fn close(self) -> Result<(), Never> {
    for result in [
      self.display.close(),
      self.lock.close(),
      self.suspend.close(),
    ] {
      match result {
        Ok(()) => {}
        Err(_worker_panicked) => {
          console_core_logging::warn!("An idle action worker stopped unexpectedly")
        }
      }
    }

    Ok(())
  }
}

fn schedule(worker: &Latest) -> io::Result<()> {
  worker
    .schedule()
    .map_err(|_stopped| io::Error::other("idle action worker stopped"))
}

fn report(action: &str, result: io::Result<()>) -> Result<(), Never> {
  match result {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("{action}: {fault}"),
  }

  Ok(())
}

fn show(next: Display) -> io::Result<()> {
  let treatment = match next {
    Display::On => "undim",
    Display::Dimmed => {
      display_power(DisplayPower::On)?;
      "dim"
    }
    Display::Off => {
      display_power(DisplayPower::Off)?;
      console_core_logging::info!("Idle display powered off");
      return Ok(());
    }
  };
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Brightness.command());
  command.arg(treatment);
  run(command)?;
  console_core_logging::info!("Idle display brightness action completed: {treatment}");
  Ok(())
}

fn display_power(power: DisplayPower) -> io::Result<()> {
  let Ok(outcome) = console_compositor::LocalCompositor::run(power.set());

  match outcome {
    DispatchResult::Success => Ok(()),
    DispatchResult::Failure(fault) => Err(io::Error::other(fault)),
  }
}

fn run(mut command: Command) -> io::Result<()> {
  command.stdin(Stdio::null());
  let output =
    console_operating_system_linux::Effect::run(capture_command(ACTION_BUDGET), &mut command)?;
  let status = output.status;

  match status.success().then_some(()) {
    Some(()) => Ok(()),
    None => {
      let detail = match std::str::from_utf8(&output.stderr) {
        Ok(text) => text.trim(),
        Err(_not_text) => "process diagnostics were not UTF-8",
      };

      Err(io::Error::other(format!("{status}: {detail}")))
    }
  }
}

pub struct SleepDelay {
  _child: BoundToParent,
  _input: std::process::ChildStdin,
  _output: std::process::ChildStdout,
}

impl SleepDelay {
  pub fn hold() -> io::Result<Self> {
    const WAIT: Timespec = Timespec {
      tv_sec: 2,
      tv_nsec: 0,
    };
    let Ok(mut command) = Program::SystemdInhibit.command();
    let Ok(cat) = Program::Cat.name();
    command
      .args([
        "--what=sleep",
        "--mode=delay",
        "--who=Console",
        "--why=Waiting for the session lock",
        cat,
      ])
      .stdin(Stdio::piped())
      .stdout(Stdio::piped());
    let mut child = console_operating_system_linux::Effect::run(alongside(), &mut command)?;
    let Ok(input_pipe) = child.take_stdin();
    let Ok(output_pipe) = child.take_stdout();
    let mut input =
      input_pipe.ok_or_else(|| io::Error::other("sleep inhibitor has no input pipe"))?;
    let mut output =
      output_pipe.ok_or_else(|| io::Error::other("sleep inhibitor has no output pipe"))?;

    input.write_all(b"1")?;
    let mut pending = [PollFd::new(&output, PollFlags::IN)];

    match poll(&mut pending, Some(&WAIT)) {
      Ok(0) => {
        return Err(io::Error::new(
          io::ErrorKind::TimedOut,
          "acquiring the sleep inhibitor",
        ));
      }
      Ok(_ready) => {}
      Err(fault) => return Err(io::Error::from(fault)),
    }

    let mut reply = [0];
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the preceding bounded poll ensures the private pipe has a byte or has closed, and this is its only reader"
      )
    )]
    output.read_exact(&mut reply)?;

    match reply {
      [b'1'] => Ok(Self {
        _child: child,
        _input: input,
        _output: output,
      }),
      [_invalid] => Err(io::Error::other(
        "sleep inhibitor returned an invalid acknowledgment",
      )),
    }
  }
}
