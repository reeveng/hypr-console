//! Context shared by operation records and their presentation feedback.

use console_core_arithmetic::{OutsideRange, checked_in};
use console_core_schema::first_by_key;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::Duration;
use console_operating_system_wall_clock_local::measurements;

use crate::{
  Effect, TimingSources, lasted,
  line::{Entry, Value},
};

pub struct Context {
  pub(super) notes: Vec<(String, Value)>,
}

impl Context {
  fn operation(pid: u32, at: Option<Duration>) -> Result<Self, Never> {
    let mut notes = vec![("pid".to_owned(), Value::Count(u64::from(pid)))];

    match at {
      Some(monotonic) => {
        let Ok(ns) = fitted::<_, u64>(monotonic.as_nanos());
        notes.push(("monotonic_ns".to_owned(), Value::Count(ns)));
        notes.push(("operation".to_owned(), Value::Word(format!("{pid}-{ns}"))));
      }
      None => {}
    }

    Ok(Self { notes })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn here<Dependency: TimingSources>() -> impl Effect<Context, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(at) = services.monotonic();

    at_time(at).run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn at_time<Dependency: TimingSources>(
  at: Option<Duration>,
) -> impl Effect<Context, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(Context { mut notes }) = Context::operation(std::process::id(), at);
    let Ok(revision) = build().run(services);

    match revision {
      Some(known) => notes.push(("build".to_owned(), Value::Word(known))),
      None => {}
    }

    match services.read_text(Path::new("/proc/sys/kernel/random/boot_id")) {
      Ok(identity) => notes.push(("boot".to_owned(), Value::Word(identity.trim().to_owned()))),
      Err(_boot_id_unavailable) => return Ok(Context { notes }),
    }

    Ok(Context { notes })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn build<Dependency: TimingSources>() -> impl Effect<Option<String>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(root) = LocalFiles::run(console_repository::installed_root());
    let marker = Path::new(root).join(console_repository::RELEASE_MARKER);
    let installed = services
      .read_text(&marker)
      .map_or_else(|_no_release_marker| None, Some);
    let Ok(release) = release_revision(installed);
    Ok(release.or_else(|| {
      let metadata = match LocalFiles::run(filesystem::metadata("/proc/self/exe")) {
        Ok(metadata) => metadata,
        Err(_unavailable) => return None,
      };

      Some(format!(
        "{}-{}-{}",
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec()
      ))
    }))
  }
}

fn release_revision(installed: Option<String>) -> Result<Option<String>, Never> {
  Ok(installed.and_then(|text| {
    let revision = text.lines().nth(1)?;

    let digits = revision.as_bytes().as_array::<40>()?;

    for digit in digits {
      match digit {
        b'0'..=b'9' | b'A'..=b'F' | b'a'..=b'f' => {}
        _ => return None,
      }
    }

    Some(revision.to_owned())
  }))
}

#[must_use = "this effect does nothing until it is run"]
pub fn cpu_time() -> impl Effect<Option<Duration>, Never, crate::LocalTiming> {
  |_: &mut crate::LocalTiming| lasted(measurements::process_time(), "process CPU time")
}

pub struct PresentedSearch<'a> {
  pub search: &'a Entry,
  pub presentation: Option<&'a Entry>,
}

struct Frame<'a> {
  started: u64,
  committed: u64,
  presented: u64,
  entry: &'a Entry,
}

fn detail<'a>(entry: &'a Entry, name: &str) -> Result<Option<&'a Value>, Never> {
  use console_core_schema::Effect;

  let Ok(note) = first_by_key(&entry.notes, name, |row| row.0.as_str()).run(&mut ());
  Ok(note.map(|(_, value)| value))
}

pub(crate) fn number(entry: &Entry, name: &str) -> Result<Option<u64>, Never> {
  let Ok(value) = detail(entry, name);

  Ok(match value {
    Some(Value::Count(count)) => Some(*count),
    Some(Value::Word(_)) | None => None,
  })
}

fn process(entry: &Entry) -> Result<Option<(&str, u64)>, Never> {
  let Ok(boot) = detail(entry, "boot");
  let Ok(pid) = number(entry, "pid");

  Ok(match boot {
    Some(Value::Word(boot_id)) => pid.map(|process_id| (boot_id.as_str(), process_id)),
    Some(Value::Count(_)) | None => None,
  })
}

#[doc = "Equal presentation times retain journal order within each process."]
type Timeline<'a> = BTreeMap<u64, Vec<Frame<'a>>>;

struct Presentations<'a> {
  by_process: BTreeMap<(&'a str, u64), Timeline<'a>>,
}

impl<'a> Frame<'a> {
  fn from_entry(entry: &'a Entry) -> Result<Option<Self>, Never> {
    let Ok(started) = match entry.what.as_str() {
      "interaction" => number(entry, "input_monotonic_ns"),
      crate::frames::FIRST_PRESENTATION => number(entry, "surface_monotonic_ns"),
      _ => return Ok(None),
    };
    let Ok(commit) = number(entry, "commit_monotonic_ns");
    let Ok(shown) = number(entry, "monotonic_ns");

    Ok(
      started
        .zip(commit)
        .zip(shown)
        .map(|((began, committed), presented)| Self {
          started: began,
          committed,
          presented,
          entry,
        }),
    )
  }
}

impl<'a> Presentations<'a> {
  fn index(entries: impl Iterator<Item = &'a Entry>) -> Result<Self, Never> {
    let mut by_process: BTreeMap<_, Timeline<'a>> = BTreeMap::new();

    for entry in entries {
      let Ok(frame) = Frame::from_entry(entry);
      let Ok(owner) = process(entry);

      match owner.zip(frame) {
        Some((id, event)) => by_process
          .entry(id)
          .or_default()
          .entry(event.presented)
          .or_default()
          .push(event),
        None => {}
      }
    }

    Ok(Self { by_process })
  }

  fn for_search(&self, search: &Entry) -> Result<Option<&'a Entry>, Never> {
    let Ok(start) = number(search, "monotonic_ns");
    let Ok(finish) = number(search, "finished_monotonic_ns");
    let Ok(owner) = process(search);
    Ok(owner.and_then(|id| {
      let frames = self.by_process.get(&id)?;
      let (started, finished) = start.zip(finish)?;

      frames
        .range(finished..)
        .flat_map(|(_, same_time)| same_time)
        .find_map(|frame| {
          match (
            checked_in(started, frame.started..),
            checked_in(finished, ..=frame.committed),
          ) {
            (Ok(_), Ok(_)) => Some(frame.entry),
            (Err(OutsideRange(_)), Ok(_) | Err(OutsideRange(_)))
            | (Ok(_), Err(OutsideRange(_))) => None,
          }
        })
    }))
  }
}

pub fn presented_searches(entries: &[Entry]) -> Result<Vec<PresentedSearch<'_>>, Never> {
  let files = || {
    entries.iter().flat_map(|entry| match entry.who.as_str() {
      "files" => Some(entry),
      _ => None,
    })
  };
  let Ok(frames) = Presentations::index(files());

  Ok(
    files()
      .flat_map(|search| match search.what.as_str() {
        "search" => {
          let Ok(presentation) = frames.for_search(search);
          Some(PresentedSearch {
            search,
            presentation,
          })
        }
        _ => None,
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_frame_at_the_completion_time_is_eligible_and_ties_keep_journal_order()
  -> Result<(), Box<dyn std::error::Error>> {
    let records = [
      r#"{"at":1,"who":"files","what":"search","waited":30,"with":{"boot":"a","pid":4,"monotonic_ns":90,"finished_monotonic_ns":120}}"#,
      r#"{"at":2,"who":"files","what":"interaction","waited":30,"with":{"boot":"a","pid":4,"monotonic_ns":120,"input_monotonic_ns":90,"commit_monotonic_ns":120}}"#,
      r#"{"at":3,"who":"files","what":"interaction","waited":40,"with":{"boot":"a","pid":4,"monotonic_ns":120,"input_monotonic_ns":80,"commit_monotonic_ns":120}}"#,
    ];
    let entries: Vec<_> = records
      .iter()
      .flat_map(|record| {
        let Ok(entry) = crate::line::read(record);
        entry
      })
      .collect();
    let Ok(searches) = presented_searches(&entries);
    let search = searches.first().ok_or("missing search")?;
    assert_eq!(search.presentation.map(|frame| frame.at), Some(2));
    Ok(())
  }

  #[test]
  fn a_search_joins_the_first_frame_that_contains_it_from_the_same_boot_and_process()
  -> Result<(), Box<dyn std::error::Error>> {
    let records = [
      r#"{"at":1,"who":"files","what":"interaction","waited":70,"with":{"boot":"a","pid":4,"monotonic_ns":150,"input_monotonic_ns":80,"commit_monotonic_ns":125}}"#,
      r#"{"at":1,"who":"files","what":"search","waited":30,"with":{"boot":"a","pid":4,"monotonic_ns":90,"finished_monotonic_ns":120,"operation":"4-90"}}"#,
      r#"{"at":1,"who":"files","what":"interaction","waited":61,"with":{"boot":"b","pid":4,"monotonic_ns":130,"input_monotonic_ns":70,"commit_monotonic_ns":125}}"#,
      r#"{"at":1,"who":"files","what":"interaction","waited":68,"with":{"boot":"a","pid":9,"monotonic_ns":140,"input_monotonic_ns":70,"commit_monotonic_ns":125}}"#,
      r#"{"at":1,"who":"files","what":"interaction","waited":68,"with":{"boot":"a","pid":4,"monotonic_ns":144,"input_monotonic_ns":70,"commit_monotonic_ns":110}}"#,
      r#"{"at":1,"who":"files","what":"search","waited":7,"with":{"boot":"a","pid":4,"monotonic_ns":92,"finished_monotonic_ns":160,"operation":"4-92"}}"#,
    ];
    let entries: Vec<_> = records
      .iter()
      .flat_map(|record| {
        let Ok(entry) = crate::line::read(record);

        entry
      })
      .collect();
    let Ok(searches) = presented_searches(&entries);
    let [matched, discarded] = searches
      .first_chunk::<2>()
      .ok_or("two searches were retained")?;

    assert_eq!(
      detail(matched.search, "operation"),
      Ok(Some(&Value::Word("4-90".to_owned())))
    );
    let shown = matched
      .presentation
      .ok_or("the matching frame was retained")?;
    assert_eq!(number(shown, "monotonic_ns"), Ok(Some(150)));
    assert_eq!(discarded.presentation, None);

    Ok(())
  }
}
