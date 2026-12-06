//! A requester can observe acceptance while rendering is still pending.
//!
//! The host advances only when the test permits it. Acceptance, presentation
//! and closing are therefore separate observable states without a sleep
//! deciding when the next step is safe to run.

use std::error::Error;
use std::io::{self, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use console_panel_user_interface::completion;
use console_panel_user_interface::handoff::{self, DrawnBy};
use console_waiting::clock::LiveClock;
use console_waiting::{Schedule, until_some_handed_result};

const PATIENCE: Duration = Duration::from_secs(5);

fn observed(at: &Path, wanted: &str) -> Result<(), Box<dyn Error>> {
  let Ok(mut clock) = LiveClock::started();
  let Ok(schedule) = Schedule::of(PATIENCE);
  let found = console_waiting::Effect::run(
    until_some_handed_result(schedule, &mut (at, wanted), |(at_2, wanted_2)| {
      let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at_2),
    ) {
        Ok(said) => said,
        Err(fault) => {
          match fault.kind().cmp(&io::ErrorKind::NotFound) {
            ::core::cmp::Ordering::Equal => return Ok(None),
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
          }
        }
      };

      Ok(
        match ::core::primitive::bool::then_some(said.lines().any(|line| line == *wanted_2), ()) {
          ::core::option::Option::Some(()) => Some(()),
          ::core::option::Option::None => None,
        },
      )
    }),
    &mut clock,
  )?;

  match found {
    Some(()) => Ok(()),
    None => Err(Box::new(io::Error::new(
      io::ErrorKind::TimedOut,
      "the requester did not report its milestone",
    ))),
  }
}

#[test]
fn acceptance_and_finished_drawing_are_separate_observable_milestones()
-> Result<(), Box<dyn Error>> {
  let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("panel-completion"),
  )?;
  let at = here.join("panels.sock");
  let completion = here.join("request.progress");

  let listening = UnixListener::bind(&at)?;
  let (advance, permitted) = mpsc::sync_channel(1);
  let (host_done, host_result) = mpsc::sync_channel(1);
  let _host_reports_on_completion = std::thread::spawn(move || {
    let served = (|| -> Result<(), Box<dyn Error + Send + Sync>> {
      let (mut stream, _) = listening.accept()?;
      stream.set_read_timeout(Some(PATIENCE))?;
      let copy = stream.try_clone()?;
      let mut reading = BufReader::new(copy);
      let Ok(mut frame) = console_core_bounded_reads::Line::new(
        console_panel_user_interface::handoff::REQUEST_BYTES,
        console_core_bounded_reads::LineEnding::Required,
      );
      let request = console_core_bounded_reads::Effect::run(frame.read(), &mut reading)?;
      let _request = request.ok_or(io::Error::from(io::ErrorKind::UnexpectedEof))?;
      stream.write_all(b"accepted\n")?;
      permitted.recv_timeout(PATIENCE)?;
      stream.write_all(b"drawn\n")?;
      permitted.recv_timeout(PATIENCE)?;
      stream.write_all(b"gone\n")?;

      Ok(())
    })();
    host_done.send(served)
  });
  let observed_at = completion.clone();
  let (client_done, client_result) = mpsc::sync_channel(1);
  let _client_reports_on_completion = std::thread::spawn(move || {
    let held = handoff::LocalHandoff::run(handoff::request(&at, "launcher", &[], |progress| {
      let recorded =
        completion::LocalFiles::run(completion::record(Some(&observed_at), progress));

      match recorded {
        Ok(()) => {}
        Err(fault) => eprintln!("the completion could not be recorded: {fault}"),
      }

      Ok(())
    }));
    client_done.send(held)
  });

  observed(&completion, "accepted")?;

  let accepted = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&completion),
    )?;

  assert_eq!(accepted, "accepted\n");

  advance.send(())?;
  observed(&completion, "drawn")?;

  let drawn = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&completion),
    )?;

  assert_eq!(drawn, "accepted\ndrawn\n");

  advance.send(())?;

  let held = client_result.recv_timeout(PATIENCE)?;

  assert_eq!(held, Ok(DrawnBy::ByTheHost));
  let gone = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&completion),
    )?;

  assert_eq!(gone, "accepted\ndrawn\ngone\n");

  let served = host_result.recv_timeout(PATIENCE)?;

  served.map_err(|fault| io::Error::other(fault.to_string()))?;

  Ok(())
}
