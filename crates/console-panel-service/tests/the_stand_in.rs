//! What a panel does when it has asked someone else to draw it.
//!
//! The socket is between processes and this is not two processes, which is a
//! fair thing to hold against a test. What it is here to hold shut is the half
//! that has nothing to do with drawing: a request that reaches the host says
//! what was asked for, a host that answers means the panel does not draw, and
//! every way of the host not answering means the panel does. That last one is
//! the whole of `a panel with no host is merely slower`, and it is the line
//! most likely to be got wrong, because it is the line no one sees working.
//!
//! The screen is where the rest of it is proved. `console-check` opens the menu
//! against a nested desktop and reads back what it drew, and that check does not
//! know or care which side of this socket drew it -- which is the point.

use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_time::Duration;
use std::error::Error;
use std::io::{self, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::Builder;

use console_core_never::Never;
use console_operating_system::unix_stream::{self, LocalSocket};

use console_panel_user_interface::handoff::{self, DrawnBy, Request};
use console_program_lifetime::threads::{self, LocalThreads, let_go};
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Schedule, until_some_handed_result};

const PATIENCE: Duration = Duration::from_secs(5);

const DRAWN_AND_GONE: &[u8] = b"accepted\ndrawn\ngone\n";

fn somewhere(named: &str) -> Result<PathBuf, console_operating_system_temporary_directories::Unmade> {
  let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("panels-{named}")),
  )?;

  Ok(at.join("host.sock"))
}

fn arguments(words: &[&str]) -> Result<Vec<String>, Never> {
  Ok(words.iter().map(|word| (*word).to_string()).collect())
}

struct Host {
  at: TemporaryPath,
  heard: Receiver<io::Result<Request>>,
}

impl Host {
  fn request(&self) -> Result<Request, Box<dyn Error>> {
    let reported = self.heard.recv_timeout(PATIENCE)?;
    let request = reported?;

    Ok(request)
  }
}

fn a_host(named: &str, answer: &'static [u8]) -> Result<Host, Box<dyn Error>> {
  let at = somewhere(named)?;
  let listening = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::bind(&at),
  )?;
  let Ok(socket) = TemporaryPath::file(at, |_, fault| {
    console_core_logging::warn!("removing test panel socket: {fault}")
  });
  listening.set_nonblocking(true)?;
  let (say, heard) = sync_channel(1);

  let host = LocalThreads::run(threads::spawn(Builder::new(), move || {
    let served = answer_one(listening, answer);
    let _requester_may_have_ended = say.send(served);
  }))?;
  let Ok(()) = let_go(host);

  Ok(Host { at: socket, heard })
}

fn accept_one(mut listening: UnixListener) -> io::Result<std::os::unix::net::UnixStream> {
  let Ok(mut clock) = LiveClock::started();
  let Ok(schedule) = Schedule::of(PATIENCE);
  let accepted = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, &mut listening, |door| {
      match LocalSocket::run(unix_stream::accept(door)) {
        Ok((stream, _address)) => Ok(Some(stream)),
        Err(fault) => match (
          fault.kind() == io::ErrorKind::WouldBlock,
          fault.kind() == io::ErrorKind::Interrupted,
        ) {
          (true, _) | (false, true) => Ok(None),
          (false, false) => Err(fault),
        },
      }
    }),
    &mut clock,
  )?;
  accepted.ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

fn answer_one(listening: UnixListener, answer: &[u8]) -> io::Result<Request> {
  let mut stream = accept_one(listening)?;
  let reader = answer_one_reader(&stream)?;
  let mut reading = BufReader::new(reader);
  answer_one_with_reading(answer, &mut stream, &mut reading)
}

fn answer_one_reader(
  stream: &std::os::unix::net::UnixStream,
) -> io::Result<std::os::unix::net::UnixStream> {
  stream.set_read_timeout(Some(PATIENCE))?;
  stream.set_write_timeout(Some(PATIENCE))?;
  stream.try_clone()
}

fn answer_one_with_reading(
  answer: &[u8],
  stream: &mut std::os::unix::net::UnixStream,
  reading: &mut BufReader<std::os::unix::net::UnixStream>,
) -> io::Result<Request> {
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    handoff::REQUEST_BYTES,
    console_core_bounded_reads::LineEnding::Required,
  );
  let arrived = console_core_bounded_reads::Effect::run(frame.read(), reading)?;
  let text = arrived.ok_or(io::ErrorKind::UnexpectedEof)?;
  let line = std::str::from_utf8(text)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;
  let Ok(asked) = handoff::read(line.trim_end());
  let request = asked.ok_or(io::ErrorKind::InvalidData)?;
  stream.write_all(answer)?;

  Ok(request)
}

#[test]
fn an_old_hosts_drawn_reply_cannot_claim_presentation_completion() -> Result<(), Box<dyn Error>> {
  let host = a_host("no-acceptance", b"drawn\ngone\n")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::Here)
  );

  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn cancellation_before_presentation_does_not_reopen_the_panel_locally()
-> Result<(), Box<dyn Error>> {
  let host = a_host("cancelled", b"accepted\ngone\n")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::ByTheHost)
  );

  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn acceptance_does_not_mean_the_host_finished_drawing() -> Result<(), Box<dyn Error>> {
  let host = a_host("accepted-only", b"accepted\n")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::Here)
  );

  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn a_failed_drawing_is_left_to_the_requester() -> Result<(), Box<dyn Error>> {
  let host = a_host("failed", b"accepted\nfailed\n")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::Here)
  );

  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn a_panel_with_no_host_draws_itself() -> Result<(), Box<dyn Error>> {
  let at = somewhere("no one-is-listening")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&at, "launcher", &words)),
    Ok(DrawnBy::Here),
    "a host that is down has to be a panel that is slower, not a button that does nothing"
  );

  Ok(())
}

#[test]
fn a_host_that_draws_it_is_a_panel_that_does_not() -> Result<(), Box<dyn Error>> {
  let host = a_host("draws", DRAWN_AND_GONE)?;
  let Ok(words) = arguments(&["--keep"]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::ByTheHost),
    "drawn twice is two menus over each other"
  );

  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn a_requester_keeps_the_first_drawing_when_the_host_hangs_up() -> Result<(), Box<dyn Error>> {
  let host = a_host("gone-after-drawn", b"accepted\ndrawn\n")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::ByTheHost)
  );
  let _request_was_answered = host.request()?;

  Ok(())
}

#[test]
fn what_was_typed_is_what_the_host_is_asked_for() -> Result<(), Box<dyn Error>> {
  let host = a_host("arguments", DRAWN_AND_GONE)?;
  let Ok(words) = arguments(&["Game Mode"]);

  let ::core::result::Result::Ok(_) =
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "settings-panel", &words));
  let asked = host.request()?;

  assert_eq!(asked.who, "settings-panel");

  let Ok(words_2) = arguments(&["Game Mode"]);

  assert_eq!(
    asked.arguments, words_2,
    "the tab a bar icon asks for is one word"
  );

  Ok(())
}

#[test]
fn a_host_that_goes_away_before_it_draws_leaves_the_panel_to_draw() -> Result<(), Box<dyn Error>>
{
  let host = a_host("hangs-up", b"")?;
  let Ok(words) = arguments(&[]);

  assert_eq!(
    handoff::LocalHandoff::run(handoff::stood_in_at(&host.at, "launcher", &words)),
    Ok(DrawnBy::Here),
    "a host that died between accepting and drawing is a press that answered nothing"
  );

  let _request_was_answered = host.request()?;

  Ok(())
}
