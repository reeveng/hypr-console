//! A requester can observe acceptance while rendering is still pending.
//!
//! The host advances only when the test permits it. Acceptance, presentation
//! and closing are therefore separate observable states without a sleep
//! deciding when the next step is safe to run.

use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_never::Never;
use console_core_time::Duration;
use std::error::Error;
use std::io::{self, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::Builder;

use console_operating_system::unix_stream::{self, LocalSocket};
use console_panel_user_interface::completion;
use console_panel_user_interface::handoff::{self, DrawnBy};
use console_program_lifetime::threads::{self, LocalThreads, let_go};
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Schedule, until_some_handed_result};

const PATIENCE: Duration = Duration::from_secs(5);

fn observed(at: &Path, wanted: &str) -> Result<String, Box<dyn Error>> {
  let found = observed_clock(at, wanted)?;

  let progress = found.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::TimedOut,
      "the requester did not report its milestone",
    )
  })?;

  Ok(progress)
}

fn observed_clock(
  at: &Path,
  wanted: &str,
) -> Result<Option<std::string::String>, Box<dyn Error>> {
  let Ok(mut clock) = LiveClock::started();
  let Ok(schedule) = Schedule::of(PATIENCE);
  let found = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, &mut (at, wanted), |(at_2, wanted_2)| {
      let said = match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::read_text(at_2),
      ) {
        Ok(said) => said,
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          ::core::cmp::Ordering::Equal => return Ok(None),
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
        },
      };

      Ok(said.lines().any(|line| line == *wanted_2).then_some(said))
    }),
    &mut clock,
  )?;
  Ok(found)
}

type Served = Result<(), Box<dyn Error + Send + Sync>>;

fn receive_request(stream: &UnixStream) -> io::Result<()> {
  let copy = stream.try_clone()?;
  let mut reading = BufReader::new(copy);
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    handoff::REQUEST_BYTES,
    console_core_bounded_reads::LineEnding::Required,
  );
  let request = console_core_bounded_reads::Effect::run(frame.read(), &mut reading)?;
  let _request = request.ok_or(io::Error::from(io::ErrorKind::UnexpectedEof))?;
  Ok(())
}

fn acknowledge(listening: UnixListener) -> io::Result<UnixStream> {
  let (mut stream, _) = LocalSocket::run(unix_stream::accept(&listening))?;
  stream.set_read_timeout(Some(PATIENCE))?;
  receive_request(&stream)?;
  stream.write_all(b"accepted\n")?;
  Ok(stream)
}

fn serve(listening: UnixListener, permitted: mpsc::Receiver<()>) -> Served {
  let mut stream = acknowledge(listening)?;

  for milestone in [b"drawn\n".as_slice(), b"gone\n".as_slice()] {
    permitted.recv_timeout(PATIENCE)?;
    stream.write_all(milestone)?;
  }

  Ok(())
}

fn start_host(at: &Path, permitted: mpsc::Receiver<()>) -> io::Result<mpsc::Receiver<Served>> {
  let listening = LocalSocket::run(unix_stream::bind(at))?;
  let (host_done, result) = mpsc::sync_channel(1);
  let host = LocalThreads::run(threads::spawn(Builder::new(), move || {
    let served = serve(listening, permitted);
    let _observer_may_have_ended = host_done.send(served);
  }))?;
  let Ok(()) = let_go(host);
  Ok(result)
}

fn start_client(
  at: PathBuf,
  observed_at: PathBuf,
) -> io::Result<mpsc::Receiver<Result<DrawnBy, Never>>> {
  let (client_done, client_result) = mpsc::sync_channel(1);
  let client = LocalThreads::run(threads::spawn(Builder::new(), move || {
    let held = handoff::LocalHandoff::run(handoff::request(&at, "launcher", &[], |progress| {
      let recorded =
        completion::LocalFiles::run(completion::record(Some(&observed_at), progress));

      match recorded {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("the completion could not be recorded: {fault}")
        }
      }

      Ok(())
    }));
    let _observer_may_have_ended = client_done.send(held);
  }))?;
  let Ok(()) = let_go(client);

  Ok(client_result)
}

fn check<T: PartialEq + std::fmt::Debug>(actual: T, expected: T) -> io::Result<()> {
  (actual == expected)
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("expected {expected:?}, received {actual:?}")))
}

fn observe_opening(
  progress: &Path,
  advance: &mpsc::SyncSender<()>,
) -> Result<(), Box<dyn Error>> {
  for (milestone, expected) in [("accepted", "accepted\n"), ("drawn", "accepted\ndrawn\n")] {
    let history = observed(progress, milestone)?;
    check(history.as_str(), expected)?;
    advance.send(())?;
  }

  Ok(())
}

fn observe_close(
  progress: &Path,
  client: mpsc::Receiver<Result<DrawnBy, Never>>,
  host: mpsc::Receiver<Served>,
) -> Result<(), Box<dyn Error>> {
  let held = client.recv_timeout(PATIENCE)?;
  check(held, Ok(DrawnBy::ByTheHost))?;
  let gone = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(progress),
  )?;
  check(gone.as_str(), "accepted\ndrawn\ngone\n")?;
  let served = host.recv_timeout(PATIENCE)?;
  served.map_err(|fault| Box::<dyn Error>::from(fault.to_string()))
}

#[test]
fn acceptance_and_finished_drawing_are_separate_observable_milestones()
-> Result<(), Box<dyn Error>> {
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("panel-completion"),
  )?;
  let Ok(here) = TemporaryPath::directory(folder, |_, fault| {
    console_core_logging::warn!("removing completion fixture: {fault}")
  });
  let at = here.join("panels.sock");
  let completion = here.join("request.progress");

  let (advance, permitted) = mpsc::sync_channel(1);
  let host = start_host(&at, permitted)?;
  let client = start_client(at, completion.clone())?;
  observe_opening(&completion, &advance)?;
  observe_close(&completion, client, host)?;
  here.remove().map_err(Into::into)
}
