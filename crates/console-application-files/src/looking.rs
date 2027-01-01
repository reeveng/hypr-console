//! What a typed word finds under the folder being shown.
//!
//! A listing is walked into a folder at a time, which is the right way to read
//! a place someone knows and the wrong way to find one thing in a place they
//! do not. The search box looks through the entire tree under the current
//! folder. Each result shows where the file lives.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use std::cell::LazyCell;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use console_device_content_types::Table;
use console_core_effect::sink::Demand;
use console_core_effect::stream::{self, Machine, Stop, Update};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_search::{Match, Query};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, MonotonicClock};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_operating_system_directory_listing::FolderQueue;
use console_operating_system_workers::Cores;
use console_program_response_times::LocalTiming;

use crate::listing::{self, Entry};
use crate::paths::{ChildName, InvalidName, RelativePath};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found {
  pub thing: Entry,
  pub within: PathBuf,
}

impl Found {
  pub fn aside(&self) -> Result<String, Never> {
    match self.within.as_os_str().len() {
      0 => listing::aside(&self.thing),
      1.. => Ok(self.within.display().to_string()),
    }
  }

  pub fn at(&self, from: &Path) -> Result<PathBuf, InvalidName> {
    let within = RelativePath::new(&self.within)?;
    let child = ChildName::new(&self.thing.name)?;

    Ok(from.join(within).join(child))
  }

  pub fn steps(&self) -> Result<Vec<String>, InvalidName> {
    let within = RelativePath::new(&self.within)?;
    let _child = ChildName::new(&self.thing.name)?;
    within
      .as_ref()
      .components()
      .map(|part| part.as_os_str().to_str().map(str::to_owned))
      .chain(std::iter::once(Some(self.thing.name.clone())))
      .collect::<Option<Vec<_>>>()
      .ok_or(InvalidName)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word<'a>(pub &'a str);

pub fn answers(name: &str, Word(word): Word<'_>) -> Result<Answers, Never> {
  let Ok(query) = Query::new(word.trim());
  let Ok(matched) = query.matches_text(name);

  Ok(match matched {
    Match::Found => Answers::Yes,
    Match::Absent => Answers::No,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
  Yes,
  No,
}

pub(crate) const ENOUGH: u32 = 120;
const FAR: u32 = 600;
const FOLDERS_PER_READ: u32 = 16;
const DIRECTORY_WORKERS: NonZeroU32 = match NonZeroU32::new(4) {
  Some(workers) => workers,
  None => NonZeroU32::MIN,
};

impl From<bool> for Answers {
  fn from(matching: bool) -> Self {
    match matching {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub fn under(
  here: &Path,
  word: &str,
  read: &dyn Fn(&Path) -> Result<Vec<Entry>, Never>,
) -> Result<Vec<Found>, Never> {
  let Ok(searched) = run_search(word, 1, |ReadFolders(folders)| {
    let directories = folders
      .into_iter()
      .map(|within| {
        let Ok(opened) = directory(here, within, read);

        opened
      })
      .collect();

    ReadBatch::Serial(directories)
  });

  Ok(searched.found)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn search<'search>(
  here: &'search Path,
  word: &'search str,
  progress: impl Fn(u32, Vec<Found>) -> Result<Demand, Never> + 'search,
) -> impl Effect<Option<Searched>, Never, LocalFiles> + 'search {
  move |files: &mut LocalFiles| match word.trim().as_bytes() {
    [] => Ok(Some(Searched::default())),
    [_, ..] => {
      let Ok(started) = LocalTiming.now();
      let Ok(types) = listing::file_types().run(files);
      let Ok(loaded) = LocalTiming.now();
      let allocation = LazyCell::new(|| SystemProcessorBudget::run(cores()));
      let Ok(result) = stream_search(
        word,
        |folders| read_folders(here, &types, folders, || *allocation),
        (),
        |offset, rows, ()| progress(offset, rows),
      );
      Ok(result.map(|mut searched| {
        searched.types = loaded.time_since_or_zero(started);
        searched
      }))
    }
  }
}

fn read_folders(
  here: &Path,
  types: &Table,
  ReadFolders(folders): ReadFolders,
  allocation: impl FnOnce() -> Result<Cores, Never>,
) -> Result<ReadBatch, Never> {
  let read = |within: &PathBuf| {
    let Ok(started) = LocalTiming.now();
    let Ok(mut opened) = directory(here, within.clone(), |at| {
      LocalFiles::run(listing::read_entries(at, Some(types)))
    });
    let Ok(read) = LocalTiming.now();
    let Ok(entries) = listing::sorted(opened.entries);
    let Ok(sorted) = LocalTiming.now();
    opened.entries = entries;
    opened.read = read.time_since_or_zero(started);
    opened.sort = sorted.time_since_or_zero(read);

    opened
  };

  Ok(match folders.len() {
    0..=7 => ReadBatch::Serial(folders.iter().map(read).collect()),
    _ => {
      let Ok(granted) = allocation();
      let Ok(cores) = granted.up_to(DIRECTORY_WORKERS);
      let Ok(limit) = cores.count();
      match limit.get() {
        1 => return Ok(ReadBatch::Serial(folders.iter().map(read).collect())),
        _ => {}
      }

      match cores.run(console_operating_system_workers::map(&folders, read)) {
        Ok(directories) => ReadBatch::Parallel(directories),
        Err(fault) => {
          console_core_logging::warn!("files: reading folders in parallel: {fault}");

          ReadBatch::Serial(folders.iter().map(read).collect())
        }
      }
    }
  })
}

struct Delivery<Observer> {
  target: Observer,
  result: Option<Searched>,
}

#[doc = "Publish just the suffix added by this batch. Empty batches still give"]
#[doc = "the owner a cancellation point before the next filesystem effect."]
fn stream_search<Observer>(
  word: &str,
  read: impl Fn(ReadFolders) -> Result<ReadBatch, Never>,
  target: Observer,
  progress: impl Fn(u32, Vec<Found>, &mut Observer) -> Result<Demand, Never>,
) -> Result<Option<Searched>, Never> {
  let Ok(query) = Query::new(word.trim());
  let Ok(first) = Search::initialize(&(query, FOLDERS_PER_READ), None);
  let reader = &read;
  let Ok(mut source) = Machine::<Search, _, _>::new(
    first,
    |folders| move |_: &mut Delivery<Observer>| reader(folders),
    SearchState::new_rows,
  );
  let mut delivery = Delivery {
    target,
    result: None,
  };
  let mut sink = |update, report: &mut Delivery<Observer>| match update {
    Update::Progress((offset, batch)) => progress(offset, batch, &mut report.target),
    Update::Finished(state) => {
      let Ok(searched) = SearchState::results(state);
      report.result = Some(searched);
      Ok(Demand::Stop)
    }
  };

  match stream::pump(&mut source, &mut sink, FAR).run(&mut delivery) {
    Ok(Stop::Sink) => Ok(delivery.result),
    Ok(Stop::Budget | Stop::End | Stop::Pending) => Ok(None),
    Err(stream::Failure::Read(never) | stream::Failure::Write(never)) => match never {},
  }
}

fn directory(
  here: &Path,
  within: PathBuf,
  read: impl FnOnce(&Path) -> Result<Vec<Entry>, Never>,
) -> Result<Directory, Never> {
  let entries = match RelativePath::new(&within) {
    Ok(relative) => {
      let at = match within.as_os_str().as_encoded_bytes() {
        [] => here.to_path_buf(),
        [_, ..] => here.join(relative),
      };
      let Ok(entries) = read(&at);

      entries
    }
    Err(InvalidName) => Vec::new(),
  };

  Ok(Directory {
    within,
    entries,
    read: Duration::ZERO,
    sort: Duration::ZERO,
  })
}

fn run_search(
  word: &str,
  per_read: u32,
  mut read: impl FnMut(ReadFolders) -> ReadBatch,
) -> Result<Searched, Never> {
  match word.trim().as_bytes() {
    [] => return Ok(Searched::default()),
    [_, ..] => {}
  }

  let Ok(query) = Query::new(word.trim());
  let Ok(first) = Search::initialize(&(query, per_read), None);
  let state = match Search::run_effects(first, FAR, &mut read, |reader, folders| reader(folders))
  {
    Ok(state) | Err(SingleTransition { state, .. }) => state,
  };

  state.results()
}

struct ReadFolders(Vec<PathBuf>);

enum ReadBatch {
  Serial(Vec<Directory>),
  Parallel(Vec<Directory>),
}

impl EffectDependencies for ReadFolders {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

struct Directory {
  within: PathBuf,
  entries: Vec<Entry>,
  read: Duration,
  sort: Duration,
}

#[derive(Default)]
pub(crate) struct Searched {
  pub found: Vec<Found>,
  pub directories: u64,
  pub entries: u64,
  pub parallel_batches: u64,
  pub worker_limit: u64,
  pub directory_work: Duration,
  pub sort_work: Duration,
  pub types: Duration,
  pub limit: Limit,
}

#[derive(Default)]
pub(crate) enum Limit {
  #[default]
  None,
  Directories,
  Matches,
  Both,
}

struct Search;

enum SearchState {
  Reading(Walked),
  Finished(Searched),
}

impl SearchState {
  fn new_rows(&self) -> Result<(u32, Vec<Found>), Never> {
    let walked = match self {
      Self::Reading(walked) => walked,
      Self::Finished(_) => return Ok((0, Vec::new())),
    };
    let Ok(start) = console_core_number_conversion::index(walked.offset);
    let rows = walked.searched.found.iter().skip(start).cloned().collect();
    Ok((walked.offset, rows))
  }

  fn results(self) -> Result<Searched, Never> {
    Ok(match self {
      Self::Finished(searched) => searched,
      Self::Reading(walked) => walked.searched,
    })
  }
}

struct Walked {
  query: Query,
  per_read: u32,
  searched: Searched,
  offset: u32,
  pending: FolderQueue,
}

type Turn = SingleTransition<SearchState, ReadFolders>;

#[doc = "Owner = Files search in the current folder"]
#[doc = "Lifetime = 1 query, ending at 120 hits or when the queue drains"]
#[doc = "Cost = 600 folder reads at most, in batches of up to 16"]
#[doc = "Failure = Unreadable folders contribute no entries"]
#[doc = "Recovery = A failed parallel batch is retried serially"]
#[doc = "Late events = Each batch joins before the next transition. Finished ignores replies."]
#[doc = "Authorize Initialize by the search caller -> ReadFolders"]
#[doc = "Authorize Serial by the directory reader -> ReadFolders"]
#[doc = "Authorize Parallel by the joined directory workers -> ReadFolders"]
impl SingleEffectMachine for Search {
  type Input = (Query, u32);
  type State = SearchState;
  type Request = ReadBatch;
  type Effect = ReadFolders;

  fn initialize(
    (query, per_read): &Self::Input,
    _previous: Option<SearchState>,
  ) -> Result<Turn, Never> {
    let Ok(pending) = FolderQueue::new([PathBuf::new()], FAR);
    Walked {
      query: query.clone(),
      per_read: *per_read,
      searched: Searched::default(),
      offset: 0,
      pending,
    }
    .next()
  }

  fn handle(state: SearchState, read: ReadBatch) -> Result<Turn, Never> {
    match state {
      SearchState::Reading(walked) => reading(walked, read),
      SearchState::Finished(found) => Ok(SingleTransition {
        state: SearchState::Finished(found),
        effect: None,
      }),
    }
  }
}

fn reading(mut walked: Walked, read: ReadBatch) -> Result<Turn, Never> {
  let directories = match read {
    ReadBatch::Serial(directories) => {
      walked.searched.worker_limit = walked.searched.worker_limit.max(1);

      directories
    }
    ReadBatch::Parallel(directories) => {
      walked.searched.parallel_batches = walked.searched.parallel_batches.within_limits_add(1);
      walked.searched.worker_limit = u64::from(DIRECTORY_WORKERS.get());

      directories
    }
  };

  let Ok(offset) = fitted(walked.searched.found.len());
  walked.offset = offset;

  for directory in directories {
    let Ok(()) = absorb(&mut walked, directory);
  }

  walked.next()
}

fn absorb(walked: &mut Walked, directory: Directory) -> Result<(), Never> {
  let Ok(entries) = fitted::<_, u64>(directory.entries.len());
  walked.searched.entries = walked.searched.entries.within_limits_add(entries);
  walked.searched.directory_work = walked
    .searched
    .directory_work
    .within_limits_add(directory.read);
  walked.searched.sort_work = walked.searched.sort_work.within_limits_add(directory.sort);
  let Ok(enough) = walked.enough();

  match enough {
    Answers::Yes => {}
    Answers::No => {
      let Ok(()) = walked.record(directory);
    }
  }

  Ok(())
}

impl Walked {
  fn enough(&self) -> Result<Answers, Never> {
    let Ok(many) = fitted::<_, u32>(self.searched.found.len());

    Ok(Answers::from(many >= ENOUGH))
  }

  fn next(mut self) -> Result<Turn, Never> {
    let Ok(opened) = self.pending.issued();
    let Ok(enough) = self.enough();
    let Ok(limit) = held_limit(opened, enough);
    self.searched.limit = limit;
    let Ok(folders) = match enough {
      Answers::Yes => Ok(Vec::new()),
      Answers::No => self.pending.batch(self.per_read),
    };

    match folders.as_slice() {
      [] => Ok(SingleTransition {
        state: SearchState::Finished(self.searched),
        effect: None,
      }),
      [_, ..] => {
        let Ok(issued) = self.pending.issued();
        self.searched.directories = u64::from(issued);

        Ok(SingleTransition {
          state: SearchState::Reading(self),
          effect: Some(ReadFolders(folders)),
        })
      }
    }
  }

  fn record(
    &mut self,
    Directory {
      within, entries, ..
    }: Directory,
  ) -> Result<(), Never> {
    for thing in entries {
      let Ok(enough) = self.enough();

      match enough {
        Answers::Yes => break,
        Answers::No => {
          let Ok(()) = self.keep(&within, thing);
        }
      }
    }

    Ok(())
  }

  fn keep(&mut self, within: &Path, thing: Entry) -> Result<(), Never> {
    let Ok(()) = self.queue_folder(within, &thing);
    let Ok(matched) = self.query.matches_text(&thing.name);

    match matched {
      Match::Found => self.searched.found.push(Found {
        thing,
        within: within.to_path_buf(),
      }),
      Match::Absent => {}
    }

    Ok(())
  }

  fn queue_folder(&mut self, within: &Path, thing: &Entry) -> Result<(), Never> {
    let name = match ChildName::new(&thing.name) {
      Ok(name) => name,
      Err(InvalidName) => return Ok(()),
    };
    let Ok(location) = thing.kind();

    match location {
      crate::places::Is::AFolder => return self.pending.enqueue(within.join(name)),
      crate::places::Is::AFile => {}
    }

    Ok(())
  }
}

fn held_limit(opened: u32, enough: Answers) -> Result<Limit, Never> {
  Ok(match (opened.cmp(&FAR), enough) {
    (std::cmp::Ordering::Less, Answers::No) => Limit::None,
    (std::cmp::Ordering::Less, Answers::Yes) => Limit::Matches,
    (std::cmp::Ordering::Equal | std::cmp::Ordering::Greater, Answers::No) => Limit::Directories,
    (std::cmp::Ordering::Equal | std::cmp::Ordering::Greater, Answers::Yes) => Limit::Both,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use std::error::Error;

  struct Sample<'a> {
    names: &'a [&'a str],
    files: &'a [&'a str],
  }

  fn sample_entries(sample: Sample<'_>) -> Result<Vec<Entry>, Never> {
    let mut things: Vec<Entry> = Vec::new();

    for name in sample.names {
      let Ok(folder) = Entry::folder(name);

      things.push(folder);
    }

    for name in sample.files {
      let Ok(file) = Entry::file(name, 1);

      things.push(file);
    }

    listing::sorted(things)
  }

  fn tree(at: &Path) -> Result<Vec<Entry>, Never> {
    let said = match at.to_str() {
      Some(said) => said,
      None => return Ok(Vec::new()),
    };

    sample_tree(said)
  }

  fn sample_tree(said: &str) -> Result<Vec<Entry>, Never> {
    match said {
      "/home" => sample_entries(Sample {
        names: &["Documents", "Pictures"],
        files: &["notes.txt"],
      }),
      "/home/Documents" => sample_entries(Sample {
        names: &["Holiday"],
        files: &["taxes.pdf"],
      }),
      "/home/Documents/Holiday" => sample_entries(Sample {
        names: &[],
        files: &["notes.txt", "beach.jpg"],
      }),
      "/home/Pictures" => sample_entries(Sample {
        names: &[],
        files: &["beach.jpg"],
      }),
      _ => Ok(Vec::new()),
    }
  }

  fn under_home(word: &str) -> Result<Vec<Found>, Never> {
    under(Path::new("/home"), word, &tree)
  }

  fn names(found: &[Found]) -> Result<Vec<&str>, Never> {
    Ok(found.iter().map(|one| one.thing.name.as_str()).collect())
  }

  #[test]
  fn a_word_finds_what_is_under_the_folder_as_well_as_what_is_in_it() -> Result<(), Box<dyn Error>>
  {
    let Ok(found) = under_home("notes");
    let Ok(named) = names(&found);
    let [here, deeper] = found.first_chunk::<2>().ok_or("two notes")?;

    assert_eq!(named, ["notes.txt", "notes.txt"]);
    assert_eq!(here.within, PathBuf::new());
    assert_eq!(deeper.within, PathBuf::from("Documents/Holiday"));

    Ok(())
  }

  #[test]
  fn what_is_nearest_is_found_first() -> Result<(), Box<dyn Error>> {
    let Ok(found) = under_home("beach");
    let [nearest, further] = found.first_chunk::<2>().ok_or("two beaches")?;

    assert_eq!(nearest.within, PathBuf::from("Pictures"));
    assert_eq!(further.within, PathBuf::from("Documents/Holiday"));

    Ok(())
  }

  #[test]
  fn a_folder_answers_to_a_word_the_same_way_a_file_does() {
    let Ok(found) = under_home("holi");
    let Ok(named) = names(&found);

    assert_eq!(named, ["Holiday"]);
  }

  #[test]
  fn a_found_folder_is_arrived_at_a_step_at_a_time() -> Result<(), Box<dyn Error>> {
    let Ok(holiday) = under_home("holi");
    let Ok(documents) = under_home("docum");
    let holiday_2 = holiday.first().ok_or("the holiday")?;
    let documents_2 = documents.first().ok_or("the documents")?;

    assert_eq!(
      holiday_2.steps(),
      Ok(vec!["Documents".to_string(), "Holiday".to_string()])
    );
    assert_eq!(documents_2.steps(), Ok(vec!["Documents".to_string()]));

    Ok(())
  }

  #[test]
  fn the_case_it_was_typed_in_does_not_matter() {
    let Ok(shouted) = under_home("TAXES");
    let Ok(spaced) = under_home("  taxes ");
    let Ok(shouted_2) = names(&shouted);
    let Ok(spaced_2) = names(&spaced);

    assert_eq!(shouted_2, ["taxes.pdf"]);
    assert_eq!(spaced_2, ["taxes.pdf"]);
  }

  #[test]
  fn nothing_typed_looks_at_nothing() {
    let Ok(empty) = under_home("");
    let Ok(blank) = under_home("   ");

    assert!(empty.is_empty());
    assert!(blank.is_empty());
  }

  #[test]
  fn a_word_nothing_answers_to_finds_nothing() {
    let Ok(kangaroo) = under_home("kangaroo");

    assert!(kangaroo.is_empty());
  }

  #[test]
  fn a_row_says_where_what_it_found_is() -> Result<(), Box<dyn Error>> {
    let Ok(found) = under_home("notes");
    let [here, deeper] = found.first_chunk::<2>().ok_or("two notes")?;

    assert_eq!(here.aside(), listing::aside(&here.thing));
    assert_eq!(deeper.aside(), Ok("Documents/Holiday".to_string()));
    assert_eq!(
      deeper.at(Path::new("/home")),
      Ok(PathBuf::from("/home/Documents/Holiday/notes.txt"))
    );

    Ok(())
  }

  #[test]
  fn a_single_wide_folder_stops_at_the_same_match_limit_as_a_deep_tree() {
    let Ok(found) = under(Path::new("/home"), "NOTES", &|_| {
      let entries = (0..=ENOUGH)
        .map(|number| {
          let Ok(entry) = Entry::file(&format!("notes-{number}"), 1);
          entry
        })
        .collect();
      Ok(entries)
    });
    assert_eq!(u32::try_from(found.len()), Ok(ENOUGH));
  }

  #[test]
  fn a_tree_that_goes_on_for_ever_is_still_left() -> Result<(), Box<dyn Error>> {
    let round = |at: &Path| {
      let Ok(folder) = Entry::folder("down");
      let Ok(file) = Entry::file("notes.txt", 1);

      Ok(match at.as_os_str().len().cmp(&4000) {
        ::core::cmp::Ordering::Less => vec![folder, file],
        ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => Vec::new(),
      })
    };

    let Ok(found) = under(Path::new("/home"), "notes", &round);
    let many = u32::try_from(found.len())?;

    assert!(!found.is_empty());
    assert!(many <= ENOUGH);

    Ok(())
  }

  #[test]
  fn parallel_folder_reads_keep_breadth_first_order_and_share_file_types()
  -> Result<(), Box<dyn Error>> {
    use console_operating_system_temporary_directories::LocalTemporaryDirectories;

    let root = LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("files-search-types"),
    )?;
    let folders = ["a", "b", "c", "d", "e", "f", "g", "h"];

    create_previews(&root, &folders)?;

    let Ok(types) = Table::parse("50:image/png:*.search-test\n");
    let mut partial = Vec::new();
    let Ok(outcome) = stream_search(
      "preview",
      |requested| {
        read_folders(&root, &types, requested, || {
          Cores::limited(DIRECTORY_WORKERS)
        })
      },
      &mut partial,
      |offset, batch, collected| {
        assert_eq!(u32::try_from(collected.len()), Ok(offset));
        collected.extend(batch);
        Ok(Demand::More)
      },
    );
    let searched = outcome.ok_or("search cancelled")?;
    assert_eq!(partial.len(), 8);
    assert!(searched.found.starts_with(&partial));
    let Ok(serial) = stream_search(
      "preview",
      |requested| read_folders(&root, &types, requested, Cores::one),
      (),
      |_, _, ()| Ok(Demand::More),
    );
    let serial = serial.ok_or("single-slot search cancelled")?;
    assert_eq!(serial.parallel_batches, 0);
    assert_eq!(serial.found, searched.found);
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(root),
    )?;

    let paths: Vec<_> = searched
      .found
      .iter()
      .map(|result| result.within.as_path())
      .collect();
    let expected: Vec<_> = folders
      .into_iter()
      .chain(["a/deeper"])
      .map(Path::new)
      .collect();
    let kinds = searched
      .found
      .iter()
      .map(|result| result.thing.worth_a_picture())
      .collect::<Result<Vec<_>, _>>();

    assert_eq!(paths, expected);
    assert_eq!(kinds, Ok(vec![listing::Worth::APicture; expected.len()]));
    assert_eq!(searched.directories, 10);
    assert_eq!(searched.entries, 18);
    assert_eq!(searched.parallel_batches, 1);

    Ok(())
  }

  fn create_previews(root: &Path, folders: &[&str]) -> Result<(), Box<dyn Error>> {
    for folder in folders.iter().copied().rev().chain(["a/deeper"]) {
      let relative = RelativePath::new(Path::new(folder))?;
      let file = root.join(relative).join("preview.search-test");
      LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
        &file, b"",
      ))?;
    }

    Ok(())
  }

  #[test]
  fn an_empty_batch_still_stops_a_cancelled_walk_before_the_next_read() {
    let read = |ReadFolders(folders): ReadFolders| {
      assert_eq!(folders, [PathBuf::new()]);
      let Ok(child) = Entry::folder("other");
      Ok(ReadBatch::Serial(vec![Directory {
        within: PathBuf::new(),
        entries: vec![child],
        read: Duration::ZERO,
        sort: Duration::ZERO,
      }]))
    };
    let Ok(outcome) = stream_search("missing", read, (), |offset, batch, ()| {
      assert_eq!(offset, 0);
      assert!(batch.is_empty());
      Ok(Demand::Stop)
    });
    assert!(outcome.is_none());
  }

  #[test]
  fn a_full_queue_never_reads_beyond_the_directory_limit() {
    let opened = std::cell::Cell::new(0_u32);
    let Ok(searched) = run_search("absent", FOLDERS_PER_READ, |ReadFolders(folders)| {
      let Ok(many) = fitted::<_, u32>(folders.len());
      assert!(many <= FOLDERS_PER_READ);
      opened.set(opened.get().within_limits_add(many));

      let directories = folders
        .into_iter()
        .map(|within| {
          let entries = match within.as_os_str().as_encoded_bytes() {
            [] => (0..FAR)
              .map(|name| {
                let Ok(folder) = Entry::folder(&name.to_string());

                folder
              })
              .collect(),
            [_, ..] => Vec::new(),
          };

          Directory {
            within,
            entries,
            read: Duration::ZERO,
            sort: Duration::ZERO,
          }
        })
        .collect();

      ReadBatch::Serial(directories)
    });

    assert!(searched.found.is_empty());
    assert_eq!(opened.get(), FAR);
    assert_eq!(searched.directories, u64::from(FAR));
    assert!(matches!(searched.limit, Limit::Directories));
  }
}
