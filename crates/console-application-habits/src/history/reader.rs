//! Read SQLite using the desktop's existing system tool. A private snapshot
//! lets a browser keep its exclusive SQLite lock while still recording visits.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_core_external_programs::Program;
use console_core_never::Never;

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

pub(super) fn counts(
  sqlite: &OsStr,
  profile: &Profile,
  bounds: Bounds,
) -> Result<Vec<Count>, Failure> {
  let Ok(sql) = query(profile.family, bounds);

  match run(sqlite, &profile.database, &sql, &["-readonly"]) {
    Err(Failure::Locked) => {
      let snapshot = Snapshot::new(&profile.database)?;
      let Ok(database) = snapshot.database();

      run(sqlite, &database, &sql, &[])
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
      .saturating_mul(MICROS_PER_SECOND)
      .saturating_add(epoch)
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

fn run(sqlite: &OsStr, database: &Path, sql: &str, mode: &[&str]) -> Result<Vec<Count>, Failure> {
  let Ok(mut command) = Program::Timeout.command();
  let output = command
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
    .arg(sql)
    .output()?;

  match output.status.success().then_some(()) {
    Some(()) => output
      .stdout
      .split(|byte| *byte == b'\n')
      .filter(|line| !line.is_empty())
      .map(decode)
      .collect(),
    None => {
      let locked = std::str::from_utf8(&output.stderr)
        .is_ok_and(|message| message.contains("locked") || message.contains("readonly"));

      match locked.then_some(()) {
        Some(()) => Err(Failure::Locked),
        None => Err(Failure::Query),
      }
    }
  }
}

fn decode(row: &[u8]) -> Result<Count, Failure> {
  let length = u32::try_from(row.len()).map_err(|_| Failure::RowTooLarge)?;

  match (length <= MAX_ROW_BYTES).then_some(()) {
    Some(()) => serde_json::from_slice(row).map_err(Failure::Data),
    None => Err(Failure::RowTooLarge),
  }
}

struct Snapshot(PathBuf);

impl Snapshot {
  #[cfg_attr(
    dylint_lib = "explicit085_no_shared_temporary",
    expect(
      explicit085_no_shared_temporary,
      reason = "mktemp creates an exclusive directory with an unpredictable name and owner-only permissions"
    )
  )]
  fn empty() -> io::Result<Self> {
    #[cfg_attr(
      dylint_lib = "explicit044_no_ambient_value",
      expect(
        explicit044_no_ambient_value,
        reason = "the configured temporary directory supplies only the parent of the private directory created by mktemp"
      )
    )]
    let configured = std::env::temp_dir();
    let root = match (configured == Path::new("/tmp")).then_some(()) {
      Some(()) => PathBuf::from("/var/tmp"),
      None => configured,
    };
    let Ok(mut mktemp) = Program::Mktemp.command();
    let output = mktemp
      .args(["-d", "--"])
      .arg(root.join("console-habits-history.XXXXXXXXXX"))
      .output()?;

    match (
      output.status.success().then_some(()),
      output.stdout.strip_suffix(b"\n"),
    ) {
      (Some(()), Some([_, ..])) => {
        let mut path = output.stdout;
        let _newline = path.pop();
        Ok(Self(PathBuf::from(OsString::from_vec(path))))
      }
      (None, _) | (Some(()), Some([]) | None) => Err(io::Error::other(
        "could not create a private history snapshot",
      )),
    }
  }

  fn new(source: &Path) -> io::Result<Self> {
    let snapshot = Self::empty()?;
    let Ok(database) = snapshot.database();
    let files = ["", "-wal", "-journal"].map(|suffix| {
      let Ok(from) = sidecar(source, suffix);
      let Ok(to) = sidecar(&database, suffix);

      (from, to)
    });
    let [main, wal, journal] = &files;
    let before_main = stamp(&main.0)?;
    let before_wal = stamp(&wal.0)?;
    let before_journal = stamp(&journal.0)?;
    let stamps = [before_main, before_wal, before_journal];

    for ((from, to), before) in files.iter().zip(&stamps) {
      match before {
        Some(_) => {
          let _copied = fs::copy(from, to)?;
        }
        None => {}
      }
    }

    for ((original, _), before) in files.iter().zip(stamps) {
      let after = stamp(original)?;

      match (before != after).then_some(()) {
        Some(()) => return Err(io::Error::other("browser history changed while being read")),
        None => {}
      }
    }

    Ok(snapshot)
  }

  fn database(&self) -> Result<PathBuf, Never> {
    Ok(self.0.join("history.sqlite"))
  }
}

impl Drop for Snapshot {
  fn drop(&mut self) {
    match fs::remove_dir_all(&self.0) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("Habits could not remove a private history snapshot: {fault}")
      }
    }
  }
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

fn stamp(path: &Path) -> io::Result<Option<Stamp>> {
  match fs::metadata(path) {
    Ok(file) => Ok(Some(Stamp::from(file))),
    Err(fault) => match (fault.kind() == io::ErrorKind::NotFound).then_some(()) {
      Some(()) => Ok(None),
      None => Err(fault),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::activity::{BrowserHistory, Coverage, Scope};
  use std::io::{BufRead, BufReader, Write};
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
    let _sqlite = match Program::Sqlite3.provide() {
      Ok(command) => command,
      Err(_unavailable) => return Ok(()),
    };
    let fixture = Snapshot::empty()?;
    let wolf = fixture.0.join(".librewolf");
    let nested = wolf.join("nested/profile");
    let config = fixture.0.join("configured");
    let chromium = config.join("chromium/Profile 2");
    let broken = config.join("chromium/Profile 3");
    fs::create_dir_all(&nested)?;
    fs::create_dir_all(&chromium)?;
    fs::create_dir_all(&broken)?;
    console_core_atomic_writes::whole(
      &wolf.join("profiles.ini"),
      b"[InstallSomething]\nPath=bad\n[Profile0]\nIsRelative=1\nPath=nested/profile\n",
    )
    .map_err(io::Error::other)?;
    std::os::unix::fs::symlink(&chromium, config.join("chromium/Duplicate"))?;
    console_core_atomic_writes::whole(&broken.join("History"), b"unreadable database")
      .map_err(io::Error::other)?;
    let wolf_db = nested.join("places.sqlite");
    let chrome_db = chromium.join("History");
    let original = [(wolf_db, GECKO_SETUP), (chrome_db, CHROMIUM_SETUP)];

    for (db, sql) in &original {
      let Ok(mut sqlite) = Program::Sqlite3.command();
      let status = sqlite.args(["-batch", "-bail"]).arg(db).arg(sql).status()?;
      assert!(status.success());
    }

    let progress = std::sync::atomic::AtomicU32::new(0);
    let Ok(history) = super::super::read(&fixture.0, &config, BOUNDS, |update| {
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

  #[test]
  fn reads_committed_wal_visits_under_an_exclusive_browser_lock() -> io::Result<()> {
    let sqlite = match Program::Sqlite3.provide() {
      Ok(command) => command,
      Err(_unavailable) => return Ok(()),
    };
    let fixture = Snapshot::empty()?;
    let profile = Profile {
      database: fixture.0.join("History"),
      family: Family::Chromium,
    };
    let Ok(mut timeout) = Program::Timeout.command();
    let mut holding = timeout
      .arg("10s")
      .arg(sqlite.get_program())
      .args(["-batch", "-bail"])
      .arg(&profile.database)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()?;
    let mut input = holding
      .stdin
      .take()
      .ok_or_else(|| io::Error::other("SQLite stdin"))?;
    let pipe = holding
      .stdout
      .take()
      .ok_or_else(|| io::Error::other("SQLite stdout"))?;
    writeln!(
      input,
      "PRAGMA locking_mode=EXCLUSIVE; PRAGMA journal_mode=WAL; {CHROMIUM_SETUP}"
    )?;
    let mut output = BufReader::new(pipe);
    let mut line = String::new();
    let _read_mode = output.read_line(&mut line)?;
    assert_eq!(line.trim(), "exclusive");
    line.clear();
    let _read_journal = output.read_line(&mut line)?;
    assert_eq!(line.trim(), "wal");
    writeln!(input, "SELECT 'ready';")?;
    line.clear();
    let _ready = output.read_line(&mut line)?;
    assert_eq!(line.trim(), "ready");
    let Ok(sql) = query(profile.family, BOUNDS);
    let direct = run(
      sqlite.get_program(),
      &profile.database,
      &sql,
      &["-readonly"],
    );
    assert!(matches!(direct, Err(Failure::Locked)));

    let result = counts(sqlite.get_program(), &profile, BOUNDS)
      .map_err(|fault| io::Error::other(fault.to_string()));
    drop(input);
    let status = holding.wait()?;
    assert!(status.success());
    let found = result?;
    assert!(matches!(found.as_slice(), [row] if row.visits == 2));

    Ok(())
  }
}
