//! A browser fixture running against the compositor inside a test VM.

#![forbid(unsafe_code)]

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};
use std::time::Instant;

use console_applications::service::{self, Availability};
use console_browser_downloads::Id;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::MonotonicClock;
use console_operating_system_linux::gio::Gio;
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
use console_repository::RelativePath;
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use rustix::process::{Pid, PidfdFlags, pidfd_open};

const PASSED: &str = "CONSOLE_BROWSER_CHECK=passed";
const VM_COMMANDS: &str =
  "run this fixture with just test browser, browser-chromium, or browser-servo";
const PAUSE: Duration = Duration::from_millis(20);
const WAIT_WAKEUPS: u32 = 65_536;
const FIRST_DOWNLOAD: &[u8] = b"the first report\n";
const SECOND_DOWNLOAD: &[u8] = b"the second report\n";

const PAGE: &[u8] = br#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <title>Waiting for the page script</title>
    <style>
      h1 { color: rgb(1, 2, 3); }
      :root { background: rgb(245, 245, 245); }
      @media (prefers-color-scheme: dark) {
        :root { background: rgb(12, 34, 56); color-scheme: only dark; }
      }
      body { min-height: 2500px; }
      input { position: fixed; left: 10px; top: 20px; width: 300px; height: 40px; }
      a { position: fixed; left: 10px; top: 80px; padding: 10px; }
    </style>
  </head>
  <body>
    <h1>Console Browser</h1>
    <p>This page reloads after the content process is replaced.</p>
    <input aria-label="Browser test input">
    <a href="/download/first">Download report</a>
    <script>
      function ready() {
        if (new Date().getTimezoneOffset() !== 0)
          return 'Browser exposed the host time zone';
        if (navigator.language.toLowerCase() !== 'en-us' ||
            navigator.languages.some(language => !['en-us', 'en'].includes(language.toLowerCase())))
          return 'Browser exposed the host language preferences';
        if (document.createElement('canvas').getContext('webgl'))
          return 'Browser exposed WebGL';
        if (document.cookie.includes('console_fixture=') || localStorage.console_fixture)
          return 'Browser reused storage from another tab or worker';
        document.cookie = 'console_fixture=1; Path=/';
        localStorage.console_fixture = '1';
        if (!document.cookie.includes('console_fixture=1') || localStorage.console_fixture !== '1')
          return 'Browser could not use first-party storage';
        if (!innerWidth || !innerHeight || innerWidth % 200 || innerHeight % 100)
          return 'Browser exposed the exact viewport size';
        if (navigator.userAgent.includes('HeadlessChrome/')) {
          const canvas = document.createElement('canvas');
          const context = canvas.getContext('2d');
          context.fillRect(0, 0, 1, 1);
          try {
            context.getImageData(0, 0, 1, 1);
            return 'Chromium exposed readable canvas pixels';
          } catch (error) {
            if (error.name !== 'SecurityError') throw error;
          }
        }
        return 'Console browser test';
      }
      if (getComputedStyle(document.querySelector('h1')).color === 'rgb(1, 2, 3)') {
        try { document.title = ready(); }
        catch (error) { document.title = String(error); }
      }
      const field = document.querySelector('input');
      field.addEventListener('click', () => {
        if (document.activeElement === field)
          document.title = 'Console browser input focused';
      });
      field.addEventListener('input', () => {
        if (field.value === 'z')
          document.title = 'Console browser input typed';
      });
      window.addEventListener('scroll', () => {
        if (field.value === 'z' && window.scrollY >= 100)
          document.title = 'Console browser scrolled down';
      });
    </script>
  </body>
</html>
"#;

fn timed_out(action: &str) -> Result<io::Error, Never> {
  Ok(io::Error::new(
    io::ErrorKind::TimedOut,
    format!("{action} timed out"),
  ))
}

fn deadline(now: Instant, duration: Duration) -> io::Result<Instant> {
  now
    .checked_add(duration)
    .ok_or_else(|| io::Error::other("browser fixture interval is too large"))
}

fn timeout(until: Instant, now: Instant, action: &str) -> io::Result<Timespec> {
  let Ok(expired) = timed_out(action);
  let time = until.checked_duration_since(now).ok_or(expired)?;

  Timespec::try_from(time).map_err(io::Error::other)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
  Start,
  Page,
}

enum HeaderEnd {
  Pending,
  Reached,
}

fn response(mut connection: TcpStream) -> io::Result<Option<Visit>> {
  use console_core_bounded_reads::{Effect, Line, LineEnding};

  const REQUEST_LIMIT: u32 = 16 * 1024;
  const REQUEST_BYTES: u64 =
    console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u64, REQUEST_LIMIT);

  connection.set_read_timeout(Some(Duration::from_secs(2)))?;
  connection.set_write_timeout(Some(Duration::from_secs(2)))?;
  let mut incoming = BufReader::new((&mut connection).take(REQUEST_BYTES));
  let Ok(mut request_line) = Line::new(REQUEST_LIMIT, LineEnding::OptionalAtEof);
  let next_line = request_line.read().run(&mut incoming)?;
  let line = match next_line {
    Some(bytes) => {
      let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;

      text.to_owned()
    }
    None => return Ok(None),
  };
  let mut parts = line.split_ascii_whitespace();
  let path = match (parts.next(), parts.next(), parts.next()) {
    (Some("GET"), Some(path), Some(_version)) => path,
    _ => return Ok(None),
  };
  let mut header_end = HeaderEnd::Pending;
  let mut language = None;
  let Ok(mut header) = Line::new(REQUEST_LIMIT, LineEnding::OptionalAtEof);

  for _ in 0..REQUEST_LIMIT {
    let next = header.read().run(&mut incoming)?;
    let header_text = match next {
      Some(bytes) => std::str::from_utf8(bytes).map_err(io::Error::other)?,
      None => break,
    };

    match header_text {
      "" | "\r" => {
        header_end = HeaderEnd::Reached;
        break;
      }
      _ => {
        let parsed = header_text
          .split_once(':')
          .filter(|(name, _)| name.eq_ignore_ascii_case("Accept-Language"));

        match parsed {
          Some((_, value)) => language = Some(value.trim().to_owned()),
          None => {}
        }
      }
    }

    let Ok(()) = header.clear();
  }

  match header_end {
    HeaderEnd::Reached => {}
    HeaderEnd::Pending => return Ok(None),
  }

  match path {
    "/start" => {
      connection.write_all(b"HTTP/1.1 302 Found\r\nLocation: /page\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;

      Ok(Some(Visit::Start))
    }
    "/page" => {
      let language_2 = match language.as_deref() {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => "",
      };
      let primary = match language_2.split(',').next() {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => "",
      };

      let () = primary
        .eq_ignore_ascii_case("en-US")
        .then_some(())
        .ok_or_else(|| {
          io::Error::other(format!(
            "unexpected Accept-Language {language:?}",
            language = language_2
          ))
        })?;

      write!(
        connection,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        PAGE.len()
      )?;
      connection.write_all(PAGE)?;

      Ok(Some(Visit::Page))
    }
    "/download/first" | "/download/second" => {
      let body = match path {
        "/download/first" => FIRST_DOWNLOAD,
        _ => SECOND_DOWNLOAD,
      };
      write!(
        connection,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=report.txt\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
      )?;
      connection.write_all(body)?;
      Ok(None)
    }
    _ => {
      connection
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;

      Ok(None)
    }
  }
}

fn process_descriptor(child: &BoundToParent) -> io::Result<OwnedFd> {
  let Ok(id) = child.id();
  let native = i32::try_from(id).map_err(io::Error::other)?;
  let pid =
    Pid::from_raw(native).ok_or_else(|| io::Error::other("the fixture process has no PID"))?;

  pidfd_open(pid, PidfdFlags::empty()).map_err(io::Error::from)
}

fn record(listener: &TcpListener, visits: &mut Vec<Visit>) -> io::Result<()> {
  let connection = match listener.accept() {
    Ok((connection, _)) => connection,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      std::cmp::Ordering::Equal => return Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
    },
  };

  match response(connection) {
    Ok(Some(visit)) => visits.push(visit),
    Ok(None) => {}
    Err(fault) => match FixtureRead::from(matches!(
      fault.kind(),
      io::ErrorKind::WouldBlock
        | io::ErrorKind::TimedOut
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::BrokenPipe
    )) {
      FixtureRead::PeerFinished => {}
      FixtureRead::Failed => return Err(fault),
    },
  }

  Ok(())
}

struct Check<'a> {
  browser: &'a Path,
  arguments: &'a [&'a str],
  pages: u32,
  seconds: u64,
}

fn check(check: Check<'_>, clock: &impl MonotonicClock<Instant = Instant>) -> io::Result<()> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("browser-check-cache"),
  )
  .map_err(io::Error::other)?;
  let Ok(cache) = TemporaryPath::directory(directory, |at, fault| {
    eprintln!("removing browser fixture data {}: {fault}", at.display())
  });
  let result = check_in(check, clock, &cache);
  let Ok(()) = LocalFiles::run(cache.cleanup());

  result
}

fn check_in(
  check: Check<'_>,
  clock: &impl MonotonicClock<Instant = Instant>,
  cache: &Path,
) -> io::Result<()> {
  let home = cache.join("home");
  let data = home.join(".local/share");
  LocalFiles::run(filesystem::create_folders(&data))?;
  let listener = TcpListener::bind("127.0.0.1:0")?;
  listener.set_nonblocking(true)?;
  let local = listener.local_addr()?;
  let address = format!("http://{local}/start");
  let Ok(mut command) = console_core_external_programs::command_for(check.browser);
  let Ok(()) = console_core_places::set_home(&mut command, &home);
  command
    .args(check.arguments)
    .arg(address)
    .env("NO_PROXY", "127.0.0.1")
    .env("no_proxy", "127.0.0.1")
    .env("XDG_CACHE_HOME", cache)
    .env("XDG_DATA_HOME", &data)
    .env("LANGUAGE", "fr_BE:de_DE")
    .env("TZ", "Pacific/Honolulu")
    .env_remove("CONSOLE_BROWSER_CHECK_TRASH_ROOT")
    .env("CONSOLE_BROWSER_CHECK", "1")
    .env(
      "CONSOLE_BROWSER_CHECK_TIMEOUT",
      check.seconds.saturating_sub(5).to_string(),
    );
  let Ok(available) = Gio::run(service::available());
  let trash = match available {
    Availability::Available => TrashCheck::Move,
    Availability::Unavailable => TrashCheck::Retain,
  };

  match trash {
    TrashCheck::Move => {
      command.env(
        "CONSOLE_BROWSER_CHECK_TRASH_ROOT",
        home.join("Downloads/Console Browser"),
      );
    }
    TrashCheck::Retain => {}
  }

  let mut child = console_operating_system_linux::Effect::run(alongside(), &mut command)?;
  let process = process_descriptor(&child)?;
  let Ok(now) = clock.now();
  let until = deadline(now, Duration::from_secs(check.seconds))?;
  let mut visits = Vec::new();
  let status = wait_for_browser(&mut child, &process, &listener, &mut visits, until, clock)?;

  let () = (status.success()).then_some(()).ok_or_else(|| {
    io::Error::other(format!(
      "Console browser exited with {status} after {visits:?}"
    ))
  })?;

  let reached = match visits.as_slice() {
    [Visit::Start, pages @ ..] => {
      let Ok(count) = fitted::<_, u32>(pages.len());

      count == check.pages && pages.iter().all(|visit| *visit == Visit::Page)
    }
    _ => false,
  };

  let () = (reached).then_some(()).ok_or_else(|| {
    io::Error::other(format!(
      "expected /start followed by {} /page visits, got {visits:?}",
      check.pages
    ))
  })?;

  println!("The redirected URL reopened with fresh first-party storage in a new worker and tab.");
  verify_downloads(&home, &data, trash)?;

  match trash {
    TrashCheck::Move => println!(
      "The selected download and its metadata moved to Trash. The other ID stayed in Downloads."
    ),
    TrashCheck::Retain => {
      println!("Two downloads named report.txt kept separate IDs and contents.")
    }
  }

  Ok(())
}

#[derive(Clone, Copy)]
enum TrashCheck {
  Move,
  Retain,
}

fn download_id(name: &std::ffi::OsStr) -> io::Result<Id> {
  let text = name
    .to_str()
    .ok_or_else(|| io::Error::other("a download has a non-UTF-8 ID"))?;
  Id::parse(text).map_err(io::Error::other)
}

fn verify_downloads(home: &Path, data: &Path, trash: TrashCheck) -> io::Result<()> {
  let root = home.join("Downloads/Console Browser");
  let mut contents = Vec::new();
  let dir = LocalFiles::run(filesystem::read_directory(&root))?;

  for entry in dir {
    let found = entry?;
    let name = found.file_name();

    match name.to_str() {
      Some(".partial") => {
        let mut staging = LocalFiles::run(filesystem::read_directory(found.path()))?;

        staging.next().map_or(Ok(()), |_| {
          Err(io::Error::other(
            "a closed tab left download staging behind",
          ))
        })?;
      }
      Some(_) | None => {
        let _id = download_id(&name)?;
        let bytes = console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::read(found.path().join("report.txt")),
        )?;
        contents.push(bytes);
      }
    }
  }

  match trash {
    TrashCheck::Move => {
      match contents.as_slice() {
        [_] => {}
        [] | [_, _, ..] => {
          return Err(io::Error::other(
            "one download should remain after Move to Trash",
          ));
        }
      }

      let recovered = trashed_report(data, &root)?;
      contents.push(recovered);
    }
    TrashCheck::Retain => {}
  }

  contents.sort_unstable();

  match contents.as_slice() {
    [first, second] => (first == FIRST_DOWNLOAD && second == SECOND_DOWNLOAD)
      .then_some(())
      .ok_or_else(|| io::Error::other("expected two separate downloads named report.txt")),
    [] | [_] | [_, _, _, ..] => Err(io::Error::other(
      "expected two separate downloads named report.txt",
    )),
  }
}

fn trashed_report(data: &Path, root: &Path) -> io::Result<Vec<u8>> {
  let trash = data.join("Trash");
  let dir = LocalFiles::run(filesystem::read_directory(trash.join("files")))?;
  let entries = dir.collect::<io::Result<Vec<_>>>()?;
  let entry = match entries.as_slice() {
    [single] => single,
    [] | [_, _, ..] => {
      return Err(io::Error::other(
        "expected one recoverable download in Trash",
      ));
    }
  };

  let id = download_id(&entry.file_name())?;
  let Ok(id_text) = id.as_str();
  let record = entry.path();
  let details = LocalFiles::run(filesystem::metadata(record.join(".download.json")))?;
  let original = root.join(&id);
  let info_name = format!("{id_text}.trashinfo");
  let information = RelativePath::new(Path::new(&info_name)).map_err(io::Error::other)?;
  let info = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(trash.join("info").join(information)),
  )?;
  let Ok(path) = console_core_file_uniform_resource_locators::escaped(&original);
  let location = format!("Path={path}");
  let original_removed = match LocalFiles::run(filesystem::metadata(&original)) {
    Ok(_) => false,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => true,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
    },
  };

  match TrashRecord::from(
    details.is_file() && original_removed && info.lines().any(|line| line == location),
  ) {
    TrashRecord::Complete => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(record.join("report.txt")),
    ),
    TrashRecord::Incomplete => Err(io::Error::other(
      "Trash did not preserve the complete download and its restore location",
    )),
  }
}

fn wait_for_browser(
  child: &mut BoundToParent,
  process: &OwnedFd,
  listener: &TcpListener,
  visits: &mut Vec<Visit>,
  until: Instant,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> io::Result<ExitStatus> {
  for _ in 0..WAIT_WAKEUPS {
    let status = console_program_lifetime::LocalChildren::run(child.try_wait())?;

    match status {
      Some(status_2) => return Ok(status_2),
      None => {}
    }

    let Ok(now) = clock.now();
    let wait = timeout(until, now, "Console browser")?;
    let mut watched = [
      PollFd::new(process, PollFlags::IN),
      PollFd::new(listener, PollFlags::IN),
    ];

    match poll(&mut watched, Some(&wait)) {
      Ok(_) => {}
      Err(Errno::INTR) => continue,
      Err(fault) => return Err(io::Error::from(fault)),
    }

    let [process_event, listener_event] = watched;

    match BrowserChild::from(
      process_event
        .revents()
        .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR),
    ) {
      BrowserChild::Exited => continue,
      BrowserChild::Running => {}
    }

    match FixtureListener::from(listener_event.revents().contains(PollFlags::IN)) {
      FixtureListener::Ready => record(listener, visits)?,
      FixtureListener::Idle => {}
    }

    const MAX_VISITS: u32 = 32;
    let Ok(count) = fitted::<_, u32>(visits.len());

    let () = (count <= MAX_VISITS)
      .then_some(())
      .ok_or_else(|| io::Error::other("browser fixture exceeded its visit limit"))?;
  }

  Err(io::Error::other(
    "the browser fixture exceeded its readiness wakeup limit",
  ))
}

enum GuestRenderer<'a> {
  Chromium,
  WebKit,
  Servo(&'a str),
}

fn guest_display() -> io::Result<PathBuf> {
  let Ok(display) = LocalPlaces::run(console_core_places::wayland_display());
  let name = display.ok_or_else(|| io::Error::other("WAYLAND_DISPLAY is required"))?;
  let socket = PathBuf::from(name);

  match DisplayPath::from(socket.is_absolute()) {
    DisplayPath::Absolute => return Ok(socket),
    DisplayPath::Relative => {}
  }

  let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
  let root = runtime.ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is required"))?;
  let child = RelativePath::new(&socket).map_err(io::Error::other)?;

  Ok(root.join(child))
}

fn wait_for_display(
  path: &Path,
  clock: &impl MonotonicClock<Instant = Instant>,
  waiter: &mut impl Clock,
) -> io::Result<()> {
  let address = SocketAddrUnix::new(path)?;
  let Ok(started) = clock.now();
  let until = deadline(started, Duration::from_secs(20))?;
  let Ok(expired) = timed_out("Weston");

  for _ in 0..1000 {
    let Ok(now) = clock.now();
    let remaining = match until.checked_duration_since(now) {
      Some(remaining) => remaining,
      None => return Err(expired),
    };
    let probe = socket_with(
      AddressFamily::UNIX,
      SocketType::STREAM,
      SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
      None,
    )?;

    match connect(&probe, &address) {
      Ok(()) => return Ok(()),
      Err(Errno::NOENT | Errno::CONNREFUSED | Errno::AGAIN | Errno::INPROGRESS) => {
        let Ok(()) = waiter.pause(PAUSE.min(remaining));
      }
      Err(fault) => return Err(io::Error::from(fault)),
    }
  }

  Err(expired)
}

fn guest(browser: &Path, renderer: GuestRenderer<'_>) -> io::Result<()> {
  let _ = LocalFiles::run(filesystem::read_text("/etc/console-test-vm"))
    .map_err(|_| io::Error::other(VM_COMMANDS))?;
  let display = guest_display()?;
  let clock = SystemMonotonicClock;
  let Ok(mut waiter) = LiveClock::started();
  wait_for_display(&display, &clock, &mut waiter)?;

  match renderer {
    GuestRenderer::WebKit => check(
      Check {
        browser,
        arguments: &["--webkit-test"],
        pages: 4,
        seconds: 175,
      },
      &clock,
    )?,
    GuestRenderer::Chromium => check(
      Check {
        browser,
        arguments: &["--smoke-test"],
        pages: 3,
        seconds: 125,
      },
      &clock,
    )?,
    GuestRenderer::Servo(worker) => check(
      Check {
        browser,
        arguments: &["--servo-test", "--servo-worker", worker],
        pages: 4,
        seconds: 175,
      },
      &clock,
    )?,
  }

  println!("{PASSED}");
  Ok(())
}

fn run() -> io::Result<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let words: Vec<&str> = args.iter().map(String::as_str).collect();

  match words.as_slice() {
    ["--guest-webkit", browser] => guest(Path::new(browser), GuestRenderer::WebKit),
    ["--guest-chromium", browser] => guest(Path::new(browser), GuestRenderer::Chromium),
    ["--guest-servo", browser, worker] => guest(Path::new(browser), GuestRenderer::Servo(worker)),
    _ => Err(io::Error::other(VM_COMMANDS)),
  }
}

fn main() -> ExitCode {
  match run() {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("console-browser-check: {error}");
      ExitCode::FAILURE
    }
  }
}

enum FixtureRead {
  PeerFinished,
  Failed,
}

impl From<bool> for FixtureRead {
  fn from(value: bool) -> Self {
    match value {
      true => Self::PeerFinished,
      false => Self::Failed,
    }
  }
}

enum TrashRecord {
  Complete,
  Incomplete,
}

impl From<bool> for TrashRecord {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Complete,
      false => Self::Incomplete,
    }
  }
}

enum BrowserChild {
  Exited,
  Running,
}

impl From<bool> for BrowserChild {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Exited,
      false => Self::Running,
    }
  }
}

enum FixtureListener {
  Ready,
  Idle,
}

impl From<bool> for FixtureListener {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ready,
      false => Self::Idle,
    }
  }
}

enum DisplayPath {
  Absolute,
  Relative,
}

impl From<bool> for DisplayPath {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Absolute,
      false => Self::Relative,
    }
  }
}
