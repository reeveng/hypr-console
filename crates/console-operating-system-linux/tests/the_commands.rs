//! The Linux command contract, including a child that cannot exit until its
//! progress callback opens a FIFO, and output larger than a pipe can hold.

use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system_linux::program_runtime::commands::{
  CaptureBudget, Invocation, Linux, Timing, capture_command,
};
use console_program_contract::{Command, ExitStatus};
use console_program_runtime::Effect;
use console_program_runtime::commands::{self, Launch, Reporter, Streams};
use console_waiting::{Outcome, Ready, Schedule, until};

type Failure = Box<dyn std::error::Error>;

#[test]
fn a_registered_external_command_is_provided_as_an_absolute_executable() -> Result<(), Failure> {
  let Ok(mut platform) = Linux::new(Timing::Inherited);
  let Ok(command) = Command::external(Program::Sh, &["-c", "printf provided"]);
  let invocation = commands::resolve(&command).run(&mut platform)?;

  assert!(invocation.program.is_absolute());
  assert_eq!(invocation.arguments, command.arguments);

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit082_no_built_shell_line",
  expect(
    explicit082_no_built_shell_line,
    reason = "the integration fixtures run explicitly chosen shell programs and pass the inputs as separate arguments"
  )
)]
fn shell(script: &str, arguments: &[String]) -> Result<Invocation, Never> {
  Ok(Invocation {
    program: PathBuf::from("/bin/sh"),
    arguments: [
      "-c".to_string(),
      script.to_string(),
      "command-test".to_string(),
    ]
    .into_iter()
    .chain(arguments.iter().cloned())
    .collect(),
  })
}

#[test]
fn a_failed_command_keeps_both_outputs_and_literal_arguments() -> Result<(), Failure> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let literal = "two words; $(not a command)".to_string();
  let Ok(invocation) = shell(
    "printf '%s\\n' \"$1\"; printf 'reason\\n' >&2; exit 7",
    std::slice::from_ref(&literal),
  );
  let completion =
    commands::run_invocation(&invocation, Streams::COLLECT, None).run(&mut platform)?;

  assert_eq!(completion.output, format!("{literal}\n"));
  assert_eq!(completion.error_output, "reason\n");
  assert_eq!(completion.status, ExitStatus::Failure(Some(7)));

  Ok(())
}

#[test]
fn raw_capture_checks_both_stream_budgets() -> io::Result<()> {
  let budget = CaptureBudget {
    time: Duration::from_secs(5),
    stdout_bytes: 4,
    stderr_bytes: 4,
  };
  let Ok(mut exact) = Program::Sh.command();
  exact.args(["-c", "printf '\\377abc'; printf note >&2"]);
  let output = Effect::run(capture_command(budget), &mut exact)?;

  assert_eq!(output.stdout, b"\xffabc");
  assert_eq!(output.stderr, b"note");

  for descriptor in ["1", "2"] {
    let Ok(mut too_much) = Program::Sh.command();
    too_much.args(["-c", "printf extra >&\"$1\"", "capture-budget", descriptor]);
    let result = Effect::run(capture_command(budget), &mut too_much);

    assert!(matches!(result, Err(fault) if fault.kind() == io::ErrorKind::InvalidData));
  }

  Ok(())
}

#[test]
fn closing_the_output_pipes_does_not_remove_the_child_deadline() {
  let Ok(mut command) = Program::Sh.command();
  command.args(["-c", "exec 1>&- 2>&-; exec sleep 5"]);
  let budget = CaptureBudget {
    time: Duration::from_millis(100),
    stdout_bytes: 1024,
    stderr_bytes: 1024,
  };
  let result = Effect::run(capture_command(budget), &mut command);

  assert!(matches!(result, Err(fault) if fault.kind() == io::ErrorKind::TimedOut));
}

#[test]
fn raw_capture_closes_owned_standard_input_before_waiting() -> io::Result<()> {
  let Ok(mut command) = Program::Sh.command();
  command
    .stdin(Stdio::piped())
    .args(["-c", "read -r ignored || printf done"]);
  let budget = CaptureBudget {
    time: Duration::from_secs(2),
    stdout_bytes: 64,
    stderr_bytes: 64,
  };
  let output = Effect::run(capture_command(budget), &mut command)?;

  assert_eq!(output.stdout, b"done");

  Ok(())
}

struct Progress {
  gate: PathBuf,
  opened: io::Result<()>,
  lines: Vec<String>,
}

impl Reporter for Progress {
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    allow(
      explicit040_no_torn_write,
      reason = "the gate is a FIFO: the child waits for bytes on that pipe and an atomic replacement would leave its reader blocked"
    )
  )]
  fn line(&mut self, line: &str) -> Result<(), Never> {
    match ::core::primitive::bool::then_some(line == "first\n", ()) {
      ::core::option::Option::Some(()) => self.opened = std::fs::write(&self.gate, b"continue\n"),
      ::core::option::Option::None => {}
    }

    self.lines.push(line.to_string());

    Ok(())
  }
}

#[test]
fn live_output_arrives_before_exit_and_stderr_is_drained_concurrently() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("command-progress"),
  )?;
  let gate = directory.join("gate");
  let gate_text = gate.to_str().ok_or("the fixture path is not UTF-8")?;
  let Ok(mut platform) = Linux::new(Timing::Background);
  let Ok(invocation) = shell(
    "mkfifo \"$1\"; printf 'first\\n'; IFS= read -r reply < \"$1\"; head -c 1048576 /dev/zero >&2; printf 'last'",
    &[gate_text.to_string()],
  );
  let mut progress = Progress {
    gate,
    opened: Ok(()),
    lines: Vec::new(),
  };
  let completion = commands::run_invocation(&invocation, Streams::COLLECT, Some(&mut progress))
    .run(&mut platform)?;
  progress.opened?;

  assert_eq!(progress.lines, vec!["first\n", "last"]);
  assert_eq!(completion.output, "first\nlast");
  assert_eq!(completion.error_output.len(), 1_048_576);
  assert_eq!(completion.status, ExitStatus::Success);
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_folder_tree(directory),
  )?;

  Ok(())
}

#[test]
fn a_background_launch_is_reaped_without_another_launch() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("command-reaping"),
  )?;
  let pid_file = directory.join("pid");
  let pid_path = pid_file.to_str().ok_or("the fixture path is not UTF-8")?;
  let Ok(invocation) = shell("printf '%s' $$ > \"$1\"", &[pid_path.to_string()]);
  let Ok(mut platform) = Linux::new(Timing::Background);

  commands::spawn_invocation(&invocation, Streams::QUIET, Launch::Background)
    .run(&mut platform)?;
  let schedule = Schedule::of(Duration::from_secs(5))?;
  let gone = console_waiting::clock::LiveClock::run(until(schedule, || {
    let pid = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&pid_file),
    ) {
      Ok(pid) => match pid.parse::<i32>() {
        Ok(pid_2) => rustix::process::Pid::from_raw(pid_2),
        Err(_not_fully_written) => None,
      },
      Err(_not_written_yet) => None,
    };

    Ok(match pid {
      Some(process) => match rustix::process::test_kill_process(process) {
        Err(rustix::io::Errno::SRCH) => Ready::Yes,
        Ok(()) => Ready::NotYet,
        Err(fault) => {
          console_core_logging::trace!("waiting for the child to be reaped: {fault}");

          Ready::NotYet
        }
      },
      None => Ready::NotYet,
    })
  }));

  assert_eq!(gone, Ok(Outcome::Happened));
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_folder_tree(directory),
  )?;

  Ok(())
}

#[test]
fn capture_finishes_while_a_descendant_still_holds_an_output_pipe() -> Result<(), Failure> {
  use rustix::event::{PollFd, PollFlags, Timespec, poll};
  use rustix::process::{Pid, PidfdFlags, pidfd_open};

  let Ok(invocation) = shell("sleep 3 & printf '%s' $!", &[]);
  let Ok(mut platform) = Linux::new(Timing::Background);
  let completion =
    commands::run_invocation(&invocation, Streams::COLLECT, None).run(&mut platform)?;
  let raw = completion.output.parse::<i32>()?;
  let descendant = Pid::from_raw(raw).ok_or("the shell did not report a child process")?;
  let descriptor = pidfd_open(descendant, PidfdFlags::empty())?;
  let mut watched = [PollFd::new(&descriptor, PollFlags::IN)];
  let now = Timespec {
    tv_sec: 0,
    tv_nsec: 0,
  };
  let exited = poll(&mut watched, Some(&now)).map(|count| {
    let Ok(measured) = console_core_number_conversion::fitted::<_, u32>(count);

    measured
  })?;

  assert_eq!(completion.status, ExitStatus::Success);
  assert_eq!(exited, 0, "the output waited for the descendant to exit");

  Ok(())
}

#[test]
fn the_text_contract_reports_non_utf8_output() -> Result<(), Failure> {
  let Ok(invocation) = shell("printf '\\377'", &[]);
  let Ok(mut platform) = Linux::new(Timing::Background);

  match commands::run_invocation(&invocation, Streams::COLLECT, None).run(&mut platform) {
    Ok(output) => return Err(Box::from(format!("accepted invalid UTF-8: {output:?}"))),
    Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::InvalidData),
  }

  Ok(())
}

#[test]
fn missing_programs_and_undrained_detached_pipes_are_errors() {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let invocation = Invocation {
    program: PathBuf::from("/no-such-command/program"),
    arguments: Vec::new(),
  };

  assert_eq!(
    commands::run_invocation(&invocation, Streams::COLLECT, None)
      .run(&mut platform)
      .map_err(|error| error.kind()),
    Err(io::ErrorKind::NotFound)
  );
  assert_eq!(
    commands::spawn_invocation(&invocation, Streams::COLLECT, Launch::Background)
      .run(&mut platform)
      .map_err(|error| error.kind()),
    Err(io::ErrorKind::InvalidInput)
  );
}
