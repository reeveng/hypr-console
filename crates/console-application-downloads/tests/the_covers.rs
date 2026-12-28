use std::error::Error;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;

use console_application_downloads::covers::{self, Fetched};
use console_core_time::Duration;
use console_operating_system::latch::{self, LocalWakeups, Ready};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};

const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n a picture the server chose";

type Serving = Fiber<File, (), io::Error>;

fn answering(status: &'static str) -> io::Result<(String, Serving)> {
  let (listening, local) = answering_listening()?;
  let port = local.port();
  let stop = LocalWakeups::run(latch::pipe())?;
  let serving = LocalThreads::run(Fiber::start(stop.saying, move || {
    match answer(&listening, stop.waiting.as_fd(), status) {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    }
  }))?;

  Ok((format!("http://127.0.0.1:{port}/cover.png"), serving))
}

fn answering_listening() -> io::Result<(TcpListener, std::net::SocketAddr)> {
  let listening = TcpListener::bind("127.0.0.1:0")?;
  listening.set_nonblocking(true)?;
  let local = listening.local_addr()?;
  Ok((listening, local))
}

fn answer(listening: &TcpListener, stop: BorrowedFd<'_>, status: &str) -> io::Result<()> {
  let can_accept = LocalWakeups::run(latch::wait(
    stop,
    Some(listening.as_fd()),
    Some(Duration::from_secs(2)),
  ))?;
  let (mut asked, _from) = match can_accept {
    Ready::Readable => listening.accept()?,
    Ready::Stopped => return Ok(()),
    Ready::Elapsed => return Err(io::Error::from(io::ErrorKind::TimedOut)),
  };
  answer_set_nonblocking(stop, status, &mut asked)
}

fn answer_set_nonblocking(
  stop: BorrowedFd<'_>,
  status: &str,
  asked: &mut TcpStream,
) -> io::Result<()> {
  asked.set_nonblocking(true)?;
  let ready = LocalWakeups::run(latch::wait(
    stop,
    Some(asked.as_fd()),
    Some(Duration::from_secs(2)),
  ))?;

  answer_with_asked(status, asked, ready)
}

fn answer_with_asked(status: &str, asked: &mut TcpStream, ready: Ready) -> io::Result<()> {
  match ready {
    Ready::Readable => requested(asked)?,
    Ready::Stopped => return Ok(()),
    Ready::Elapsed => return Err(io::Error::from(io::ErrorKind::TimedOut)),
  }

  let head = format!(
    "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
    PICTURE.len()
  );
  asked.write_all(head.as_bytes())?;

  asked.write_all(PICTURE)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the fixture switches the socket to nonblocking mode before reading the client's bounded request"
  )
)]
fn requested(asked: &mut TcpStream) -> std::io::Result<()> {
  let mut request = [0_u8; 2048];

  let _read = asked.read(&mut request)?;

  Ok(())
}

fn into(named: &str) -> Result<PathBuf, console_core_temporary_directories::Unmade> {
  let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh(named),
  )?;

  Ok(folder.join("cover.part"))
}

fn finished(serving: Serving) -> Result<(), Box<dyn Error>> {
  match serving.join() {
    Exit::Success(()) => Ok(()),
    Exit::Failure(Cause::Fail(fault)) => Err(Box::new(fault)),
    Exit::Failure(cause) => Err(Box::from(cause.to_string())),
  }
}

#[test]
fn a_refusal_that_comes_with_a_picture_leaves_no_picture() -> Result<(), Box<dyn Error>> {
  let (from, serving) = answering("404 Not Found")?;
  let into = into("downloads-cover-refused")?;

  let fetched = covers::LocalCovers::run(covers::fetched(&from, &into));

  finished(serving)?;

  assert_eq!(fetched, Ok(Fetched::Failed));

  match console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::read(
    &into,
  )) {
    Ok(_) => {
      return Err(Box::from(
        "the placeholder a 404 carried was kept as the cover",
      ));
    }
    Err(fault) => assert_eq!(fault.kind(), std::io::ErrorKind::NotFound),
  }

  Ok(())
}

#[test]
fn a_picture_the_server_sends_is_kept() -> Result<(), Box<dyn Error>> {
  let (from, serving) = answering("200 OK")?;
  let into = into("downloads-cover-arrived")?;

  let fetched = covers::LocalCovers::run(covers::fetched(&from, &into));

  finished(serving)?;

  let kept = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(&into),
  )?;

  assert_eq!(fetched, Ok(Fetched::Arrived));
  assert_eq!(kept, PICTURE);

  Ok(())
}
