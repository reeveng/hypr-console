//! Read SQLite using the desktop's existing system tool. A private snapshot
//! lets a browser keep its exclusive SQLite lock while still recording visits.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fmt;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_operating_system_temporary_directories::{
  LocalTemporaryDirectories, configured_root, private_under,
};

use super::profiles::{Family, Profile};
use super::{Bounds, Count};

const CHROMIUM_EPOCH: u64 = 11_644_473_600_000_000;
const MICROS_PER_SECOND: u64 = 1_000_000;
const MAX_ROW_BYTES: u32 = 16 * 1024 * 1024;

pub(super) enum Failure {
  Io(io::Error),
  Locked,
  Query,
  RowTooLarge,
  Data(serde_json::Error),
}

impl From<io::Error> for Failure {
  fn from(fault: io::Error) -> Self {
    Self::Io(fault)
  }
}

impl fmt::Display for Failure {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Io(fault) => write!(out, "{fault}"),
      Self::Locked => write!(out, "browser history database is locked"),
      Self::Query => write!(out, "could not query a browser history database"),
      Self::RowTooLarge => write!(out, "browser history contains an oversized entry"),
      Self::Data(fault) => write!(
        out,
        "could not decode browser history at line {}",
        fault.line()
      ),
    }
  }
}

pub(super) trait HistoryServices {
  type Files: FileSystem;

  fn files(&mut self) -> &mut Self::Files;

  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;

  fn snapshot_directory(&mut self) -> io::Result<PathBuf>;
}

pub(super) struct LocalHistory {
  files: LocalFiles,
  programs: LocalPrograms,
}

impl LocalHistory {
  pub(super) fn run<Value, Error>(
    effect: impl Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub(super) fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      Ok(Self {
        files: LocalFiles,
        programs: LocalPrograms,
      })
    }
  }
}

impl HistoryServices for LocalHistory {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    self.programs.capture(command)
  }

  fn snapshot_directory(&mut self) -> io::Result<PathBuf> {
    let Ok(configured) = LocalTemporaryDirectories::run(configured_root());

    let root = match configured.as_deref() {
      Some(at) => match at.cmp(Path::new("/tmp")) {
        Ordering::Equal => Path::new("/var/tmp"),
        Ordering::Less | Ordering::Greater => at,
      },
      None => Path::new("/var/tmp"),
    };

    LocalTemporaryDirectories::run(private_under(root, "habits-history"))
      .map_err(io::Error::other)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn counts<'history, Dependency: HistoryServices>(
  sqlite: &'history OsStr,
  profile: &'history Profile,
  bounds: Bounds,
) -> impl Effect<Vec<Count>, Failure, Dependency> + 'history {
  move |services: &mut Dependency| read_counts(sqlite, profile, bounds, services)
}

fn read_counts(
  sqlite: &OsStr,
  profile: &Profile,
  bounds: Bounds,
  services: &mut impl HistoryServices,
) -> Result<Vec<Count>, Failure> {
  let Ok(sql) = query(profile.family, bounds);

  match run(sqlite, &profile.database, &sql, &["-readonly"], services) {
    Err(Failure::Locked) => {
      let snapshot = Snapshot::empty(services)?;
      let result = snapshot.query(sqlite, &profile.database, &sql, services);
      let Ok(()) = snapshot.0.cleanup().run(services.files());

      result
    }
    Ok(rows) => Ok(rows),
    Err(fault @ (Failure::Io(_) | Failure::Query | Failure::RowTooLarge | Failure::Data(_))) => {
      Err(fault)
    }
  }
}

fn query(family: Family, bounds: Bounds) -> Result<String, Never> {
  let (epoch, time, source, visible) = match family {
    Family::Gecko => (
      0,
      "v.visit_date",
      "moz_historyvisits v JOIN moz_places p ON p.id = v.place_id",
      "p.hidden = 0 AND v.visit_type IN (1, 2, 3, 5, 6, 9)",
    ),
    Family::Chromium => (
      CHROMIUM_EPOCH,
      "v.visit_time",
      "visits v JOIN urls p ON p.id = v.url",
      "(v.transition & 536870912) != 0 AND (v.transition & 255) NOT IN (3, 4, 10)",
    ),
  };
  let scale = |seconds: u64| {
    seconds
      .within_limits_multiply(MICROS_PER_SECOND)
      .within_limits_add(epoch)
  };
  let today = scale(bounds.today);
  let week = scale(bounds.week);
  let month = scale(bounds.month);
  let end = scale(bounds.end);

  Ok(format!(
    "PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; \
     SELECT json_object('url', url, 'title', title, 'bucket', bucket, 'visits', visits) FROM (\
     SELECT p.url, COALESCE(p.title, '') AS title, \
     CASE WHEN {time} >= {today} THEN 'today' WHEN {time} >= {week} THEN 'week' ELSE 'month' END AS bucket, \
     COUNT(*) AS visits FROM {source} WHERE {time} >= {month} AND {time} < {end} \
     AND {visible} AND (p.url GLOB 'http://*' OR p.url GLOB 'https://*') GROUP BY p.id, bucket);"
  ))
}

fn run(
  sqlite: &OsStr,
  database: &Path,
  sql: &str,
  mode: &[&str],
  services: &mut impl HistoryServices,
) -> Result<Vec<Count>, Failure> {
  let Ok(mut command) = Program::Timeout.command();
  command
    .args(["--kill-after=1s", "5s"])
    .arg(sqlite)
    .args([
      "-safe",
      "-batch",
      "-bail",
      "-list",
      "-noheader",
      "-init",
      "/dev/null",
    ])
    .args(mode)
    .args(["-cmd", ".timeout 150"])
    .arg(database)
    .arg(sql);
  let output = services.capture(&mut command)?;

  match output.status.code() {
    Some(0) => output
      .stdout
      .split(|byte| *byte == b'\n')
      .reject(|line| line.is_empty())
      .map(decode)
      .collect(),
    Some(_) | None => match std::str::from_utf8(&output.stderr) {
      Ok(diagnostic) => {
        let reason = ["locked", "readonly"]
          .into_iter()
          .find(|word| diagnostic.contains(*word));

        run_diagnostic(reason)
      }
      Err(_unreadable) => Err(Failure::Query),
    },
  }
}

fn run_diagnostic(reason: Option<&str>) -> Result<Vec<Count>, Failure> {
  match reason {
    Some("locked" | "readonly") => Err(Failure::Locked),
    Some(_) | None => Err(Failure::Query),
  }
}

fn decode(row: &[u8]) -> Result<Count, Failure> {
  let length = u32::try_from(row.len()).map_err(|_too_large| Failure::RowTooLarge)?;

  match length.cmp(&MAX_ROW_BYTES) {
    Ordering::Less | Ordering::Equal => serde_json::from_slice(row).map_err(Failure::Data),
    Ordering::Greater => Err(Failure::RowTooLarge),
  }
}

struct Snapshot(TemporaryPath);

impl Snapshot {
  fn empty(services: &mut impl HistoryServices) -> io::Result<Self> {
    let path = services.snapshot_directory()?;
    let Ok(snapshot) = TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("removing private history snapshot: {fault}")
    });

    Ok(Self(snapshot))
  }

  fn query(
    &self,
    sqlite: &OsStr,
    source: &Path,
    sql: &str,
    services: &mut impl HistoryServices,
  ) -> Result<Vec<Count>, Failure> {
    let Ok(database) = self.database();
    Self::copy_from(source, &database, services.files())?;

    run(sqlite, &database, sql, &[], services)
  }

  fn copy_from(
    source: &Path,
    database: &Path,
    filesystem: &mut impl FileSystem,
  ) -> io::Result<()> {
    let files = ["", "-wal", "-journal"].map(|suffix| {
      let Ok(from) = sidecar(source, suffix);
      let Ok(to) = sidecar(database, suffix);

      (from, to)
    });
    let before = snapshot_stamps(&files, filesystem)?;
    copy_present(&files, &before, filesystem)?;
    let after = snapshot_stamps(&files, filesystem)?;

    match Equality::from(before == after) {
      Equality::Unequal => Err(io::Error::other("browser history changed while being read")),
      Equality::Equal => Ok(()),
    }
  }

  fn database(&self) -> Result<PathBuf, Never> {
    Ok(self.0.join("history.sqlite"))
  }
}

fn snapshot_stamps(
  files: &[(PathBuf, PathBuf); 3],
  filesystem: &mut impl FileSystem,
) -> io::Result<[SnapshotFile; 3]> {
  let [main, wal, journal] = files;
  let database = stamp(&main.0, filesystem)?;
  let log = stamp(&wal.0, filesystem)?;
  let rollback = stamp(&journal.0, filesystem)?;
  Ok([database, log, rollback])
}

fn copy_present(
  files: &[(PathBuf, PathBuf); 3],
  stamps: &[SnapshotFile; 3],
  filesystem: &mut impl FileSystem,
) -> io::Result<()> {
  for ((from, to), before) in files.iter().zip(stamps) {
    match before {
      SnapshotFile::Present(_) => {
        let _copied = filesystem::copy(from, to).run(filesystem)?;
      }
      SnapshotFile::Absent => {}
    }
  }

  Ok(())
}

fn sidecar(database: &Path, suffix: &str) -> Result<PathBuf, Never> {
  let mut name = database.as_os_str().to_os_string();
  name.push(suffix);
  Ok(PathBuf::from(name))
}

#[derive(PartialEq, Eq)]
struct Stamp {
  device: u64,
  inode: u64,
  length: u64,
  changed: (i64, i64),
  modified: (i64, i64),
}

impl From<Metadata> for Stamp {
  fn from(file: Metadata) -> Self {
    Self {
      device: file.dev(),
      inode: file.ino(),
      length: file.len(),
      changed: (file.ctime(), file.ctime_nsec()),
      modified: (file.mtime(), file.mtime_nsec()),
    }
  }
}

#[derive(PartialEq, Eq)]
enum SnapshotFile {
  Present(Stamp),
  Absent,
}

fn stamp(path: &Path, files: &mut impl FileSystem) -> io::Result<SnapshotFile> {
  match filesystem::metadata(path).run(files) {
    Ok(file) => Ok(SnapshotFile::Present(Stamp::from(file))),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(SnapshotFile::Absent),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::activity::{BrowserHistory, Coverage, Scope};
  use console_program_lifetime::{Cause, Detached, Exit, LocalChildren, acquire_release, let_go};

  use std::io::{BufReader, Write};
  use std::process::Stdio;

  const BOUNDS: Bounds = Bounds {
    month: 10,
    week: 20,
    today: 30,
    end: 40,
  };
  const GECKO_SETUP: &str = "
    CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, hidden INTEGER);
    CREATE TABLE moz_historyvisits (place_id INTEGER, visit_date INTEGER, visit_type INTEGER);
    INSERT INTO moz_places VALUES
      (1, 'https://example.org/one', 'First page', 0),
      (2, 'https://example.org/two', NULL, 0),
      (3, 'https://example.org/hidden', 'Hidden page', 1),
      (4, 'file:///private', 'Local file', 0);
    INSERT INTO moz_historyvisits VALUES
      (1, 30000000, 1), (1, 20000000, 2), (1, 10000000, 3),
      (1, 40000000, 1), (1, 9999999, 1), (1, 31000000, 7),
      (2, 31000000, 1), (3, 31000000, 1), (4, 31000000, 1);
  ";
  const CHROMIUM_SETUP: &str = "
    CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
    CREATE TABLE visits (url INTEGER, visit_time INTEGER, transition INTEGER);
    INSERT INTO urls VALUES (1, 'https://example.org/one', 'First page');
    INSERT INTO visits VALUES
      (1, 11644473630000000, 536870912),
      (1, 11644473631000000, 536870913),
      (1, 11644473632000000, 536870915),
      (1, 11644473633000000, 0);
  ";

  #[test]
  fn reads_registered_librewolf_and_chromium_profiles_and_ranks_by_local_date() -> io::Result<()>
  {
    let _sqlite =
      match console_device_external_programs::LocalPrograms::run(Program::Sqlite3.provide()) {
        Ok(command) => command,
        Err(_unavailable) => return Ok(()),
      };
    let fixture = LocalHistory::run(Snapshot::empty)?;
    let config = prepare_profiles(&fixture)?;
    check_rankings(&fixture, &config)
  }

  fn prepare_profiles(fixture: &Snapshot) -> io::Result<PathBuf> {
    let wolf = fixture.0.join(".librewolf");
    let nested = wolf.join("nested/profile");
    let config = fixture.0.join("configured");
    let chromium = config.join("chromium/Profile 2");
    let broken = config.join("chromium/Profile 3");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(&nested),
    )?;
    let wolf_db = prepare_wolf_db(&wolf, &nested, &config, &chromium, &broken)?;
    let chrome_db = chromium.join("History");
    let original = [(wolf_db, GECKO_SETUP), (chrome_db, CHROMIUM_SETUP)];

    for (db, sql) in &original {
      let Ok(mut sqlite) = Program::Sqlite3.command();
      let status = console_program_lifetime::Effect::run(
        console_program_lifetime::wait_for_exit(),
        sqlite.args(["-batch", "-bail"]).arg(db).arg(sql),
      )?;
      assert!(status.success());
    }

    Ok(config)
  }

  fn check_rankings(fixture: &Snapshot, config: &Path) -> io::Result<()> {
    let progress = std::sync::atomic::AtomicU32::new(0);
    let Ok(history) = super::super::read(&fixture.0, config, BOUNDS, |update| {
      let Ok(view) = update.view(Scope::Month);
      assert!(matches!(
        view,
        BrowserHistory::Pages {
          ranked: [_, ..],
          coverage: Coverage::Loading
        }
      ));
      let _seen = progress.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
      Ok(())
    });
    assert!(progress.load(std::sync::atomic::Ordering::SeqCst) > 0);

    for (scope, expected) in [(Scope::Today, 3), (Scope::Week, 4), (Scope::Month, 5)] {
      let Ok(view) = history.view(scope);

      match view {
        BrowserHistory::Pages {
          ranked: [first, second],
          coverage: Coverage::Incomplete,
        } => {
          assert_eq!(first.title.as_ref(), "First page");
          assert_eq!(first.url.as_ref(), "https://example.org/one");
          assert_eq!(first.visits, expected);
          assert_eq!(second.url.as_ref(), "https://example.org/two");
          assert_eq!(second.visits, 1);
        }
        BrowserHistory::Pages { .. } | BrowserHistory::Loading | BrowserHistory::Message(_) => {
          return Err(io::Error::other(
            "expected two ranked pages and a partial read notice",
          ));
        }
      }
    }

    Ok(())
  }

  #[cfg(test)]
  fn prepare_wolf_db(
    wolf: &PathBuf,
    nested: &PathBuf,
    config: &PathBuf,
    chromium: &PathBuf,
    broken: &PathBuf,
  ) -> io::Result<PathBuf> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(chromium),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(broken),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &wolf.join("profiles.ini"),
      b"[InstallSomething]\nPath=bad\n[Profile0]\nIsRelative=1\nPath=nested/profile\n",
    ))
    .map_err(io::Error::other)?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(
        chromium,
        config.join("chromium/Duplicate"),
      ),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &broken.join("History"),
      b"unreadable database",
    ))
    .map_err(io::Error::other)?;
    Ok(nested.join("places.sqlite"))
  }

  #[test]
  fn reads_committed_wal_visits_under_an_exclusive_browser_lock() -> io::Result<()> {
    let sqlite =
      match console_device_external_programs::LocalPrograms::run(Program::Sqlite3.provide()) {
        Ok(command) => command,
        Err(_unavailable) => return Ok(()),
      };
    let fixture = LocalHistory::run(Snapshot::empty)?;
    let profile = Profile {
      database: fixture.0.join("History"),
      family: Family::Chromium,
    };
    let Ok(mut timeout) = Program::Timeout.command();
    timeout
      .arg("10s")
      .arg(sqlite.get_program())
      .args(["-batch", "-bail"])
      .arg(&profile.database)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped());

    locked_profile(&mut timeout, sqlite.get_program(), &profile)
  }

  fn check_outcome(outcome: Exit<(), io::Error>) -> io::Result<()> {
    match outcome {
      Exit::Success(()) => Ok(()),
      Exit::Failure(Cause::Fail(fault)) => Err(fault),
      Exit::Failure(cause) => Err(io::Error::other(cause.to_string())),
    }
  }

  fn locked_profile(timeout: &mut Command, sqlite: &OsStr, profile: &Profile) -> io::Result<()> {
    let Ok(sqlite_process) = acquire_release(
      |command: &mut Command| let_go().run(command),
      wait_for_sqlite,
    );
    let outcome = sqlite_process.scoped(timeout, |_, holding| {
      match read_locked_profile(holding, sqlite, profile) {
        Ok(()) => Exit::Success(()),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    });

    check_outcome(outcome)
  }

  fn wait_for_sqlite(mut holding: Detached, _exit: &Exit<(), io::Error>) -> io::Result<()> {
    let status = LocalChildren::run(holding.wait())?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!("SQLite exited with {status}"))),
    }
  }

  fn read_locked_profile(
    holding: &mut Detached,
    sqlite: &OsStr,
    profile: &Profile,
  ) -> io::Result<()> {
    let mut input = prepare_writer(holding)?;
    verify_locked(&mut input, holding)?;
    let Ok(sql) = query(profile.family, BOUNDS);
    let direct = LocalHistory::run(|services: &mut LocalHistory| {
      run(sqlite, &profile.database, &sql, &["-readonly"], services)
    });
    assert!(matches!(direct, Err(Failure::Locked)));

    let found = LocalHistory::run(counts(sqlite, profile, BOUNDS))
      .map_err(|fault| io::Error::other(fault.to_string()))?;
    assert!(matches!(found.as_slice(), [row] if row.visits == 2));
    Ok(())
  }

  fn prepare_writer(holding: &mut Detached) -> io::Result<std::process::ChildStdin> {
    let Ok(stdin) = holding.take_stdin();
    let mut input = stdin.ok_or_else(|| io::Error::other("SQLite stdin"))?;
    writeln!(
      input,
      "PRAGMA locking_mode=EXCLUSIVE; PRAGMA journal_mode=WAL; {CHROMIUM_SETUP}"
    )?;
    Ok(input)
  }

  fn verify_locked(input: &mut impl Write, holding: &mut Detached) -> io::Result<()> {
    let Ok(stdout) = holding.take_stdout();
    let pipe = stdout.ok_or_else(|| io::Error::other("SQLite stdout"))?;
    let output = console_operating_system_processes::pipe::TimedReader::new(
      std::os::fd::OwnedFd::from(pipe),
      console_core_time::Duration::from_secs(10),
    )?;
    let Ok(mut lines) = console_core_bounded_reads::text_lines(BufReader::new(output), 128);
    check_lock_messages(input, &mut lines)
  }

  fn check_lock_messages(
    input: &mut impl Write,
    lines: &mut impl Iterator<Item = io::Result<String>>,
  ) -> io::Result<()> {
    let mode = lines.next().transpose()?;
    assert_eq!(mode.as_deref(), Some("exclusive"));
    let journal = lines.next().transpose()?;
    assert_eq!(journal.as_deref(), Some("wal"));
    writeln!(input, "SELECT 'ready';")?;
    let ready = lines.next().transpose()?;
    assert_eq!(ready.as_deref(), Some("ready"));
    Ok(())
  }
}
