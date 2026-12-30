use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::error::Error;
use std::io::{BufReader, Read};
use std::os::fd::OwnedFd;
use std::process::Stdio;

use console_core_bounded_reads::{Line, LineEnding};
use console_core_external_programs::Program;
use console_core_number_conversion::index;
use console_core_processes::pipe::{LocalPipes, TimedReadPipe};
use console_program_lifetime::{let_go, reap};
use console_waiting::clock::Clock;
use console_waiting::{Outcome, Ready, Schedule, until, until_handed};
use rustix::process::{Pid, Signal, WaitOptions, kill_process, waitpid};

use super::*;

const FIXTURE_OUTPUT_TIMEOUT: Duration = Duration::from_secs(5);

struct FixtureOutput {
  pipe: TimedReadPipe,
  clock: LiveClock,
}

impl Read for FixtureOutput {
  fn read(
    &mut self,
    buffer: &mut [u8],
  ) -> io::Result<console_core_application_programming_interface_compatibility::NativeSize> {
    let Ok(elapsed) = self.clock.elapsed();
    let remaining = FIXTURE_OUTPUT_TIMEOUT.within_limits_subtract(elapsed);

    match (buffer, remaining.is_zero()) {
      ([], _) => Ok(0),
      ([_, ..], true) => Err(io::Error::from(io::ErrorKind::TimedOut)),
      (target, false) => {
        let length = LocalPipes::run(self.pipe.read_some(target, remaining))?;
        let Ok(count) = index(length);

        Ok(count)
      }
    }
  }
}

pub(super) fn fixture_stdout(stdout: ChildStdout) -> io::Result<BufReader<impl Read>> {
  let pipe = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(stdout)))?;
  let Ok(clock) = LiveClock::started();

  Ok(BufReader::new(FixtureOutput { pipe, clock }))
}

fn process_of(id: u32) -> Result<Pid, Box<dyn Error>> {
  let raw = i32::try_from(id)?;
  let found = Pid::from_raw(raw).ok_or("the fixture did not give a process ID")?;

  Ok(found)
}

fn holding() -> Result<Command, Never> {
  let Ok(mut command) = Program::Sh.command();

  command
    .args(["-c", "exec sleep 600"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());

  Ok(command)
}

fn killed(id: u32) -> Result<(), Box<dyn Error>> {
  let process = process_of(id)?;
  kill_process(process, Signal::KILL)?;

  Ok(())
}

#[test]
fn dropping_it_ends_the_child() -> Result<(), Box<dyn Error>> {
  let Ok(mut command) = holding();
  let running = crate::Effect::run(alongside(), &mut command)?;
  let Ok(id) = running.id();
  let process = process_of(id)?;

  assert_eq!(
    process_presence(process),
    Ok(Still::Running),
    "it never started"
  );

  drop(running);

  assert_eq!(
    process_presence(process),
    Ok(Still::Ended),
    "the child outlived the thing holding it"
  );

  Ok(())
}

#[test]
fn stopping_by_exit_descriptor_also_requests_termination() -> Result<(), Box<dyn Error>> {
  use std::os::unix::process::ExitStatusExt;

  let Ok(mut command) = Program::Sleep.command();
  command.arg("600");
  let mut running = crate::Effect::run(alongside(), &mut command)?;
  let process = LocalSignals::run(running.exit_descriptor())?;
  LocalSignals::run(terminate_and_wait(process.as_fd(), Duration::from_secs(2)))?;
  let observed = LocalChildren::run(running.try_wait())?;
  let status = observed.ok_or("child still running")?;
  assert_eq!(status.signal(), Some(Signal::TERM.as_raw()));
  Ok(())
}

#[test]
fn a_scoped_child_can_be_terminated_and_reaped_before_drop() -> Result<(), Box<dyn Error>> {
  use std::os::unix::process::ExitStatusExt;

  let Ok(mut command) = Program::Sleep.command();
  command.arg("600");
  let mut running = crate::Effect::run(alongside(), &mut command)?;
  let Ok(id) = running.id();
  let status = super::LocalSignals::run(running.terminate_and_wait(Duration::from_secs(2)))?;

  assert_eq!(status.signal(), Some(Signal::TERM.as_raw()));
  let process = process_of(id)?;
  assert_eq!(process_presence(process), Ok(Still::Ended));

  Ok(())
}

#[test]
fn a_process_handle_cannot_reach_a_reaped_child() -> Result<(), Box<dyn Error>> {
  use console_program_lifetime::{Insistence, Reached};

  let Ok(mut command) = Program::Sleep.command();
  command.arg("600");
  let mut child = crate::Effect::run(alongside(), &mut command)?;
  let Ok(id) = child.id();
  let number = i32::try_from(id)?;
  let owner = LocalSignals::run(ProcessHandle::open(number))?;
  assert_eq!(
    LocalSignals::run(owner.interrupt(Insistence::Ask)),
    Ok(Reached::Yes)
  );
  let _status = LiveClock::run(child.wait())?;
  assert_eq!(
    LocalSignals::run(owner.interrupt(Insistence::Insist)),
    Ok(Reached::Gone)
  );
  Ok(())
}

#[test]
fn shutdown_reaps_a_cooperative_child_without_escalating() -> Result<(), Box<dyn Error>> {
  use std::os::unix::process::ExitStatusExt;

  let Ok(mut command) = Program::Sleep.command();
  command.arg("600");
  let mut child = crate::Effect::run(alongside(), &mut command)?;
  let policy = Shutdown {
    grace: Duration::from_secs(2),
    reap: Duration::from_secs(2),
  };
  let status = LocalSignals::run(child.shutdown(policy))?;

  assert_eq!(status.signal(), Some(Signal::TERM.as_raw()));
  let repeated = LocalSignals::run(child.shutdown(policy))?;
  assert_eq!(repeated, status);
  Ok(())
}

#[test]
fn shutdown_escalates_when_the_child_ignores_termination() -> Result<(), Box<dyn Error>> {
  use std::os::unix::process::ExitStatusExt;

  let Ok(mut command) = Program::Sh.command();
  command
    .args(["-c", "trap '' TERM; echo up; exec sleep 600"])
    .stdout(Stdio::piped());
  let mut child = crate::Effect::run(alongside(), &mut command)?;
  let Ok(stdout) = child.take_stdout();
  let pipe = stdout.ok_or("missing readiness pipe")?;
  assert_ready(pipe)?;
  let status = LocalSignals::run(child.shutdown(Shutdown {
    grace: Duration::from_millis(20),
    reap: Duration::from_secs(2),
  }))?;

  assert_eq!(status.signal(), Some(Signal::KILL.as_raw()));
  let observed = LocalChildren::run(child.try_wait())?;
  assert_eq!(observed, Some(status));
  Ok(())
}

fn assert_ready(pipe: ChildStdout) -> Result<(), Box<dyn Error>> {
  let mut ready = fixture_stdout(pipe)?;
  let Ok(mut frame) = Line::new(8, LineEnding::Required);
  let line = console_core_bounded_reads::Effect::run(frame.read(), &mut ready)?;
  assert_eq!(line, Some(b"up".as_slice()));
  Ok(())
}

#[test]
fn an_unfinished_child_is_killed_and_reaped_within_a_deadline() -> Result<(), Box<dyn Error>> {
  use std::os::unix::process::ExitStatusExt;

  let Ok(mut command) = holding();
  let mut running = crate::Effect::run(alongside(), &mut command)?;
  let Ok(id) = running.id();
  let process = process_of(id)?;

  let status = super::LiveClock::run(running.kill_and_wait(Duration::from_secs(2)))?;
  assert_eq!(status.signal(), Some(Signal::KILL.as_raw()));
  assert_eq!(process_presence(process), Ok(Still::Ended));

  Ok(())
}

#[test]
fn a_child_let_go_is_still_running_after_the_drop() -> Result<(), Box<dyn Error>> {
  let Ok(mut command) = holding();
  let running = console_program_lifetime::Effect::run(let_go(), &mut command)?;
  let Ok(id) = running.id();
  let process = process_of(id)?;

  drop(running);

  assert_eq!(
    process_presence(process),
    Ok(Still::Running),
    "letting go ended it anyway"
  );

  killed(id)?;
  let _reaped = waitpid(Some(process), WaitOptions::empty())?;

  Ok(())
}

#[test]
fn the_lines_it_says_are_readable_while_it_is_held() -> Result<(), Box<dyn Error>> {
  let Ok(mut command) = Program::Sh.command();

  command
    .args(["-c", "printf 'one\\ntwo\\n'"])
    .stdout(Stdio::piped());

  let mut running = crate::Effect::run(alongside(), &mut command)?;
  let Ok(pipe) = running.take_stdout();
  let out = pipe.ok_or("no pipe from a piped command")?;
  let mut reader = fixture_stdout(out)?;
  let said =
    console_core_bounded_reads::Effect::run(console_core_bounded_reads::text(32), &mut reader)?;
  let Ok(again) = running.take_stdout();

  assert_eq!(said, "one\ntwo\n");
  assert!(again.is_none(), "the pipe was handed out twice");

  Ok(())
}

#[test]
fn one_that_ended_says_so_and_one_that_has_not_says_so() -> Result<(), Box<dyn Error>> {
  let Ok(mut command) = Program::True.command();

  command.stdout(Stdio::null());

  let mut done = crate::Effect::run(alongside(), &mut command)?;
  let exited = super::LiveClock::run(done.wait())?;
  let Ok(ended) = super::LocalChildren::run(done.still());

  assert!(exited.success());
  assert_eq!(ended, Still::Ended);

  let Ok(mut command_2) = holding();
  let mut going = crate::Effect::run(alongside(), &mut command_2)?;
  let Ok(running) = super::LocalChildren::run(going.still());

  assert_eq!(running, Still::Running);

  Ok(())
}

#[test]
fn a_child_let_go_that_ended_is_reaped_and_one_still_going_is_kept() -> Result<(), Box<dyn Error>>
{
  let Ok(mut command) = Program::True.command();

  command.stdout(Stdio::null());

  let done = console_program_lifetime::Effect::run(let_go(), &mut command)?;
  let Ok(ended) = done.id();

  let Ok(mut command_2) = holding();
  let going = console_program_lifetime::Effect::run(let_go(), &mut command_2)?;
  let Ok(held) = going.id();

  let mut started = vec![done, going];
  let Ok(()) = wait_for_one_child(&mut started);
  let kept: Vec<u32> = started
    .iter()
    .map(|one| {
      let Ok(id) = one.id();

      id
    })
    .collect();
  let finished = process_of(ended)?;

  assert_eq!(kept, [held]);
  assert_eq!(
    process_presence(finished),
    Ok(Still::Ended),
    "{ended} is still in the process table"
  );

  finish_children(started)
}

fn wait_for_one_child(
  started: &mut Vec<console_program_lifetime::Detached>,
) -> Result<(), Never> {
  let Ok(patience) = Schedule::of(Duration::from_secs(2));
  let Ok(_over) =
    console_waiting::clock::LiveClock::run(until_handed(patience, started, |started_2| {
      let Ok(still) =
        console_program_lifetime::LocalChildren::run(reap(std::mem::take(started_2)));

      *started_2 = still;

      Ok(match started_2.len() {
        1 => Ready::Yes,
        _more => Ready::NotYet,
      })
    }));

  Ok(())
}

fn finish_children(
  started: Vec<console_program_lifetime::Detached>,
) -> Result<(), Box<dyn Error>> {
  for mut one in started {
    let Ok(id) = one.id();
    killed(id)?;
    let _reaped = console_program_lifetime::LocalChildren::run(one.wait())?;
  }

  Ok(())
}

#[test]
fn a_parent_killed_outright_takes_the_child_with_it() -> Result<(), Box<dyn Error>> {
  let mut parent = start_fixture_parent()?;
  let Ok(stdout) = parent.take_stdout();
  let out = stdout.ok_or("no pipe from the parent")?;
  let mut input = fixture_stdout(out)?;
  let id = reported_child(&mut input)?;
  terminate_parent(parent)?;
  assert_child_ended(id)
}

fn start_fixture_parent() -> Result<BoundToParent, Box<dyn Error>> {
  let this_test = std::env::current_exe()?;
  let Ok(mut command) = console_core_external_programs::command_for(this_test);

  command
    .args(["--nocapture", "the_child_this_test_starts"])
    .env(HOLDING, "yes")
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

  let parent = crate::Effect::run(alongside(), &mut command)?;
  Ok(parent)
}

enum FixtureLine<'a> {
  Child(u32),
  Other(&'a str),
  End,
}

fn fixture_line<'a>(
  frame: &'a mut Line,
  input: &mut BufReader<impl Read>,
) -> Result<FixtureLine<'a>, Box<dyn Error>> {
  let next = console_core_bounded_reads::Effect::run(frame.read(), input)?;
  let text = next.map(std::str::from_utf8).transpose()?;

  Ok(
    text.map_or(FixtureLine::End, |line| match line.trim().parse::<u32>() {
      Ok(id) => FixtureLine::Child(id),
      Err(_not_a_number) => FixtureLine::Other(line),
    }),
  )
}

fn reported_child(input: &mut BufReader<impl Read>) -> Result<u32, Box<dyn Error>> {
  let Ok(mut frame) = Line::new(4096, LineEnding::OptionalAtEof);
  let mut heard = Vec::new();

  for _ in 0..64 {
    let line = fixture_line(&mut frame, input)?;

    match line {
      FixtureLine::Child(id) => return Ok(id),
      FixtureLine::Other(message) => heard.push(message.to_owned()),
      FixtureLine::End => break,
    }

    let Ok(()) = frame.clear();
  }

  Err(Box::<dyn Error>::from(format!(
    "the parent never said what it started: {heard:?}"
  )))
}

fn terminate_parent(mut parent: BoundToParent) -> Result<(), Box<dyn Error>> {
  let Ok(whose) = parent.id();

  killed(whose)?;
  let _reaped = super::LiveClock::run(parent.wait())?;
  Ok(())
}

fn assert_child_ended(id: u32) -> Result<(), Box<dyn Error>> {
  let process = process_of(id)?;
  let Ok(patience) = Schedule::of(Duration::from_secs(10));
  let Ok(gone) = console_waiting::clock::LiveClock::run(until(patience, || {
    let Ok(state) = process_presence(process);

    Ok(match state {
      Still::Running => Ready::NotYet,
      Still::Ended => Ready::Yes,
    })
  }));

  assert_eq!(
    gone,
    Outcome::Happened,
    "the child outlived a killed parent"
  );

  Ok(())
}

const HOLDING: &str = "CONSOLE_CHILD_PROCESSES_HOLDING";

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  allow(
    explicit026_env_read_once,
    reason = "the test above starts this one with HOLDING set, and the environment is the only thing a test harness passes through to the test it runs"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit041_no_unsaid_printing",
  allow(
    explicit041_no_unsaid_printing,
    reason = "the child tells whoever started it which process to watch by printing the id, and a test binary is not a program written to the contract"
  )
)]
#[test]
fn the_child_this_test_starts() -> Result<(), Box<dyn Error>> {
  match std::env::var(HOLDING) {
    Ok(_asked) => {}
    Err(_not) => return Ok(()),
  }

  let Ok(mut command) = holding();
  let running = crate::Effect::run(alongside(), &mut command)?;
  let Ok(id) = running.id();

  println!("{id}");

  let Ok(patience) = Schedule::of(Duration::from_secs(120));
  let Ok(_held) = console_waiting::clock::LiveClock::run(until(patience, || Ok(Ready::NotYet)));

  Ok(())
}
