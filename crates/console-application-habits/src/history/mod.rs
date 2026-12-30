//! Browser visit counts stay in memory and use the dashboard's local day boundaries.

use console_core_arithmetic::WithinLimitsAdd;
mod profiles;
mod reader;
mod schedule;

use console_core_computer_concepts::Equality;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Mutex;

use console_concurrency::Cores;
use console_core_external_programs::LocalPrograms;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_panel_user_interface::activity::{BrowserHistory, Coverage, Scope, VisitedPage};
use serde::Deserialize;

pub use schedule::RefreshHistory;

use profiles::Profile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
  pub month: u64,
  pub week: u64,
  pub today: u64,
  pub end: u64,
}

pub enum History {
  NoProfiles,
  NoReader,
  Invalid,
  Read {
    rankings: Rankings,
    coverage: Coverage,
  },
}

impl History {
  pub fn view(&self, scope: Scope) -> Result<BrowserHistory<'_>, Never> {
    Ok(match self {
      Self::NoProfiles => BrowserHistory::Message("No supported browser profiles found"),
      Self::NoReader => {
        BrowserHistory::Message("Browser history requires the system SQLite reader")
      }
      Self::Invalid => BrowserHistory::Message("Could not read browser history"),
      Self::Read { rankings, coverage } => BrowserHistory::Pages {
        ranked: {
          let Ok(visited_page) = Self::view_scope(scope, rankings);
          visited_page
        },
        coverage: *coverage,
      },
    })
  }

  fn view_scope(scope: Scope, rankings: &Rankings) -> Result<&[VisitedPage], Never> {
    Ok(match scope {
      Scope::Today => &rankings.today,
      Scope::Week => &rankings.week,
      Scope::Month => &rankings.month,
    })
  }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Bucket {
  Today,
  Week,
  Month,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Count {
  url: Box<str>,
  title: Box<str>,
  bucket: Bucket,
  visits: u64,
}

#[derive(Default)]
struct PageCounts {
  title: Box<str>,
  today: u64,
  week: u64,
  month: u64,
}

impl PageCounts {
  fn consider_title(&mut self, title: Box<str>) -> Result<(), Never> {
    match (title.len(), self.title.len(), title.cmp(&self.title)) {
      (0, _, _) => {}
      (_, 0, _) | (_, _, std::cmp::Ordering::Less) => self.title = title,
      (_, _, std::cmp::Ordering::Equal | std::cmp::Ordering::Greater) => {}
    }

    Ok(())
  }

  fn add(&mut self, count: Count) -> Result<(), Never> {
    let Ok(()) = self.consider_title(count.title);
    self.month = self.month.within_limits_add(count.visits);

    match count.bucket {
      Bucket::Today => {
        self.today = self.today.within_limits_add(count.visits);
        self.week = self.week.within_limits_add(count.visits);
      }
      Bucket::Week => self.week = self.week.within_limits_add(count.visits),
      Bucket::Month => {}
    }

    Ok(())
  }
}

#[derive(Default)]
pub struct Rankings {
  today: Vec<VisitedPage>,
  week: Vec<VisitedPage>,
  month: Vec<VisitedPage>,
}

#[derive(Default)]
struct Collection {
  pages: BTreeMap<Box<str>, PageCounts>,
  finished: u32,
  successful: u32,
}

impl Collection {
  fn record(&mut self, outcome: Result<Vec<Count>, reader::Failure>) -> Result<(), Never> {
    self.finished = self.finished.within_limits_add(1);
    let counts = match outcome {
      Ok(rows) => rows,
      Err(fault) => {
        console_core_logging::debug!("Habits browser history: {fault}");
        return Ok(());
      }
    };
    self.successful = self.successful.within_limits_add(1);

    self.record_counts(counts)
  }

  fn record_counts(&mut self, counts: Vec<Count>) -> Result<(), Never> {
    for mut count in counts {
      let url = std::mem::take(&mut count.url);
      let parsed = match url::Url::parse(&url) {
        Ok(parsed) => parsed,
        Err(_invalid_visit_url) => continue,
      };

      match (parsed.scheme(), parsed.host()) {
        ("http" | "https", Some(_)) => {}
        (_, _) => continue,
      }

      let Ok(()) = self.pages.entry(url).or_default().add(count);
    }

    Ok(())
  }

  fn snapshot(&self, coverage: Coverage) -> Result<History, Never> {
    let Ok(rankings) = self.rankings();

    Ok(History::Read { rankings, coverage })
  }

  fn rankings(&self) -> Result<Rankings, Never> {
    let mut rankings = Rankings::default();

    for (url, page) in &self.pages {
      for (ranked, visits) in [
        (&mut rankings.today, page.today),
        (&mut rankings.week, page.week),
        (&mut rankings.month, page.month),
      ] {
        match visits {
          0 => {}
          _ => ranked.push(VisitedPage {
            url: url.clone(),
            title: page.title.clone(),
            visits,
          }),
        }
      }
    }

    for ranked in [&mut rankings.today, &mut rankings.week, &mut rankings.month] {
      ranked.sort_unstable_by(|left, right| {
        right
          .visits
          .cmp(&left.visits)
          .then_with(|| left.url.cmp(&right.url))
      });
    }

    Ok(rankings)
  }
}

fn read(
  home: &Path,
  config: &Path,
  bounds: Bounds,
  publish: impl Fn(History) -> Result<(), Never> + Sync,
) -> Result<History, Never> {
  let Ok(profiles) = console_core_atomic_writes::LocalFiles::run(profiles::find(home, config));

  match profiles.as_slice() {
    [] => return Ok(History::NoProfiles),
    [_, ..] => {}
  }

  let sqlite = match LocalPrograms::run(Program::Sqlite3.provide()) {
    Ok(command) => command,
    Err(fault) => return unavailable(fault),
  };
  scan(sqlite.get_program(), &profiles, bounds, publish)
}

fn unavailable(fault: std::io::Error) -> Result<History, Never> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(History::NoReader),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("Habits could not start the system SQLite reader: {fault}");
      Ok(History::Invalid)
    }
  }
}

fn scan(
  sqlite: &std::ffi::OsStr,
  profiles: &[Profile],
  bounds: Bounds,
  publish: impl Fn(History) -> Result<(), Never> + Sync,
) -> Result<History, Never> {
  let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));
  let Ok(profile_count) = fitted::<_, u32>(profiles.len());
  let collected = Mutex::new(Collection::default());
  let scanned = console_concurrency::for_each(cores, profiles, |profile: &Profile| {
    let outcome = reader::LocalHistory::run(reader::counts(sqlite, profile, bounds));
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "scoped readers contend only while merging finite query results and publishing an in-memory snapshot"
      )
    )]
    let mut current = collected.lock().map_err(|_| ScanPoisoned)?;
    let Ok(()) = current.record(outcome);

    match (current.finished.cmp(&profile_count), current.pages.len()) {
      (std::cmp::Ordering::Less, 1..) => {
        let Ok(partial) = current.snapshot(Coverage::Loading);
        let Ok(()) = publish(partial);
      }
      (std::cmp::Ordering::Equal | std::cmp::Ordering::Greater, _) | (_, 0) => {}
    }

    Ok::<(), ScanPoisoned>(())
  });

  let Ok(()) = read_scanned(scanned);

  match collected.into_inner() {
    Ok(current) => read_profile_count(profile_count, &current),
    Err(_poisoned) => {
      console_core_logging::warn!("Habits browser history results were interrupted");
      Ok(History::Invalid)
    }
  }
}

fn read_profile_count(profile_count: u32, current: &Collection) -> Result<History, Never> {
  match current.successful {
    0 => Ok(History::Invalid),
    count => match Equality::from(count == profile_count) {
      Equality::Equal => current.snapshot(Coverage::Complete),
      Equality::Unequal => current.snapshot(Coverage::Incomplete),
    },
  }
}

fn read_scanned(
  scanned: Result<Vec<Result<(), ScanPoisoned>>, console_concurrency::Error>,
) -> Result<(), Never> {
  match scanned {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("Habits browser history scan: {fault}"),
  }

  Ok(())
}

struct ScanPoisoned;
