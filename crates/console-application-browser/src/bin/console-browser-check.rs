//! A browser fixture running against the compositor inside a test VM.

#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsSubtract;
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
use console_operating_system::gio::Gio;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_repository::RelativePath;
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};

const PASSED: &str = "CONSOLE_BROWSER_CHECK=passed";
const VM_COMMANDS: &str =
  "run this fixture with just test browser, browser-chromium, or browser-servo";
const PAUSE: Duration = Duration::from_millis(20);
const WAIT_WAKEUPS: u32 = 65_536;
const FIRST_DOWNLOAD: &[u8] = b"the first report\n";
const SECOND_DOWNLOAD: &[u8] = b"the second report\n";

#[path = "../../../../generated/console-browser-scripts/check.rs"]
mod check;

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
    <a href="/download/first?utm_source=fixture&amp;gclid=discard">Download report</a>
    <script src="/first-party-check"></script>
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

fn timeout(
  until: Instant,
  now: Instant,
  action: &str,
) -> io::Result<console_core_time::Duration> {
  let Ok(expired) = timed_out(action);
  let time = until.checked_duration_since(now).ok_or(expired)?;

  Ok(time)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
  Start,
  Page,
}

struct PageRequest {
  path: String,
  language: String,
}

#[derive(Default, Debug, PartialEq, Eq)]
enum Marker {
  #[default]
  Absent,
  Present,
}

impl Marker {
  fn observe(&mut self, content: &str) -> Result<(), Never> {
    for pair in content.split(';') {
      match pair.trim() {
        "console_http=1" => *self = Self::Present,
        _ => {}
      }
    }

    Ok(())
  }

  fn check(&self, path: &str) -> io::Result<()> {
    match (path, self) {
      ("/start" | "/page" | "/allowed" | "/check", Self::Present) => Err(io::Error::other(
        "HTTP-only cookie escaped its original page",
      )),
      ("/first-party-check", Self::Absent) => Err(io::Error::other(
        "missing first-party HTTP-only cookie control",
      )),
      _ => Ok(()),
    }
  }
}

impl PageRequest {
  fn read(connection: &mut TcpStream) -> io::Result<Option<Self>> {
    const REQUEST_LIMIT: u32 = 16 * 1024;
    const REQUEST_BYTES: u64 =
      console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u64, REQUEST_LIMIT);
    let input = BufReader::new(connection.take(REQUEST_BYTES));
    let Ok(mut lines) = console_core_bounded_reads::text_lines(input, REQUEST_LIMIT);
    let first = lines.next().transpose()?;
    let path = first.as_deref().map_or(Ok(None), request_path)?;

    match path {
      Some(route) => Self::headers(route, lines),
      None => Ok(None),
    }
  }

  fn headers(
    path: String,
    lines: impl Iterator<Item = io::Result<String>>,
  ) -> io::Result<Option<Self>> {
    let mut language = String::new();
    let mut cookie = Marker::Absent;

    for next in lines {
      let line = next?;

      match line.as_str() {
        "" => {
          cookie.check(&path)?;
          return Ok(Some(Self { path, language }));
        }
        header => match header.split_once(':') {
          Some((name, content)) => match name.to_ascii_lowercase().as_str() {
            "accept-language" => language = content.trim().to_owned(),
            "cookie" => {
              let Ok(()) = cookie.observe(content);
            }
            _ => {}
          },
          None => {}
        },
      }
    }

    Ok(None)
  }

  fn reply(&self, connection: &mut TcpStream) -> io::Result<Option<Visit>> {
    match self.path.as_str() {
      "/start" => redirect(connection, "/page").map(|()| Some(Visit::Start)),
      "/page" | "/allowed" => self.page(connection),
      "/tracker-redirect" => tracker_redirect(connection),
      other => resource(connection, other),
    }
  }

  fn page(&self, connection: &mut TcpStream) -> io::Result<Option<Visit>> {
    let primary = self.language.split(',').next();
    let () = primary
      .is_some_and(|tag| tag.eq_ignore_ascii_case("en-US"))
      .then_some(())
      .ok_or_else(|| {
        io::Error::other(format!("unexpected Accept-Language {:?}", self.language))
      })?;

    match self.path.as_str() {
      "/page" => {
        body(
          connection,
          "text/html; charset=utf-8\r\nSet-Cookie: console_http=1; HttpOnly; Path=/",
          PAGE,
        )?;
        Ok(Some(Visit::Page))
      }
      _ => {
        body(
          connection,
          "text/html; charset=utf-8",
          br#"<!doctype html><script src="/check"></script>"#,
        )?;
        Ok(None)
      }
    }
  }
}

fn request_path(line: &str) -> io::Result<Option<String>> {
  let mut parts = line.split_ascii_whitespace();

  match (parts.next(), parts.next(), parts.next()) {
    (_, Some("/blocked"), _) => Err(io::Error::other(
      "a tracker request reached the local fixture",
    )),
    (Some("GET"), Some(path), Some(_version)) => Ok(Some(path.to_owned())),
    _ => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn request(path: &str, headers: &[&str]) -> io::Result<Option<PageRequest>> {
    let lines = headers.iter().map(|line| Ok((*line).to_owned()));
    PageRequest::headers(path.to_owned(), lines)
  }

  #[test]
  fn detect_replayed_http_only_cookies_even_in_additional_headers() {
    let headers = ["Cookie: other=1", "cOoKiE: x=y; console_http=1; z=3", ""];

    for path in ["/start", "/page", "/allowed", "/check"] {
      assert!(
        matches!(request(path, &headers), Err(fault) if fault.to_string() == "HTTP-only cookie escaped its original page")
      );
      assert!(matches!(
        request(path, &["Cookie: console_http=10", ""]),
        Ok(Some(_))
      ));
    }

    assert!(matches!(
      request("/first-party-check", &headers),
      Ok(Some(_))
    ));
    assert!(
      matches!(request("/first-party-check", &[""]), Err(fault) if fault.to_string() == "missing first-party HTTP-only cookie control")
    );
  }
}

fn tracker_redirect(connection: &mut TcpStream) -> io::Result<Option<Visit>> {
  let local = connection.local_addr()?;
  let destination = format!(
    "http://measurements.google-analytics.com:{}/blocked",
    local.port()
  );
  redirect(connection, &destination).map(|()| None)
}

fn redirect(connection: &mut TcpStream, destination: &str) -> io::Result<()> {
  write!(
    connection,
    "HTTP/1.1 302 Found\r\nLocation: {destination}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
  )
}

fn resource(connection: &mut TcpStream, path: &str) -> io::Result<Option<Visit>> {
  const REPORT: &str =
    "application/octet-stream\r\nContent-Disposition: attachment; filename=report.txt";

  match path {
    "/check" | "/first-party-check" => body(
      connection,
      "text/javascript; charset=utf-8",
      check::SCRIPT.as_bytes(),
    ),
    "/download/first" => body(connection, REPORT, FIRST_DOWNLOAD),
    "/download/second" => body(connection, REPORT, SECOND_DOWNLOAD),
    _ => connection
      .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
  }
  .map(|()| None)
}

fn body(connection: &mut TcpStream, content_type: &str, data: &[u8]) -> io::Result<()> {
  write!(
    connection,
    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
    data.len()
  )?;
  connection.write_all(data)
}

fn response(mut connection: TcpStream) -> io::Result<Option<Visit>> {
  connection.set_read_timeout(Some(Duration::from_secs(2)))?;
  connection.set_write_timeout(Some(Duration::from_secs(2)))?;
  let incoming = PageRequest::read(&mut connection)?;

  match incoming {
    Some(request) => request.reply(&mut connection),
    None => Ok(None),
  }
}

fn process_descriptor(child: &BoundToParent) -> io::Result<OwnedFd> {
  let Ok(id) = child.id();
  let native = i32::try_from(id).map_err(io::Error::other)?;
  let pid = std::num::NonZeroI32::new(native)
    .ok_or_else(|| io::Error::other("the fixture process has no PID"))?;

  console_operating_system::processes::observe_exit(pid)
}

fn record(listener: &TcpListener, visits: &mut Vec<Visit>) -> io::Result<()> {
  let next = accept(listener)?;

  match next {
    Some(connection) => respond(connection, visits),
    None => Ok(()),
  }
}

fn accept(listener: &TcpListener) -> io::Result<Option<TcpStream>> {
  match listener.accept() {
    Ok((connection, _)) => Ok(Some(connection)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      std::cmp::Ordering::Equal => Ok(None),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn respond(connection: TcpStream, visits: &mut Vec<Visit>) -> io::Result<()> {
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
  let fixture = Fixture::open(cache)?;
  let mut run = fixture.launch(&check, cache)?;
  let Ok(now) = clock.now();
  let until = deadline(now, Duration::from_secs(check.seconds))?;
  let status = run.wait(&fixture.listener, until, clock)?;
  run.verify(status, check.pages)?;
  fixture.downloads()
}

struct Fixture {
  home: PathBuf,
  data: PathBuf,
  listener: TcpListener,
  trash: TrashCheck,
}

impl Fixture {
  fn open(cache: &Path) -> io::Result<Self> {
    let home = cache.join("home");
    let data = home.join(".local/share");
    LocalFiles::run(filesystem::create_folders(&data))?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let Ok(available) = Gio::run(service::available());
    let trash = match available {
      Availability::Available => TrashCheck::Move,
      Availability::Unavailable => TrashCheck::Retain,
    };

    Ok(Self {
      home,
      data,
      listener,
      trash,
    })
  }

  fn launch(&self, check: &Check<'_>, cache: &Path) -> io::Result<BrowserRun> {
    let local = self.listener.local_addr()?;
    let address = format!(
      "http://ordinary.test:{}/start?utm_campaign=fixture&fbclid=discard",
      local.port()
    );
    let Ok(mut command) = console_core_external_programs::command_for(check.browser);
    let Ok(()) = console_core_places::set_home(&mut command, &self.home);
    command
      .args(check.arguments)
      .arg(address)
      .env("NO_PROXY", "*")
      .env("no_proxy", "*")
      .env("XDG_CACHE_HOME", cache)
      .env("XDG_DATA_HOME", &self.data)
      .env("LANGUAGE", "fr_BE:de_DE")
      .env("TZ", "Pacific/Honolulu")
      .env_remove("CONSOLE_BROWSER_CHECK_TRASH_ROOT")
      .env("CONSOLE_BROWSER_CHECK", "1")
      .env(
        "CONSOLE_BROWSER_CHECK_TIMEOUT",
        check.seconds.within_limits_subtract(5).to_string(),
      );

    match self.trash {
      TrashCheck::Move => {
        command.env(
          "CONSOLE_BROWSER_CHECK_TRASH_ROOT",
          self.home.join("Downloads/Console Browser"),
        );
      }
      TrashCheck::Retain => {}
    }

    let child = console_operating_system::Effect::run(alongside(), &mut command)?;
    let process = process_descriptor(&child)?;
    Ok(BrowserRun {
      child,
      process,
      visits: Vec::new(),
    })
  }

  fn downloads(&self) -> io::Result<()> {
    verify_downloads(&self.home, &self.data, self.trash)?;

    match self.trash {
      TrashCheck::Move => println!(
        "The selected download and its metadata moved to Trash. The other ID stayed in Downloads."
      ),
      TrashCheck::Retain => {
        println!("Two downloads named report.txt kept separate IDs and contents.")
      }
    }

    Ok(())
  }
}

struct BrowserRun {
  child: BoundToParent,
  process: OwnedFd,
  visits: Vec<Visit>,
}

impl BrowserRun {
  fn verify(&self, status: ExitStatus, pages: u32) -> io::Result<()> {
    let visits = &self.visits;
    let () = (status.success()).then_some(()).ok_or_else(|| {
      io::Error::other(format!(
        "Console browser exited with {status} after {visits:?}"
      ))
    })?;

    self.verify_visits(pages)?;
    println!(
      "First-party storage and HTTP-only cookies worked and stayed isolated across workers, standard and private tabs."
    );
    println!("Tracker requests were blocked and a lookalike domain loaded.");
    Ok(())
  }

  fn verify_visits(&self, expected: u32) -> io::Result<()> {
    let visits = &self.visits;
    let reached = match visits.as_slice() {
      [Visit::Start, pages @ ..] => {
        let Ok(count) = fitted::<_, u32>(pages.len());

        match count.cmp(&expected) {
          std::cmp::Ordering::Equal => pages.iter().all(|visit| *visit == Visit::Page),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => false,
        }
      }
      _ => false,
    };

    (reached).then_some(()).ok_or_else(|| {
      io::Error::other(format!(
        "expected /start followed by {} /page visits, got {visits:?}",
        expected
      ))
    })
  }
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
  let mut contents = saved_reports(&root)?;

  match trash {
    TrashCheck::Move => recover_report(&mut contents, data, &root)?,
    TrashCheck::Retain => {}
  }

  compare_reports(contents)
}

fn saved_reports(root: &Path) -> io::Result<Vec<Vec<u8>>> {
  let mut contents = Vec::new();
  let dir = LocalFiles::run(filesystem::read_directory(root))?;

  for entry in dir {
    let found = entry?;
    let report = saved_report(&found)?;
    contents.extend(report);
  }

  Ok(contents)
}

fn saved_report(entry: &filesystem::DirectoryEntry) -> io::Result<Option<Vec<u8>>> {
  let name = entry.file_name();

  match name.to_str() {
    Some(".partial") => {
      let mut staging = LocalFiles::run(filesystem::read_directory(entry.path()))?;
      staging.next().map_or(Ok(None), |_| {
        Err(io::Error::other(
          "a closed tab left download staging behind",
        ))
      })
    }
    Some(_) | None => {
      let _id = download_id(&name)?;
      LocalFiles::run(filesystem::read(entry.path().join("report.txt"))).map(Some)
    }
  }
}

fn recover_report(contents: &mut Vec<Vec<u8>>, data: &Path, root: &Path) -> io::Result<()> {
  match contents.as_slice() {
    [_] => {}
    [] | [_, _, ..] => {
      return Err(io::Error::other(
        "one download should remain after Move to Trash",
      ));
    }
  }

  let recovered = trashed_report(data, root)?;
  contents.push(recovered);
  Ok(())
}

fn compare_reports(mut contents: Vec<Vec<u8>>) -> io::Result<()> {
  contents.sort_unstable();

  match contents.as_slice() {
    [first, second] => ((first.as_slice(), second.as_slice())
      == (FIRST_DOWNLOAD, SECOND_DOWNLOAD))
      .then_some(())
      .ok_or_else(|| io::Error::other("expected two separate downloads named report.txt")),
    [] | [_] | [_, _, _, ..] => Err(io::Error::other(
      "expected two separate downloads named report.txt",
    )),
  }
}

fn trashed_report(data: &Path, root: &Path) -> io::Result<Vec<u8>> {
  let trash = data.join("Trash");
  let id = single_trashed_id(&trash)?;
  let record = trash.join("files").join(&id);
  let details = LocalFiles::run(filesystem::metadata(record.join(".download.json")))?;
  let original = root.join(&id);
  verify_removed(&original)?;
  verify_trash_location(&trash, &id, &original)?;
  details
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::other("Trash did not preserve the download metadata"))?;
  LocalFiles::run(filesystem::read(record.join("report.txt")))
}

fn single_trashed_id(trash: &Path) -> io::Result<Id> {
  let dir = LocalFiles::run(filesystem::read_directory(trash.join("files")))?;
  let entries = dir.collect::<io::Result<Vec<_>>>()?;

  match entries.as_slice() {
    [single] => download_id(&single.file_name()),
    [] | [_, _, ..] => Err(io::Error::other(
      "expected one recoverable download in Trash",
    )),
  }
}

fn verify_trash_location(trash: &Path, id: &Id, original: &Path) -> io::Result<()> {
  let Ok(id_text) = id.as_str();
  let info_name = format!("{id_text}.trashinfo");
  let information = RelativePath::new(Path::new(&info_name)).map_err(io::Error::other)?;
  let info = LocalFiles::run(filesystem::read_text(trash.join("info").join(information)))?;
  let Ok(path) = console_core_file_uniform_resource_locators::escaped(original);
  let location = format!("Path={path}");

  info
    .lines()
    .any(|line| line == location)
    .then_some(())
    .ok_or_else(|| io::Error::other("Trash did not preserve the download restore location"))
}

fn verify_removed(original: &Path) -> io::Result<()> {
  match LocalFiles::run(filesystem::metadata(original)) {
    Ok(_) => Err(io::Error::other(
      "Trashed download still present in Downloads",
    )),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

impl BrowserRun {
  fn wait(
    &mut self,
    listener: &TcpListener,
    until: Instant,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> io::Result<ExitStatus> {
    for _ in 0..WAIT_WAKEUPS {
      let status = console_program_lifetime::LocalChildren::run(self.child.try_wait())?;

      match status {
        Some(exit) => return Ok(exit),
        None => self.next_request(listener, until, clock)?,
      }
    }

    Err(io::Error::other(
      "the browser fixture exceeded its readiness wakeup limit",
    ))
  }

  fn next_request(
    &mut self,
    listener: &TcpListener,
    until: Instant,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> io::Result<()> {
    let Ok(now) = clock.now();
    let wait = timeout(until, now, "Console browser")?;
    let mut watched = [
      WatchSource::from((&self.process, Conditions::READABLE)),
      WatchSource::from((listener, Conditions::READABLE)),
    ];

    match wait_sources(&mut watched, Some(&wait)) {
      Ok(_) => {}
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          return Err(io::Error::from(fault));
        }
      },
    }

    let [process, connection] = watched;
    self.ready(listener, process.observed, connection.observed)
  }

  fn ready(
    &mut self,
    listener: &TcpListener,
    process: Conditions,
    connection: Conditions,
  ) -> io::Result<()> {
    match BrowserChild::from(
      process & (Conditions::READABLE | Conditions::CLOSED | Conditions::FAILED)
        != Conditions::EMPTY,
    ) {
      BrowserChild::Exited => Ok(()),
      BrowserChild::Running => {
        match FixtureListener::from(connection & Conditions::READABLE == Conditions::READABLE) {
          FixtureListener::Ready => self.record(listener),
          FixtureListener::Idle => Ok(()),
        }
      }
    }
  }

  fn record(&mut self, listener: &TcpListener) -> io::Result<()> {
    record(listener, &mut self.visits)?;
    const MAX_VISITS: u32 = 32;
    let Ok(count) = fitted::<_, u32>(self.visits.len());

    (count <= MAX_VISITS)
      .then_some(())
      .ok_or_else(|| io::Error::other("browser fixture exceeded its visit limit"))
  }
}

enum GuestRenderer<'a> {
  Chromium,
  WebKit,
  Servo(Option<&'a str>),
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
  let Ok(started) = clock.now();
  let until = deadline(started, Duration::from_secs(20))?;
  poll_display(path, until, clock, waiter)
}

fn poll_display(
  address: &Path,
  until: Instant,
  clock: &impl MonotonicClock<Instant = Instant>,
  waiter: &mut impl Clock,
) -> io::Result<()> {
  for _ in 0..1000 {
    let Ok(now) = clock.now();
    let remaining = until.checked_duration_since(now).ok_or_else(|| {
      let Ok(problem) = timed_out("Weston");
      problem
    })?;
    let ready = console_operating_system::sockets::availability(address)?;

    match ready {
      console_operating_system::sockets::Availability::Connected => return Ok(()),
      console_operating_system::sockets::Availability::Starting => {
        let Ok(()) = waiter.pause(PAUSE.min(remaining));
      }
    }
  }

  let Ok(expired) = timed_out("Weston");

  Err(expired)
}

fn guest(browser: &Path, renderer: GuestRenderer<'_>) -> io::Result<()> {
  let _ = LocalFiles::run(filesystem::read_text("/etc/console-test-vm"))
    .map_err(|_| io::Error::other(VM_COMMANDS))?;
  let clock = SystemMonotonicClock;
  let display = guest_display()?;
  let Ok(mut waiter) = LiveClock::started();
  wait_for_display(&display, &clock, &mut waiter)?;
  check_guest(browser, renderer, &clock)?;

  println!("{PASSED}");
  Ok(())
}

fn check_guest(
  browser: &Path,
  renderer: GuestRenderer<'_>,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> io::Result<()> {
  let custom;
  let (arguments, pages, seconds): (&[&str], u32, u64) = match renderer {
    GuestRenderer::WebKit => (&["--webkit-test"], 5, 205),
    GuestRenderer::Chromium => (&["--smoke-test"], 4, 155),
    GuestRenderer::Servo(None) => (&["--servo-test"], 5, 205),
    GuestRenderer::Servo(Some(worker)) => {
      custom = ["--servo-test", "--servo-worker", worker];
      (&custom, 5, 205)
    }
  };

  check(
    Check {
      browser,
      arguments,
      pages,
      seconds,
    },
    clock,
  )
}

fn run() -> io::Result<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let words: Vec<&str> = args.iter().map(String::as_str).collect();

  match words.as_slice() {
    ["--guest-webkit", browser] => guest(Path::new(browser), GuestRenderer::WebKit),
    ["--guest-chromium", browser] => guest(Path::new(browser), GuestRenderer::Chromium),
    ["--guest-servo", browser] => guest(Path::new(browser), GuestRenderer::Servo(None)),
    ["--guest-servo", browser, worker] => {
      guest(Path::new(browser), GuestRenderer::Servo(Some(worker)))
    }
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
