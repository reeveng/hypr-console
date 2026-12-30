//! A panel that asked a host to draw it, and ended up drawing itself, still
//! stops when it is asked to.
//!
//! Asking the host installs a stop handler that wakes the socket reader so it
//! can send `close` while the host draws. A host that hangs up before drawing
//! leaves the panel to draw itself, and the handler used to stay. A SIGTERM from the next picker
//! then wrote to a socket already dropped and the panel carried on, holding the
//! screen shut against the picker waiting for it.
//!
//! The run is its own child, with no test harness, because the question is
//! what a process does with a signal and the harness is a process full of
//! threads. The child is one thread by the time it signals itself, so the
//! signal is delivered before `kill` returns and there is nothing to wait for:
//! either the child is gone, or it is still here to say so. Being a program
//! rather than a test, it is held to what a program is.
//!
//! Being its own harness, it answers the one question a runner asks before it
//! runs anything: `--list` is the name of the one test here, in the terse
//! shape nextest reads, and nothing at all when the list asked for is the
//! ignored ones.

use std::io::{self, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{ExitCode, ExitStatus};
use std::thread::Builder;

use console_core_internal_programs::{LocalInternalPrograms, current_command};
use console_core_never::Never;
use console_core_temporary_directories::Unmade;
use console_operating_system::unix_stream::{self, LocalSocket};
use console_panel_user_interface::handoff::{self, DrawnBy};
use console_program_lifetime::threads::{LocalThreads, spawn};

const CHILD: &str = "--stand-in-at";

const TERMINATED: i32 = 15;

console_core_failures::failure! {
  #[derive(Debug)]
  enum Unrun {
    Folder(fault: Unmade) => "no directory to listen in: {fault}",
    Myself(fault: io::Error) => "this test could not find itself: {fault}",
    Child(fault: io::Error) => "the child would not run: {fault}",
    Socket(fault: io::Error) => "the host could not listen: {fault}",
    HungUp => "the host did not finish hanging up",
    DrewNothing => "a host that hung up left a panel that does not draw itself",
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
  Stopped,
  Survived,
}

const NAME: &str = "a_panel_that_draws_itself_after_standing_in_stops_when_asked";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listing {
  Run,
  Every,
  Ignored,
}

fn listing(asked: &[String]) -> Result<Listing, Never> {
  let list = asked.iter().any(|word| word == "--list");
  let ignored = asked.iter().any(|word| word == "--ignored");

  Ok(match (list, ignored) {
    (true, true) => Listing::Ignored,
    (true, false) => Listing::Every,
    (false, true | false) => Listing::Run,
  })
}

fn main() -> ExitCode {
  let every: Vec<String> = std::env::args().skip(1).collect();

  let Ok(asked_for) = listing(&every);

  match asked_for {
    Listing::Every => {
      println!("{NAME}: test");

      return ExitCode::SUCCESS;
    }
    Listing::Ignored => return ExitCode::SUCCESS,
    Listing::Run => {}
  }

  let mut asked = every.into_iter();

  let ran = main_stands_in_and_is_stopped(&mut asked);

  let Ok(exit) = report(ran);
  exit
}

fn report(ran: Result<Verdict, Unrun>) -> Result<ExitCode, Never> {
  Ok(match ran {
    Ok(Verdict::Stopped) => {
      println!("test {NAME} ... ok");

      ExitCode::SUCCESS
    }
    Ok(Verdict::Survived) => {
      eprintln!(
        "a panel that fell back to drawing itself was sent SIGTERM and did not stop; \
                 the hand-off's handler was still answering the signal"
      );

      ExitCode::FAILURE
    }
    Err(fault) => {
      eprintln!("the_stand_in_stops: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn main_stands_in_and_is_stopped(
  asked: &mut std::vec::IntoIter<String>,
) -> Result<Verdict, Unrun> {
  match (asked.next().as_deref(), asked.next()) {
    (Some(CHILD), Some(at)) => stands_in_and_is_stopped(Path::new(&at)),
    (Some(_), _) | (None, _) => asks_a_child(),
  }
}

fn asks_a_child() -> Result<Verdict, Unrun> {
  let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("panel-stand-in-stops"),
  )
  .map_err(Unrun::Folder)?;
  let mut command = LocalInternalPrograms::run(current_command()).map_err(Unrun::Myself)?;

  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    command.arg(CHILD).arg(folder.join("host")),
  )
  .map_err(Unrun::Child)?;

  verdict(done)
}

fn verdict(done: ExitStatus) -> Result<Verdict, Unrun> {
  Ok(match done.signal() {
    Some(TERMINATED) => Verdict::Stopped,
    Some(_) | None => Verdict::Survived,
  })
}

fn stands_in_and_is_stopped(at: &Path) -> Result<Verdict, Unrun> {
  let listening = LocalSocket::run(unix_stream::bind(at)).map_err(Unrun::Socket)?;

  let (reported, done) = std::sync::mpsc::sync_channel(1);
  let hanging_up = LocalThreads::run(spawn(Builder::new(), move || {
    let report = hang_up(listening);
    let _child_may_have_already_reported_failure = reported.try_send(report);
  }))
  .map_err(Unrun::Socket)?;
  let drawn = handoff::LocalHandoff::run(handoff::stood_in_at(at, "launcher", &[]));
  let read = done
    .recv_timeout(console_core_time::Duration::from_secs(5))
    .map_err(|_overdue| Unrun::HungUp)?;
  read?;

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the worker has sent its final outcome and has no remaining work; joining ensures the child is single-threaded for the signal assertion"
    )
  )]
  let joined = hanging_up.join();
  joined.map_err(|_panicked| Unrun::HungUp)?;

  finish_drawn(drawn)
}

fn hang_up(listening: UnixListener) -> Result<(), Unrun> {
  let accepted = LocalSocket::run(unix_stream::accept(&listening));
  let (asking, _from) = accepted.map_err(Unrun::Socket)?;

  handoff_request(&asking).map_err(Unrun::Socket)
}

fn finish_drawn(drawn: Result<DrawnBy, Never>) -> Result<Verdict, Unrun> {
  match drawn {
    Ok(DrawnBy::Here) => {}
    Ok(DrawnBy::ByTheHost) => return Err(Unrun::DrewNothing),
    Err(never) => match never {},
  }

  let _sent = console_operating_system::program_lifetime::LocalSignals::interrupt_current(
    console_program_lifetime::Insistence::Ask,
  );

  Ok(Verdict::Survived)
}

fn handoff_request(asking: &UnixStream) -> io::Result<()> {
  asking.set_read_timeout(Some(console_core_time::Duration::from_secs(5)))?;
  let mut input = BufReader::new(asking);
  let Ok(mut line) = console_core_bounded_reads::Line::new(
    handoff::REQUEST_BYTES,
    console_core_bounded_reads::LineEnding::Required,
  );
  let _request = console_core_bounded_reads::Effect::run(line.read(), &mut input)?;

  Ok(())
}
