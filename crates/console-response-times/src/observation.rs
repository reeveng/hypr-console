//! Context shared by operation records and their presentation feedback.

use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use console_core_atomic_writes::{LocalFiles, filesystem};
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
    let pid = std::process::id();
    let mut notes = vec![("pid".to_owned(), Value::Count(u64::from(pid)))];

    match at {
      Some(monotonic) => {
        let Ok(ns) = fitted::<_, u64>(monotonic.as_nanos());
        notes.push(("monotonic_ns".to_owned(), Value::Count(ns)));
        notes.push(("operation".to_owned(), Value::Word(format!("{pid}-{ns}"))));
      }
      None => {}
    }

    let Ok(revision) = build().run(services);

    match revision {
      Some(known) => notes.push(("build".to_owned(), Value::Word(known))),
      None => {}
    }

    let boot = match services.read_text(Path::new("/proc/sys/kernel/random/boot_id")) {
      Ok(identity) => Some(identity.trim().to_owned()),
      Err(_unavailable) => None,
    };

    match boot {
      Some(identity) => notes.push(("boot".to_owned(), Value::Word(identity))),
      None => {}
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
    let release = installed.and_then(|text| {
      let revision = text.lines().nth(1)?;

      revision
        .as_bytes()
        .as_array::<40>()
        .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
        .then(|| revision.to_owned())
    });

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
  Ok(
    entry
      .notes
      .iter()
      .find_map(|(key, value)| (key == name).then_some(value)),
  )
}

fn number(entry: &Entry, name: &str) -> Result<Option<u64>, Never> {
  let Ok(value) = detail(entry, name);

  Ok(match value {
    Some(Value::Count(count)) => Some(*count),
    Some(Value::Word(_)) | None => None,
  })
}

fn process(entry: &Entry) -> Result<Option<(&str, u64)>, Never> {
  let Ok(boot) = detail(entry, "boot");
  let Ok(pid) = number(entry, "pid");

  Ok(match (boot, pid) {
    (Some(Value::Word(boot_id)), Some(process_id)) => Some((boot_id.as_str(), process_id)),
    _ => None,
  })
}

pub fn presented_searches(entries: &[Entry]) -> Result<Vec<PresentedSearch<'_>>, Never> {
  let mut frames: BTreeMap<_, Vec<_>> = BTreeMap::new();
  let files = || entries.iter().reject(|entry| entry.who != "files");

  for entry in files() {
    let Ok(started) = match entry.what.as_str() {
      "interaction" => number(entry, "input_monotonic_ns"),
      crate::frames::FIRST_PRESENTATION => number(entry, "surface_monotonic_ns"),
      _ => continue,
    };

    let Ok(owner) = process(entry);
    let Ok(commit) = number(entry, "commit_monotonic_ns");
    let Ok(shown) = number(entry, "monotonic_ns");

    match (owner, started, commit, shown) {
      (Some(owner_id), Some(began), Some(committed), Some(presented)) => {
        frames.entry(owner_id).or_default().push(Frame {
          started: began,
          committed,
          presented,
          entry,
        });
      }
      _ => {}
    }
  }

  for presented in frames.values_mut() {
    presented.sort_by_key(|frame| frame.presented);
  }

  Ok(
    files()
      .reject(|entry| entry.what != "search")
      .map(|search| {
        let presentation = (|| {
          let Ok(start) = number(search, "monotonic_ns");
          let Ok(finish) = number(search, "finished_monotonic_ns");
          let Ok(owner) = process(search);
          let started = start?;
          let finished = finish?;
          let process_id = owner?;
          let matching = frames.get(&process_id)?;
          let remaining =
            matching.get(matching.partition_point(|frame| frame.presented < finished)..)?;

          remaining
            .iter()
            .find(|frame| {
              [(frame.started, started), (finished, frame.committed)]
                .into_iter()
                .all(|(lower, upper)| lower <= upper)
            })
            .map(|frame| frame.entry)
        })();

        PresentedSearch {
          search,
          presentation,
        }
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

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
