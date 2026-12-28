//! What a typed word finds under the folder being shown.
//!
//! A listing is walked into a folder at a time, which is the right way to read
//! a place someone knows and the wrong way to find one thing in a place they
//! do not. The search box looks through the entire tree under the current
//! folder. Each result shows where the file lives.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use console_concurrency::Cores;
use console_content_types::Table;
use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, MonotonicClock};
use console_response_times::LocalTiming;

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

pub fn answers(name: &str, word: Word<'_>) -> Result<Answers, Never> {
  let Ok(folded) = FoldedWord::of(word);

  folded.matches(name)
}

#[derive(Clone)]
struct FoldedWord(String);

impl FoldedWord {
  fn of(Word(word): Word<'_>) -> Result<Self, Never> {
    Ok(Self(word.trim().to_lowercase()))
  }

  fn matches(&self, name: &str) -> Result<Answers, Never> {
    Ok(Answers::from(name.to_lowercase().contains(&self.0)))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
  Yes,
  No,
}

const ENOUGH: u32 = 120;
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
) -> impl Effect<Searched, Never, LocalFiles> + 'search {
  move |files: &mut LocalFiles| match word.trim().as_bytes() {
    [] => Ok(Searched::default()),
    [_, ..] => {
      let Ok(started) = LocalTiming.now();
      let Ok(types) = listing::file_types().run(files);
      let Ok(loaded) = LocalTiming.now();
      let Ok(mut searched) = search_with_types(here, word, &types);
      searched.types = loaded.time_since_or_zero(started);

      Ok(searched)
    }
  }
}

fn search_with_types(here: &Path, word: &str, types: &Table) -> Result<Searched, Never> {
  run_search(word, FOLDERS_PER_READ, |ReadFolders(folders)| {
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

    match folders.len() {
      0..=7 => ReadBatch::Serial(folders.iter().map(read).collect()),
      _ => {
        let Ok(cores) = Cores::limited(DIRECTORY_WORKERS);

        match console_concurrency::map(cores, &folders, read) {
          Ok(directories) => ReadBatch::Parallel(directories),
          Err(fault) => {
            console_core_logging::warn!("files: reading folders in parallel: {fault}");

            ReadBatch::Serial(folders.iter().map(read).collect())
          }
        }
      }
    }
  })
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

  let Ok(folded) = FoldedWord::of(Word(word));
  let Ok(first) = Search::initialize(&(folded, per_read), None);
  let state = match Search::run_effects(first, FAR, &mut read, |reader, folders| reader(folders))
  {
    Ok(state) | Err(SingleTransition { state, .. }) => state,
  };

  Ok(match state {
    SearchState::Finished(searched) => searched,
    SearchState::Reading(walked) => walked.searched,
  })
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

struct Walked {
  folded: FoldedWord,
  per_read: u32,
  searched: Searched,
  opened: u32,
  pending: VecDeque<PathBuf>,
}

type Turn = SingleTransition<SearchState, ReadFolders>;

impl SingleEffectMachine for Search {
  type Input = (FoldedWord, u32);
  type State = SearchState;
  type Request = ReadBatch;
  type Effect = ReadFolders;

  fn initialize(
    (folded, per_read): &Self::Input,
    _previous: Option<SearchState>,
  ) -> Result<Turn, Never> {
    Walked {
      folded: folded.clone(),
      per_read: *per_read,
      searched: Searched::default(),
      opened: 0,
      pending: VecDeque::from([PathBuf::new()]),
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
    let remaining = FAR.within_limits_subtract(self.opened).min(self.per_read);
    let Ok(slots) = index(remaining);
    let Ok(count) = fitted::<_, u32>(self.pending.len().min(slots));
    let Ok(enough) = self.enough();
    let Ok(limit) = held_limit(self.opened, enough);
    self.searched.limit = limit;

    match (count, enough) {
      (0, _) | (_, Answers::Yes) => Ok(SingleTransition {
        state: SearchState::Finished(self.searched),
        effect: None,
      }),
      (_, Answers::No) => {
        let Ok(end) = index(count);
        let folders = self.pending.drain(..end).collect();
        self.opened = self.opened.within_limits_add(count);
        self.searched.directories = u64::from(self.opened);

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
      let Ok(()) = self.keep(&within, thing);
    }

    Ok(())
  }

  fn keep(&mut self, within: &Path, thing: Entry) -> Result<(), Never> {
    let Ok(()) = self.queue_folder(within, &thing);
    let Ok(answers) = self.folded.matches(&thing.name);

    match answers {
      Answers::Yes => self.searched.found.push(Found {
        thing,
        within: within.to_path_buf(),
      }),
      Answers::No => {}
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
      crate::places::Is::AFolder => self.pending.push_back(within.join(name)),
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
    use console_core_temporary_directories::LocalTemporaryDirectories;

    let root = LocalTemporaryDirectories::run(console_core_temporary_directories::private(
      "files-search-types",
    ))?;
    let folders = ["a", "b", "c", "d", "e", "f", "g", "h"];

    for folder in folders.into_iter().rev().chain(["a/deeper"]) {
      let relative = RelativePath::new(Path::new(folder))?;
      let file = root.join(relative).join("preview.search-test");
      LocalFiles::run(console_core_atomic_writes::whole_with_folders(&file, b""))?;
    }

    let Ok(types) = Table::parse("50:image/png:*.search-test\n");
    let Ok(searched) = search_with_types(&root, "preview", &types);
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      root,
    ))?;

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
