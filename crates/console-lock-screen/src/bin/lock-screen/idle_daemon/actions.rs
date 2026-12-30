use console_core_time::Duration;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

use console_compositor::{DispatchResult, DisplayPower};
use console_concurrency::{Latest, LatestValue, WorkerStopped};
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_core_parallel_execution::Workers;
use console_lock_screen::idle::policy::Display;
use console_operating_system::Effect;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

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

pub(super) trait Commands: Clone + Send + 'static {
  fn display(&mut self, next: Display) -> io::Result<()>;

  fn lock(&mut self) -> io::Result<()>;

  fn suspend(&mut self) -> io::Result<()>;
}

#[derive(Clone, Copy)]
pub(super) struct LocalCommands;

impl Commands for LocalCommands {
  fn display(&mut self, next: Display) -> io::Result<()> {
    show(next)
  }

  fn lock(&mut self) -> io::Result<()> {
    let Ok(mut command) = Program::Systemctl.command();
    command.args([
      "--user",
      "--no-block",
      "start",
      console_lock_screen::LOCK_SERVICE,
    ]);

    run(command)
  }

  fn suspend(&mut self) -> io::Result<()> {
    use console_operating_system::recovery::{self, Reason};
    let Ok(()) = recovery::best_effort(Reason::Sleep, Duration::from_secs(2));
    let Ok(command) = idle_sleep();
    run(command)
  }
}

fn idle_sleep() -> Result<Command, Never> {
  let Ok(mut command) = Program::Systemctl.command();
  command.args([
    "--check-inhibitors=yes",
    "--no-ask-password",
    "--no-block",
    "sleep",
  ]);
  Ok(command)
}

impl Actions {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn start<Threads: Workers, Programs: Commands>()
  -> impl Effect<Self, Threads::StartError, (Threads, Programs)> {
    |(workers, programs): &mut (Threads, Programs)| Self::start_with(workers, programs)
  }

  fn start_with<Dependency: Workers>(
    workers: &mut Dependency,
    programs: &impl Commands,
  ) -> Result<Self, Dependency::StartError> {
    let mut display_commands = programs.clone();
    let display = LatestValue::start("idle-display".to_owned(), move |next| {
      report(
        "changing the idle display state",
        display_commands.display(next),
      )
    })
    .run(workers)?;
    let mut lock_commands = programs.clone();
    let lock = Latest::start("idle-lock".to_owned(), move || {
      report("starting the session lock", lock_commands.lock())
    })
    .run(workers)?;
    let mut suspend_commands = programs.clone();
    let suspend = Latest::start("idle-suspend".to_owned(), move || {
      report("requesting automatic suspend", suspend_commands.suspend())
    })
    .run(workers)?;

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
    Display::Dim => {
      display_power(DisplayPower::On)?;
      "dim"
    }
    Display::Off => {
      display_power(DisplayPower::Off)?;
      console_core_logging::info!("Idle display powered off");
      return Ok(());
    }
  };
  show_treatment(treatment)
}

fn show_treatment(treatment: &str) -> io::Result<()> {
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
    console_operating_system::Effect::run(capture_command(ACTION_BUDGET), &mut command)?;
  let status = output.status;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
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
    let mut child = console_operating_system::Effect::run(alongside(), &mut command)?;
    let Ok(input_pipe) = child.take_stdin();
    let Ok(output_pipe) = child.take_stdout();
    let mut input =
      input_pipe.ok_or_else(|| io::Error::other("sleep inhibitor has no input pipe"))?;
    let mut output =
      output_pipe.ok_or_else(|| io::Error::other("sleep inhibitor has no output pipe"))?;

    Self::handshake(&mut input, &mut output)?;
    Ok(Self {
      _child: child,
      _input: input,
      _output: output,
    })
  }

  fn handshake(
    input: &mut std::process::ChildStdin,
    output: &mut std::process::ChildStdout,
  ) -> io::Result<()> {
    input.write_all(b"1")?;
    Self::wait_for_acknowledgment(output)?;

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
      [b'1'] => Ok(()),
      [_invalid] => Err(io::Error::other(
        "sleep inhibitor returned an invalid acknowledgment",
      )),
    }
  }

  fn wait_for_acknowledgment(output: &std::process::ChildStdout) -> io::Result<()> {
    const WAIT: console_core_time::Duration = console_core_time::Duration::new(2, 0);
    let mut pending = [WatchSource::from((output, Conditions::READABLE))];

    match wait_sources(&mut pending, Some(&WAIT)) {
      Ok(0) => {
        return Err(io::Error::new(
          io::ErrorKind::TimedOut,
          "acquiring the sleep inhibitor",
        ));
      }
      Ok(_ready) => {}
      Err(fault) => return Err(io::Error::from(fault)),
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use std::sync::mpsc::{SyncSender, sync_channel};

  use console_concurrency::HostWorkers;
  use console_core_number_conversion::index;

  use super::*;

  #[test]
  fn idle_uses_the_system_sleep_policy_and_respects_inhibitors() {
    let Ok(command) = idle_sleep();
    assert!(command.get_args().eq([
      "--check-inhibitors=yes",
      "--no-ask-password",
      "--no-block",
      "sleep",
    ]));
  }

  const WORKERS: u16 = 3;

  #[derive(Debug, PartialEq, Eq)]
  enum Requested {
    Display(Display),
    Lock,
    Suspend,
  }

  #[derive(Clone)]
  struct Recording(SyncSender<Requested>);

  impl Commands for Recording {
    fn display(&mut self, next: Display) -> io::Result<()> {
      self
        .0
        .try_send(Requested::Display(next))
        .map_err(io::Error::other)
    }

    fn lock(&mut self) -> io::Result<()> {
      self.0.try_send(Requested::Lock).map_err(io::Error::other)
    }

    fn suspend(&mut self) -> io::Result<()> {
      self
        .0
        .try_send(Requested::Suspend)
        .map_err(io::Error::other)
    }
  }

  #[test]
  fn queued_actions_reach_the_supplied_command_services() -> io::Result<()> {
    let Ok(capacity) = index(WORKERS);
    let (sent, received) = sync_channel(capacity);
    let mut actions = Actions::start().run(&mut (HostWorkers::default(), Recording(sent)))?;
    actions.display(Display::Dim)?;
    actions.lock()?;
    actions.suspend()?;
    let Ok(()) = actions.close();

    let observed: Vec<Requested> = received.try_iter().collect();
    assert_eq!(observed.len(), capacity);
    assert!(observed.contains(&Requested::Display(Display::Dim)));
    assert!(observed.contains(&Requested::Lock));
    assert!(observed.contains(&Requested::Suspend));

    Ok(())
  }
}
