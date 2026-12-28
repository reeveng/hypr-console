//! Official Arch repositories stay thirty days behind the archive.
//!
//! A package published today is somebody else's problem for a month. The
//! snapshot is the Arch Linux Archive for that day, written into the core,
//! extra and multilib sections. pacman is only asked to move forward, so a
//! machine already newer than the snapshot waits until the archive catches
//! the packages it has. A full system upgrade is the transaction that carries
//! `-Su` or `--sysupgrade`. Installing one named package is not.

use std::cmp::Ordering;

use console_core_never::Never;
use console_core_time::Date;
use console_operating_system_wall_clock::UnixTime;

pub const LAG: u16 = 30;

pub const ROOM: u64 = 5 * 1024 * 1024 * 1024;

pub const SYSTEM_UPGRADE_VARIABLE: &str = "CONSOLE_SYSTEM_UPGRADE";

pub const SYSTEM_UPGRADE_GRANTED: &str = "1";

const ARCHIVE_HOST: &str = "archive.archlinux.org";

const DAY: u64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
  Enough,
  Short,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invocation {
  SystemUpgrade,
  Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
  Ready,
  Missing,
}

pub struct LaggedConfiguration<'a> {
  pub configuration: &'a str,
  pub server: &'a str,
}

pub fn room(available: u64) -> Result<Room, Never> {
  Ok(match available.cmp(&ROOM) {
    Ordering::Less => Room::Short,
    Ordering::Equal | Ordering::Greater => Room::Enough,
  })
}

pub fn date_from_unix(time: UnixTime) -> Result<Date, Never> {
  let seconds = match time {
    UnixTime::SinceEpoch(duration) => duration.as_secs(),
    UnixTime::BeforeEpoch(_) => 0,
  };
  let days = match seconds.checked_div(DAY) {
    Some(whole) => whole,
    None => 0,
  };

  civil_from_unix_days(days)
}

pub fn earlier(date: Date, days: u16) -> Result<Date, Never> {
  (0..days).try_fold(date, |cursor, _day| step_back(cursor))
}

pub fn server(date: &Date) -> Result<String, Never> {
  Ok(format!(
    "https://{ARCHIVE_HOST}/repos/{:04}/{:02}/{:02}/$repo/os/$arch",
    date.year, date.month, date.day
  ))
}

pub fn lagged_configuration(lagged: LaggedConfiguration<'_>) -> Result<String, Never> {
  let mut written = String::new();
  let mut section = Official::No;

  for line in lagged.configuration.lines() {
    let Ok(()) = write_lagged(
      &mut written,
      &mut section,
      LaggedLine {
        line,
        server: lagged.server,
      },
    );
  }

  Ok(written)
}

pub fn official_repositories(conf: &str) -> Result<Coverage, Never> {
  let mut section = Repo::Other;
  let mut seen = SeenRepos {
    core: Seen::No,
    extra: Seen::No,
  };

  for line in conf.lines() {
    let Ok(()) = note_repository(&mut section, &mut seen, line);
  }

  Ok(match (seen.core, seen.extra) {
    (Seen::Yes, Seen::Yes) => Coverage::Ready,
    (Seen::Yes, Seen::No) | (Seen::No, Seen::Yes) | (Seen::No, Seen::No) => Coverage::Missing,
  })
}

pub fn invocation(arguments: &[&str]) -> Result<Invocation, Never> {
  let mut scan = Scan {
    sync: Sync::Unseen,
    upgrade: Upgrade::No,
  };
  let mut words = arguments.iter();
  let _program = words.next();

  for word in words {
    let Ok(next) = see(scan, word);
    scan = next;
  }

  Ok(match scan.upgrade {
    Upgrade::Yes => Invocation::SystemUpgrade,
    Upgrade::No => Invocation::Other,
  })
}

#[derive(Clone, Copy)]
enum Official {
  Yes,
  No,
}

#[derive(Clone, Copy)]
enum RepositoryLine {
  Mirror,
  Kept,
}

#[derive(Clone, Copy)]
enum Repo {
  Core,
  Extra,
  Other,
}

#[derive(Clone, Copy)]
enum Seen {
  Yes,
  No,
}

struct SeenRepos {
  core: Seen,
  extra: Seen,
}

#[derive(Clone, Copy)]
enum ArchiveLine {
  Yes,
  No,
}

impl From<bool> for ArchiveLine {
  fn from(mentions: bool) -> Self {
    match mentions {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Clone, Copy)]
enum Sync {
  Seen,
  Unseen,
}

#[derive(Clone, Copy)]
enum Upgrade {
  Yes,
  No,
}

struct Scan {
  sync: Sync,
  upgrade: Upgrade,
}

struct LaggedLine<'a> {
  line: &'a str,
  server: &'a str,
}

struct Opened<'a> {
  line: &'a str,
  name: &'a str,
  server: &'a str,
}

fn write_lagged(
  written: &mut String,
  section: &mut Official,
  line: LaggedLine<'_>,
) -> Result<(), Never> {
  let Ok(name) = section_name(line.line);

  match name {
    Some(name_2) => open_official(
      written,
      section,
      Opened {
        line: line.line,
        name: name_2,
        server: line.server,
      },
    ),
    None => keep_or_drop(written, *section, line.line),
  }
}

fn open_official(
  written: &mut String,
  section: &mut Official,
  opened: Opened<'_>,
) -> Result<(), Never> {
  let Ok(found) = official_section(opened.name);
  *section = found;
  written.push_str(opened.line);
  written.push('\n');

  match *section {
    Official::Yes => {
      written.push_str("Server = ");
      written.push_str(opened.server);
      written.push('\n');
    }
    Official::No => {}
  }

  Ok(())
}

fn keep_or_drop(written: &mut String, section: Official, line: &str) -> Result<(), Never> {
  let Ok(kind) = repository_line(line);

  match (section, kind) {
    (Official::Yes, RepositoryLine::Mirror) => {}
    (Official::Yes, RepositoryLine::Kept)
    | (Official::No, RepositoryLine::Mirror | RepositoryLine::Kept) => {
      written.push_str(line);
      written.push('\n');
    }
  }

  Ok(())
}

fn note_repository(section: &mut Repo, seen: &mut SeenRepos, line: &str) -> Result<(), Never> {
  let Ok(name) = section_name(line);

  match name {
    Some(name_2) => {
      let Ok(found) = repo(name_2);
      *section = found;

      Ok(())
    }
    None => note_archive(*section, seen, line),
  }
}

fn note_archive(section: Repo, seen: &mut SeenRepos, line: &str) -> Result<(), Never> {
  let Ok(archive) = archive_line(line);

  match (section, archive) {
    (Repo::Core, ArchiveLine::Yes) => seen.core = Seen::Yes,
    (Repo::Extra, ArchiveLine::Yes) => seen.extra = Seen::Yes,
    (Repo::Other, ArchiveLine::Yes)
    | (Repo::Core | Repo::Extra | Repo::Other, ArchiveLine::No) => {}
  }

  Ok(())
}

fn official_section(name: &str) -> Result<Official, Never> {
  Ok(match name {
    "core" | "extra" | "multilib" => Official::Yes,
    _ => Official::No,
  })
}

fn repo(name: &str) -> Result<Repo, Never> {
  Ok(match name {
    "core" => Repo::Core,
    "extra" => Repo::Extra,
    _ => Repo::Other,
  })
}

enum Filled {
  Empty,
  Present,
}

impl From<bool> for Filled {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Present,
    }
  }
}

fn section_name(line: &str) -> Result<Option<&str>, Never> {
  let rest = match line.trim().strip_prefix('[') {
    Some(rest) => rest,
    None => return Ok(None),
  };

  named_section(rest)
}

fn named_section(rest: &str) -> Result<Option<&str>, Never> {
  let name = match rest.split(']').next() {
    Some(name) => name.trim(),
    None => return Ok(None),
  };

  Ok(match Filled::from(name.is_empty()) {
    Filled::Empty => None,
    Filled::Present => Some(name),
  })
}

fn repository_line(line: &str) -> Result<RepositoryLine, Never> {
  let trimmed = line.trim();
  let Ok(server) = directive(Sought {
    line: trimmed,
    word: "Server",
  });
  let Ok(include) = directive(Sought {
    line: trimmed,
    word: "Include",
  });

  Ok(match (server, include) {
    (Directive::Named, Directive::Named | Directive::Other)
    | (Directive::Other, Directive::Named) => RepositoryLine::Mirror,
    (Directive::Other, Directive::Other) => RepositoryLine::Kept,
  })
}

#[derive(Clone, Copy)]
enum Directive {
  Named,
  Other,
}

struct Sought<'a> {
  line: &'a str,
  word: &'a str,
}

fn directive(sought: Sought<'_>) -> Result<Directive, Never> {
  match sought.line.strip_prefix(sought.word) {
    Some(rest) => Ok(match rest.chars().next() {
      Some(' ' | '\t' | '=') => Directive::Named,
      Some(_) | None => Directive::Other,
    }),
    None => Ok(Directive::Other),
  }
}

fn archive_line(line: &str) -> Result<ArchiveLine, Never> {
  Ok(ArchiveLine::from(line.contains(ARCHIVE_HOST)))
}

fn see(scan: Scan, word: &str) -> Result<Scan, Never> {
  let Ok(name) = long_name(word);

  match name {
    Some(name_2) => named_option(scan, name_2),
    None => short_flags(scan, word),
  }
}

fn named_option(scan: Scan, name: &str) -> Result<Scan, Never> {
  Ok(match name {
    "sysupgrade" => Scan {
      upgrade: Upgrade::Yes,
      ..scan
    },
    "sync" => Scan {
      sync: Sync::Seen,
      ..scan
    },
    _ => scan,
  })
}

fn long_name(word: &str) -> Result<Option<&str>, Never> {
  let rest = match word.strip_prefix("--") {
    Some(rest) => rest,
    None => return Ok(None),
  };

  Ok(Some(match rest.split_once('=') {
    Some((name, _)) => name,
    None => rest,
  }))
}

enum RepeatedDash {
  Yes,
  No,
}

impl From<bool> for RepeatedDash {
  fn from(repeated: bool) -> Self {
    match repeated {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn short_flags(scan: Scan, word: &str) -> Result<Scan, Never> {
  let shorts = match word.strip_prefix('-') {
    Some(shorts) => shorts,
    None => return Ok(scan),
  };

  match RepeatedDash::from(word.starts_with("--")) {
    RepeatedDash::Yes => Ok(scan),
    RepeatedDash::No => short(scan, shorts),
  }
}

fn short(scan: Scan, shorts: &str) -> Result<Scan, Never> {
  let Ok(sync_mark) = mark(shorts, 'S');
  let sync = match sync_mark {
    Mark::Present => Sync::Seen,
    Mark::Absent => scan.sync,
  };
  let Ok(upgrade_mark) = mark(shorts, 'u');
  let upgrade = match (upgrade_mark, sync) {
    (Mark::Present, Sync::Seen) => Upgrade::Yes,
    (Mark::Present, Sync::Unseen) | (Mark::Absent, Sync::Seen | Sync::Unseen) => scan.upgrade,
  };

  Ok(Scan { sync, upgrade })
}

#[derive(Clone, Copy)]
enum Mark {
  Present,
  Absent,
}

impl From<bool> for Mark {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

fn mark(shorts: &str, letter: char) -> Result<Mark, Never> {
  Ok(Mark::from(shorts.contains(letter)))
}

fn step_back(date: Date) -> Result<Date, Never> {
  match date.day.cmp(&1) {
    Ordering::Greater => {
      let Ok(day) = retreat(date.day);

      Ok(Date {
        year: date.year,
        month: date.month,
        day,
      })
    }
    Ordering::Equal | Ordering::Less => previous_month(date),
  }
}

fn previous_month(date: Date) -> Result<Date, Never> {
  match date.month.cmp(&1) {
    Ordering::Greater => {
      let Ok(month) = retreat(date.month);
      let Ok(length) = year_length(date.year);
      let Ok(day) = days_in(month, length);

      Ok(Date {
        year: date.year,
        month,
        day,
      })
    }
    Ordering::Equal | Ordering::Less => match date.year.checked_sub(1) {
      Some(year) => Ok(Date {
        year,
        month: 12,
        day: 31,
      }),
      None => Ok(date),
    },
  }
}

fn retreat(value: i32) -> Result<i32, Never> {
  Ok(match value.checked_sub(1) {
    Some(previous) => previous,
    None => value,
  })
}

enum YearLength {
  Common,
  Leap,
}

fn year_length(year: i32) -> Result<YearLength, Never> {
  Ok(
    match (
      year.rem_euclid(400),
      year.rem_euclid(100),
      year.rem_euclid(4),
    ) {
      (0, _, _) => YearLength::Leap,
      (_, 0, _) => YearLength::Common,
      (_, _, 0) => YearLength::Leap,
      (_, _, _) => YearLength::Common,
    },
  )
}

fn days_in(month: i32, length: YearLength) -> Result<i32, Never> {
  Ok(match (month, length) {
    (1 | 3 | 5 | 7 | 8 | 10 | 12, YearLength::Common | YearLength::Leap) => 31,
    (4 | 6 | 9 | 11, YearLength::Common | YearLength::Leap) => 30,
    (2, YearLength::Leap) => 29,
    (2, YearLength::Common) => 28,
    (_, YearLength::Common | YearLength::Leap) => 30,
  })
}

struct Pair {
  left: i64,
  right: i64,
}

struct Narrowing {
  value: i64,
  fallback: i32,
}

fn civil_from_unix_days(unix_days: u64) -> Result<Date, Never> {
  let days = match i64::try_from(unix_days) {
    Ok(days) => days,
    Err(_too_wide) => 0,
  };
  let Ok(shifted) = plus(Pair {
    left: days,
    right: 719_468,
  });
  let Ok(era) = quot(Pair {
    left: shifted,
    right: 146_097,
  });
  let Ok(era_span) = times(Pair {
    left: era,
    right: 146_097,
  });
  let Ok(day_of_era) = minus(Pair {
    left: shifted,
    right: era_span,
  });
  let Ok(year_of_era) = year_of_era(day_of_era);
  let Ok(era_years) = times(Pair {
    left: era,
    right: 400,
  });
  let Ok(year) = plus(Pair {
    left: year_of_era,
    right: era_years,
  });
  let Ok(day_of_year) = day_of_year(EraDay {
    day_of_era,
    year_of_era,
  });
  let Ok(month_part) = month_part(day_of_year);
  let Ok(day) = day_number(DayNumber {
    day_of_year,
    month_part,
  });

  dated(Civil {
    year,
    month_part,
    day,
  })
}

fn year_of_era(day_of_era: i64) -> Result<i64, Never> {
  let Ok(removed) = quot(Pair {
    left: day_of_era,
    right: 1_460,
  });
  let Ok(without_cycles) = minus(Pair {
    left: day_of_era,
    right: removed,
  });
  let Ok(century) = quot(Pair {
    left: day_of_era,
    right: 36_524,
  });
  let Ok(with_century) = plus(Pair {
    left: without_cycles,
    right: century,
  });
  let Ok(span) = quot(Pair {
    left: day_of_era,
    right: 146_096,
  });
  let Ok(adjusted) = minus(Pair {
    left: with_century,
    right: span,
  });

  quot(Pair {
    left: adjusted,
    right: 365,
  })
}

struct EraDay {
  day_of_era: i64,
  year_of_era: i64,
}

struct DayNumber {
  day_of_year: i64,
  month_part: i64,
}

struct Civil {
  year: i64,
  month_part: i64,
  day: i64,
}

fn day_of_year(era: EraDay) -> Result<i64, Never> {
  let Ok(year_days) = times(Pair {
    left: 365,
    right: era.year_of_era,
  });
  let Ok(leap_days) = quot(Pair {
    left: era.year_of_era,
    right: 4,
  });
  let Ok(with_leaps) = plus(Pair {
    left: year_days,
    right: leap_days,
  });
  let Ok(century_days) = quot(Pair {
    left: era.year_of_era,
    right: 100,
  });
  let Ok(day_base) = minus(Pair {
    left: with_leaps,
    right: century_days,
  });

  minus(Pair {
    left: era.day_of_era,
    right: day_base,
  })
}

fn month_part(day_of_year: i64) -> Result<i64, Never> {
  let Ok(scaled) = times(Pair {
    left: 5,
    right: day_of_year,
  });
  let Ok(shifted_day) = plus(Pair {
    left: scaled,
    right: 2,
  });

  quot(Pair {
    left: shifted_day,
    right: 153,
  })
}

fn day_number(parts: DayNumber) -> Result<i64, Never> {
  let Ok(month_days) = times(Pair {
    left: 153,
    right: parts.month_part,
  });
  let Ok(month_shifted) = plus(Pair {
    left: month_days,
    right: 2,
  });
  let Ok(month_length) = quot(Pair {
    left: month_shifted,
    right: 5,
  });
  let Ok(day_index) = minus(Pair {
    left: parts.day_of_year,
    right: month_length,
  });

  plus(Pair {
    left: day_index,
    right: 1,
  })
}

fn dated(civil: Civil) -> Result<Date, Never> {
  let month = match civil.month_part.cmp(&10) {
    Ordering::Less => {
      let Ok(value) = plus(Pair {
        left: civil.month_part,
        right: 3,
      });

      value
    }
    Ordering::Equal | Ordering::Greater => {
      let Ok(value) = minus(Pair {
        left: civil.month_part,
        right: 9,
      });

      value
    }
  };
  let dated_year = match month.cmp(&2) {
    Ordering::Greater => civil.year,
    Ordering::Equal | Ordering::Less => {
      let Ok(value) = plus(Pair {
        left: civil.year,
        right: 1,
      });

      value
    }
  };
  let Ok(written_year) = narrow(Narrowing {
    value: dated_year,
    fallback: 1970,
  });
  let Ok(written_month) = narrow(Narrowing {
    value: month,
    fallback: 1,
  });
  let Ok(written_day) = narrow(Narrowing {
    value: civil.day,
    fallback: 1,
  });

  Ok(Date {
    year: written_year,
    month: written_month,
    day: written_day,
  })
}

fn quot(pair: Pair) -> Result<i64, Never> {
  Ok(match pair.left.checked_div(pair.right) {
    Some(value) => value,
    None => 0,
  })
}

fn plus(pair: Pair) -> Result<i64, Never> {
  Ok(match pair.left.checked_add(pair.right) {
    Some(value) => value,
    None => pair.left,
  })
}

fn minus(pair: Pair) -> Result<i64, Never> {
  Ok(match pair.left.checked_sub(pair.right) {
    Some(value) => value,
    None => pair.left,
  })
}

fn times(pair: Pair) -> Result<i64, Never> {
  Ok(match pair.left.checked_mul(pair.right) {
    Some(value) => value,
    None => pair.left,
  })
}

fn narrow(narrowing: Narrowing) -> Result<i32, Never> {
  Ok(match i32::try_from(narrowing.value) {
    Ok(narrowed) => narrowed,
    Err(_outside_i32) => narrowing.fallback,
  })
}

#[cfg(test)]
mod tests {
  use console_core_time::Duration;

  use super::*;

  const CONF: &str = "\
[options]
HoldPkg = pacman

[core]
Include = /etc/pacman.d/mirrorlist

[extra]
Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch
Server = https://mirror.example/$repo/os/$arch

[multilib]
Include = /etc/pacman.d/mirrorlist

[custom]
Server = https://custom.example/$repo/os/$arch
";

  #[test]
  fn the_archive_date_is_thirty_days_behind_a_known_day() {
    let epoch = Date {
      year: 1970,
      month: 1,
      day: 1,
    };
    let leap = Date {
      year: 2024,
      month: 3,
      day: 1,
    };
    let common = Date {
      year: 2023,
      month: 3,
      day: 1,
    };
    let january = Date {
      year: 2026,
      month: 1,
      day: 15,
    };

    assert_eq!(
      date_from_unix(UnixTime::SinceEpoch(Duration::from_secs(0))),
      Ok(epoch)
    );
    assert_eq!(
      date_from_unix(UnixTime::SinceEpoch(Duration::from_secs(946_684_800))),
      Ok(Date {
        year: 2000,
        month: 1,
        day: 1
      })
    );
    assert_eq!(
      date_from_unix(UnixTime::SinceEpoch(Duration::from_secs(1_709_164_800))),
      Ok(Date {
        year: 2024,
        month: 2,
        day: 29
      })
    );
    assert_eq!(
      earlier(leap, 1),
      Ok(Date {
        year: 2024,
        month: 2,
        day: 29
      })
    );
    assert_eq!(
      earlier(common, 1),
      Ok(Date {
        year: 2023,
        month: 2,
        day: 28
      })
    );
    assert_eq!(
      earlier(january, LAG),
      Ok(Date {
        year: 2025,
        month: 12,
        day: 16
      })
    );
    assert_eq!(earlier(epoch, 0), Ok(epoch));
  }

  #[test]
  fn official_repositories_point_at_one_archive_day() {
    let day = Date {
      year: 2025,
      month: 11,
      day: 21,
    };
    let Ok(address) = server(&day);
    let Ok(rewritten) = lagged_configuration(LaggedConfiguration {
      configuration: CONF,
      server: &address,
    });
    let Ok(again) = lagged_configuration(LaggedConfiguration {
      configuration: &rewritten,
      server: &address,
    });

    assert_eq!(rewritten, again);
    assert!(rewritten.contains(&format!("[core]\nServer = {address}\n")));
    assert!(rewritten.contains(&format!("[extra]\nServer = {address}\n")));
    assert!(rewritten.contains(&format!("[multilib]\nServer = {address}\n")));
    assert!(rewritten.contains("Server = https://custom.example/$repo/os/$arch\n"));
    assert!(!rewritten.contains("geo.mirror.pkgbuild.com"));
    assert!(!rewritten.contains("Include = /etc/pacman.d/mirrorlist"));
    assert!(rewritten.contains("HoldPkg = pacman\n"));
    assert_eq!(official_repositories(&rewritten), Ok(Coverage::Ready));
    assert_eq!(official_repositories(CONF), Ok(Coverage::Missing));
  }

  #[test]
  fn a_full_upgrade_is_the_sysupgrade_flag_and_a_named_package_is_not() {
    assert_eq!(
      invocation(&["pacman", "-Syu", "--noconfirm"]),
      Ok(Invocation::SystemUpgrade)
    );
    assert_eq!(
      invocation(&["pacman", "-Syyu"]),
      Ok(Invocation::SystemUpgrade)
    );
    assert_eq!(
      invocation(&["pacman", "-Su"]),
      Ok(Invocation::SystemUpgrade)
    );
    assert_eq!(
      invocation(&["pacman", "--sync", "--refresh", "--sysupgrade"]),
      Ok(Invocation::SystemUpgrade)
    );
    assert_eq!(
      invocation(&["pacman", "-S", "-yu"]),
      Ok(Invocation::SystemUpgrade)
    );
    assert_eq!(
      invocation(&["pacman", "-S", "--needed", "--noconfirm", "--", "firefox"]),
      Ok(Invocation::Other)
    );
    assert_eq!(
      invocation(&["pacman", "-R", "firefox"]),
      Ok(Invocation::Other)
    );
    assert_eq!(
      invocation(&["pacman", "-U", "local.pkg.tar.zst"]),
      Ok(Invocation::Other)
    );
    assert_eq!(invocation(&["pacman", "-Qu"]), Ok(Invocation::Other));
    assert_eq!(room(0), Ok(Room::Short));
    assert_eq!(room(ROOM), Ok(Room::Enough));
  }
}
