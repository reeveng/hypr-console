//! Search indexes over completed download directories. The files and their
//! sidecars are the durable records. A scan constructs a fresh snapshot.
//! Gregorian eras start on March 1, placing leap day at the end of the year.

use console_core_state_machine::refresh::ReadId;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::ops::Bound;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};

use console_browser_downloads::{DownloadServices, LocalDownloads};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::portable::Effect;
use console_operating_system::run_shared;
use console_operating_system::unix_datagram::{
  self, DatagramPair, LocalDatagrams, PairMode, pair,
};
use console_program_lifetime::threads::{LocalThreads, let_go, spawn};
use console_operating_system_relative_paths::RelativePath;

use console_operating_system::file_changes::notifications;

use crate::downloads::{self, Id, LocalDownloadActions};

#[derive(Debug)]
pub(crate) struct Record {
  pub(crate) id: Id,
  pub(crate) label: String,
  pub(crate) site: Option<String>,
  pub(crate) date: Option<String>,
  saved_at: Option<i64>,
  filename: OsString,
}

impl Record {
  fn read(root: &Path, id: Id, services: &mut impl DownloadServices) -> io::Result<Option<Self>> {
    let stored = downloads::stored(root, &id).run(services)?;
    let item = match stored {
      Some(download) => download,
      None => return Ok(None),
    };
    let filename = item.filename;
    let Ok(display_label) = Self::display_name(&filename);
    Ok(Some(Self {
      id,
      label: display_label,
      filename,
      site: item.site,
      date: item.saved_at.and_then(|explicit_argument_0| {
        let Ok(explicit_value) = utc_date(explicit_argument_0);
        explicit_value
      }),
      saved_at: item.saved_at,
    }))
  }

  fn display_name(filename: &std::ffi::OsStr) -> Result<String, Never> {
    let mut label = String::new();

    for chunk in filename.as_encoded_bytes().utf8_chunks() {
      label.push_str(chunk.valid());

      match chunk.invalid() {
        [_, ..] => label.push('�'),
        [] => {}
      }
    }

    Ok(label.replace(char::is_control, "�"))
  }

  fn from_entry(
    root: &Path,
    item: filesystem::DirectoryEntry,
    services: &mut impl DownloadServices,
  ) -> Result<Option<Self>, Never> {
    let name = item.file_name();
    let id = match name.to_str().map(Id::parse) {
      Some(Ok(id)) => id,
      Some(Err(console_browser_downloads::InvalidId)) | None => return Ok(None),
    };

    Ok(match Self::read(root, id, services) {
      Ok(record) => record,
      Err(fault) => {
        console_core_logging::debug!("reading download {}: {fault}", item.path().display());
        None
      }
    })
  }

  #[must_use]
  fn search_keys(&self) -> core::result::Result<BTreeSet<String>, console_core_never::Never> {
    let fields = [
      Some(self.label.as_str()),
      self.site.as_deref(),
      self.date.as_deref(),
    ];
    let words = fields.into_iter().flatten().flat_map(|field| {
      let mut rest = field;
      let parts = field.chars().map_while(move |_| {
        let word = rest
          .find(char::is_alphanumeric)
          .and_then(|start| rest.get(start..))?;
        rest = word.trim_start_matches(char::is_alphanumeric);
        word
          .len()
          .checked_sub(rest.len())
          .and_then(|length| word.get(..length))
      });
      field.split_whitespace().chain(parts)
    });
    let site_suffixes = self.site.iter().flat_map(|site| {
      site
        .match_indices('.')
        .flat_map(|(at, _)| site.get(at.within_limits_add(1)..))
    });
    let Ok(id_text) = self.id.as_str();

    Ok(
      words
        .chain(site_suffixes)
        .chain([id_text])
        .flat_map(|word| match word {
          "" => None,
          _ => Some(word.to_lowercase()),
        })
        .collect(),
    )
  }
}

#[must_use]
fn utc_date(seconds: i64) -> core::result::Result<Option<String>, console_core_never::Never> {
  let shifted = seconds.div_euclid(86_400).within_limits_add(719_468);
  let era = shifted.div_euclid(146_097);
  let day_in_era = shifted.rem_euclid(146_097);
  let year_in_era = day_in_era
    .wrapping_sub(day_in_era.wrapping_div(1_460))
    .wrapping_add(day_in_era.wrapping_div(36_524))
    .wrapping_sub(day_in_era.wrapping_div(146_096))
    .wrapping_div(365);
  let year_start = year_in_era
    .wrapping_mul(365)
    .wrapping_add(year_in_era.wrapping_div(4))
    .wrapping_sub(year_in_era.wrapping_div(100));
  let day_in_year = day_in_era.wrapping_sub(year_start);
  let march_month = day_in_year
    .wrapping_mul(5)
    .wrapping_add(2)
    .wrapping_div(153);
  let month_start = march_month
    .wrapping_mul(153)
    .wrapping_add(2)
    .wrapping_div(5);
  let day = day_in_year.wrapping_sub(month_start).wrapping_add(1);
  let month = march_month.wrapping_add(2).wrapping_rem(12).wrapping_add(1);
  let year = era
    .wrapping_mul(400)
    .wrapping_add(year_in_era)
    .wrapping_add(i64::from(month <= 2));

  Ok(
    (0..=9999)
      .contains(&year)
      .then(|| format!("{year:04}-{month:02}-{day:02}")),
  )
}

pub(crate) struct Catalogue {
  pub(crate) root: PathBuf,
  recent: Vec<Record>,
  by_id: HashMap<Id, u64>,
  by_term: BTreeMap<String, Vec<u64>>,
}

#[derive(Default)]
pub(crate) enum Matches {
  #[default]
  All,
  Found(Vec<u64>),
}

impl Catalogue {
  #[must_use = "this effect does nothing until it is run"]
  fn scan<Dependency: DownloadServices>(root: &Path) -> impl Effect<Self, io::Error, Dependency> {
    move |services: &mut Dependency| Self::scan_with(root, services)
  }

  fn scan_with(root: &Path, services: &mut impl DownloadServices) -> io::Result<Self> {
    let mut recent = Vec::new();

    let dir = filesystem::read_directory(root).run(services.files())?;

    for entry in dir {
      let item = entry?;
      let Ok(record) = Record::from_entry(root, item, services);
      recent.extend(record);
    }

    recent.sort_unstable_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| a.id.cmp(&b.id)));
    let mut by_id = HashMap::with_capacity(recent.len());
    let mut by_term = BTreeMap::<String, Vec<u64>>::new();

    for (position, record) in recent.iter().enumerate() {
      let Ok(row) = fixed_index(position);
      by_id.insert(record.id.clone(), row);

      let Ok(search_keys) = record.search_keys();

      for term in search_keys {
        by_term.entry(term).or_default().push(row);
      }
    }

    Ok(Self {
      root: root.to_owned(),
      recent,
      by_id,
      by_term,
    })
  }

  #[must_use]
  pub(crate) fn search(
    &self,
    query: &str,
  ) -> core::result::Result<Matches, console_core_never::Never> {
    let mut terms = query.split_whitespace().map(str::to_lowercase);

    let first = match terms.next() {
      Some(term) => term,
      None => return Ok(Matches::All),
    };
    let Ok(mut found) = self.with_prefix(&first);

    for term in terms {
      match found.len() {
        0 => {
          break;
        }
        _ => {}
      }

      let Ok(other) = self.with_prefix(&term);
      found = &found & &other;
    }

    Ok(Matches::Found(found.into_iter().collect()))
  }

  #[must_use]
  fn with_prefix(&self, prefix: &str) -> Result<BTreeSet<u64>, Never> {
    let mut found = BTreeSet::new();
    let bounds = (Bound::Included(prefix), Bound::Unbounded);

    for (term, rows) in self.by_term.range::<str, _>(bounds) {
      match term.strip_prefix(prefix) {
        Some(_) => found.extend(rows.iter().copied()),
        None => break,
      }
    }

    Ok(found)
  }

  #[must_use]
  pub(crate) fn count(
    &self,
    matches: &Matches,
  ) -> core::result::Result<u64, console_core_never::Never> {
    fixed_index(match matches {
      Matches::All => self.recent.len(),
      Matches::Found(rows) => rows.len(),
    })
  }

  #[must_use]
  pub(crate) fn row(
    &self,
    matches: &Matches,
    position: u64,
  ) -> core::result::Result<Option<&Record>, console_core_never::Never> {
    let Ok(slot) = index(position);
    Ok(match matches {
      Matches::All => self.recent.get(slot),
      Matches::Found(rows) => rows.get(slot).and_then(|row| {
        let Ok(source) = index(*row);
        self.recent.get(source)
      }),
    })
  }

  #[must_use]
  pub(crate) fn position(
    &self,
    matches: &Matches,
    id: &Id,
  ) -> core::result::Result<Option<u64>, console_core_never::Never> {
    let position = self.by_id.get(id).copied();

    Ok(match (matches, position) {
      (Matches::All, row) => row,
      (Matches::Found(rows), Some(row)) => match rows.binary_search(&row) {
        Ok(value) => {
          let Ok(found) = fixed_index(value);
          Some(found)
        }
        Err(_insertion_position) => None,
      },
      (Matches::Found(_), None) => None,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn file<'catalogue, Dependency: FileSystem>(
    &'catalogue self,
    id: &'catalogue Id,
  ) -> impl Effect<PathBuf, io::Error, Dependency> + 'catalogue {
    move |files: &mut Dependency| self.file_with(id, files)
  }

  fn file_with(&self, id: &Id, files: &mut impl FileSystem) -> io::Result<PathBuf> {
    let filename = self
      .by_id
      .get(id)
      .and_then(|row| {
        let Ok(slot) = index(*row);
        self.recent.get(slot).map(|record| &record.filename)
      })
      .ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::NotFound,
          "Download is no longer in the catalogue",
        )
      })?;
    let name = RelativePath::new(Path::new(filename))
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;
    let directory = self.directory_for(id, files)?;
    let path = directory.join(name);
    let file = filesystem::link_metadata(&path).run(files)?;

    file.is_file().then_some(path).ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::NotFound,
        "Download has moved or been removed",
      )
    })
  }

  fn directory_for(&self, id: &Id, files: &mut impl FileSystem) -> io::Result<PathBuf> {
    let key = RelativePath::new(id.as_ref())
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;
    let directory = self.root.join(key);
    let folder = filesystem::link_metadata(&directory).run(files)?;

    folder.is_dir().then_some(directory).ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::NotFound,
        "Download has moved or been removed",
      )
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAction {
  Reveal,
  Trash,
}

impl FileAction {
  fn apply(self, root: &Path, id: &Id) -> io::Result<()> {
    match self {
      Self::Reveal => LocalDownloadActions::run(downloads::reveal(root, id)),
      Self::Trash => LocalDownloadActions::run(downloads::trash(root, id)),
    }
  }
}

enum Work {
  Refresh(ReadId),
  File { id: Id, action: FileAction },
}

pub(crate) enum Update {
  Catalogue(ReadId, io::Result<Catalogue>),
  NotificationFailed(io::Error),
  File {
    id: Id,
    action: FileAction,
    result: io::Result<()>,
  },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WatchChange {
  Pending,
  Unchanged,
}

pub(crate) struct Scanner {
  queue: SyncSender<Work>,
  results: Receiver<Update>,
  ready: UnixDatagram,
  watch: Option<File>,
}

pub(crate) trait CatalogueWorkers {
  fn start(&mut self, root: PathBuf) -> io::Result<Scanner>;
}

pub(crate) struct LocalCatalogueWorkers;

impl CatalogueWorkers for LocalCatalogueWorkers {
  fn start(&mut self, root: PathBuf) -> io::Result<Scanner> {
    Scanner::start(root)
  }
}

impl Scanner {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn new<Dependency: CatalogueWorkers>(
    root: PathBuf,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |workers: &mut Dependency| workers.start(root)
  }

  fn start(root: PathBuf) -> io::Result<Self> {
    let (request, queued) = mpsc::sync_channel(2);
    let (send, results) = mpsc::sync_channel(1);
    let DatagramPair {
      receiver: ready,
      sender: completed,
    } = LocalDatagrams::run(pair(PairMode::NonblockingReceiver))?;
    let watch = match notifications::directory_entries(&root) {
      Ok(watch) => Some(watch),
      Err(fault) => {
        console_core_logging::debug!("watching browser downloads: {fault}");
        None
      }
    };

    let worker = LocalThreads::run(spawn(
      std::thread::Builder::new().name("downloads-catalogue".to_owned()),
      move || {
        let Ok(()) = scan_work(&root, queued, send, completed);
      },
    ))?;
    let Ok(()) = let_go(worker);

    Ok(Self {
      queue: request,
      results,
      ready,
      watch,
    })
  }

  #[must_use = "iterators are lazy and must be consumed"]
  pub(crate) fn descriptors(
    &self,
  ) -> core::result::Result<impl Iterator<Item = BorrowedFd<'_>>, console_core_never::Never> {
    Ok(std::iter::once(self.ready.as_fd()).chain(self.watch.iter().map(AsFd::as_fd)))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn refresh<'scanner>(id: ReadId) -> impl Effect<(), io::Error, &'scanner Self> {
    move |scanner: &mut &'scanner Self| scanner.request(Work::Refresh(id))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn file_action<'scanner>(
    id: Id,
    action: FileAction,
  ) -> impl Effect<(), io::Error, &'scanner Self> {
    move |scanner: &mut &'scanner Self| scanner.request(Work::File { id, action })
  }

  fn request(&self, work: Work) -> io::Result<()> {
    match self.queue.try_send(work) {
      Ok(()) => Ok(()),
      Err(TrySendError::Full(_)) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Err(TrySendError::Disconnected(_)) => Err(io::Error::other("The catalogue worker stopped")),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn changed() -> impl Effect<WatchChange, Never, Self> {
    Self::read_watch
  }

  fn read_watch(&mut self) -> Result<WatchChange, Never> {
    let watch = match self.watch.as_ref() {
      Some(watch) => watch,
      None => return Ok(WatchChange::Unchanged),
    };

    Ok(match notifications::entries_changed(watch) {
      Ok(None) => WatchChange::Unchanged,
      Ok(Some(())) => WatchChange::Pending,
      Err(fault) => {
        console_core_logging::debug!("reading the downloads folder watch: {fault}");
        self.watch = None;
        WatchChange::Unchanged
      }
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn result<'scanner>() -> impl Effect<Option<Update>, Never, &'scanner Self> {
    |scanner: &mut &'scanner Self| scanner.receive_update()
  }

  fn next_result(&self) -> Result<Option<Update>, Never> {
    Ok(match self.results.try_recv() {
      Ok(update) => Some(update),
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
    })
  }

  fn receive_update(&self) -> Result<Option<Update>, Never> {
    Ok(
      match run_shared(unix_datagram::receive(&mut [0]), &self.ready) {
        Ok(_notification) => return self.next_result(),
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
          ::core::cmp::Ordering::Equal => None,
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
            Some(Update::NotificationFailed(fault))
          }
        },
      },
    )
  }
}

impl Work {
  fn run(self, root: &Path) -> Result<Update, Never> {
    Ok(match self {
      Self::Refresh(id) => Update::Catalogue(id, LocalDownloads::run(Catalogue::scan(root))),
      Self::File { id, action } => {
        let result = action.apply(root, &id);
        Update::File { id, action, result }
      }
    })
  }
}

struct CatalogueWorker {
  requests: Receiver<Work>,
  results: SyncSender<Update>,
  notices: UnixDatagram,
}

impl CatalogueWorker {
  fn next(self, root: &Path) -> Result<Step<Self, ()>, Never> {
    let work = match self.requests.recv_timeout(Duration::from_secs(60)) {
      Ok(work) => work,
      Err(RecvTimeoutError::Timeout) => return Ok(Step::Again(self)),
      Err(RecvTimeoutError::Disconnected) => return Ok(Step::Halt(())),
    };
    let Ok(update) = work.run(root);
    self.deliver(update)
  }

  fn deliver(self, update: Update) -> Result<Step<Self, ()>, Never> {
    match self.results.send(update) {
      Ok(()) => {}
      Err(_caller_closed) => return Ok(Step::Halt(())),
    }

    Ok(match run_shared(unix_datagram::send(&[1]), &self.notices) {
      Ok(()) => Step::Again(self),
      Err(_caller_closed) => Step::Halt(()),
    })
  }
}

fn scan_work(
  root: &Path,
  requests: Receiver<Work>,
  results: SyncSender<Update>,
  notices: UnixDatagram,
) -> Result<(), Never> {
  let worker = CatalogueWorker {
    requests,
    results,
    notices,
  };
  let finished = iterate(worker, |ports| ports.next(root));

  match finished {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("download catalogue worker: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::downloads::Staging;
  use console_operating_system_atomic_writes::LocalFiles;

  const FIRST: &str = "12345678-abcd-4321-bcde-000000000001";
  const SECOND: &str = "12345678-abcd-4321-bcde-000000000002";
  const LEGACY: &str = "12345678-abcd-4321-bcde-000000000003";

  fn fixture(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole_without_overwriting(path.as_ref(), bytes),
    )
    .map_err(io::Error::other)
  }

  #[test]
  fn search_preserves_whole_names_and_indexes_unicode_parts() -> io::Result<()> {
    let label = "Été--東京_42.pdf";
    let id = Id::parse(FIRST).map_err(|_| io::ErrorKind::InvalidData)?;
    let record = Record {
      id,
      label: label.to_owned(),
      filename: OsString::from(label),
      site: None,
      date: None,
      saved_at: None,
    };
    let Ok(keys) = record.search_keys();
    let expected = [FIRST, "été--東京_42.pdf", "été", "東京", "42", "pdf"];
    assert_eq!(keys, expected.into_iter().map(str::to_owned).collect());
    Ok(())
  }

  #[test]
  fn dates_use_utc_calendar_days_including_leap_days() {
    for (timestamp, day) in [
      (-1, "1969-12-31"),
      (0, "1970-01-01"),
      (951_782_400, "2000-02-29"),
    ] {
      assert_eq!(
        ({
          let Ok(explicit_value) = utc_date(timestamp);
          explicit_value
        })
        .as_deref(),
        Some(day)
      );
    }
  }

  fn duplicate_reports(root: &Path) -> io::Result<PathBuf> {
    let first = root.join(FIRST);
    let second = root.join(SECOND);
    let legacy = root.join(LEGACY);

    for directory in [&first, &second, &legacy] {
      LocalFiles::run(filesystem::create_directory(directory))?;
    }

    add_reports(&first, &second, &legacy)?;
    let outside = root.join("external-file");
    fixture(&outside, b"external")?;
    LocalFiles::run(filesystem::symbolic_link(
      &outside,
      first.join("linked-file"),
    ))?;
    Ok(first)
  }

  fn add_reports(first: &Path, second: &Path, legacy: &Path) -> io::Result<()> {
    fixture(first.join("Report.PDF"), b"first")?;
    fixture(second.join("Report.PDF"), b"second")?;
    fixture(legacy.join("older download.txt"), b"legacy")?;
    fixture(
      first.join(".download.json"),
      br#"{"name":"Report.PDF","site":"files.example.org","saved_at":951782400}"#,
    )?;
    fixture(second.join(".download.json"), b"corrupt metadata")
  }

  fn search_count(catalogue: &Catalogue, term: &str) -> Result<u64, Never> {
    let Ok(found) = catalogue.search(term);
    catalogue.count(&found)
  }

  #[test]
  fn a_rebuilt_catalogue_finds_duplicate_names_and_tolerates_missing_metadata() -> io::Result<()>
  {
    let temporary = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      Staging::temporary("download-catalogue-test"),
    )?;
    let root = temporary.as_ref();
    let first = duplicate_reports(root)?;
    let catalogue = LocalDownloads::run(Catalogue::scan(root))?;
    let found = verify_index(&catalogue)?;
    verify_renamed(root, &first, &catalogue, found)?;
    verify_legacy(root)
  }

  fn verify_index(catalogue: &Catalogue) -> io::Result<&Id> {
    let Ok(reports) = catalogue.search("report pdf");
    let Ok(count) = catalogue.count(&reports);
    assert_eq!(count, 2);
    let Ok(match_on_site) = catalogue.search("example.org 2000-02 rep");
    let Ok(catalogue_row) = catalogue.row(&match_on_site, 0);
    let found = catalogue_row.ok_or_else(|| io::Error::other("missing indexed download"))?;
    assert_eq!(found.id.as_str(), Ok(FIRST));
    let Ok(catalogue_position) = catalogue.position(&reports, &found.id);
    let position =
      catalogue_position.ok_or_else(|| io::Error::other("missing report position"))?;
    let Ok(found_row) = catalogue.row(&reports, position);
    assert_eq!(found_row.map(|row| &row.id), Some(&found.id));
    assert_eq!(search_count(catalogue, "older txt"), Ok(1));
    assert_eq!(search_count(catalogue, "linked-file"), Ok(0));
    assert_eq!(search_count(catalogue, SECOND), Ok(1));

    verify_contents(catalogue, &found.id)?;
    Ok(&found.id)
  }

  fn verify_contents(catalogue: &Catalogue, id: &Id) -> io::Result<()> {
    let file = LocalFiles::run(catalogue.file(id))?;
    let read = LocalFiles::run(filesystem::read(file))?;
    assert_eq!(read, b"first");
    Ok(())
  }

  fn verify_renamed(root: &Path, first: &Path, catalogue: &Catalogue, id: &Id) -> io::Result<()> {
    LocalFiles::run(filesystem::rename(
      first.join("Report.PDF"),
      first.join("Renamed.pdf"),
    ))?;
    let stale = LocalFiles::run(catalogue.file(id));
    assert!(matches!(stale, Err(fault) if fault.kind() == io::ErrorKind::NotFound));
    let rebuilt = LocalDownloads::run(Catalogue::scan(root))?;
    assert_eq!(search_count(&rebuilt, "report"), Ok(1));
    assert_eq!(search_count(&rebuilt, "renamed example.org"), Ok(1));
    verify_contents(&rebuilt, id)
  }

  fn verify_legacy(root: &Path) -> io::Result<()> {
    let legacy_id = Id::parse(LEGACY).map_err(io::Error::other)?;
    let locate = downloads::LocalDownloads::run(downloads::locate(root, &legacy_id))?;
    let legacy_bytes = LocalFiles::run(filesystem::read(locate))?;
    assert_eq!(legacy_bytes, b"legacy");
    Ok(())
  }

  fn add_download(at: &Path, contents: &[u8], metadata: &[u8]) -> io::Result<()> {
    LocalFiles::run(filesystem::create_directory(at))?;
    fixture(at.join("report.pdf"), contents)?;
    fixture(at.join(".download.json"), metadata)
  }

  fn loaded_view(root: &Path) -> io::Result<crate::download_view::View> {
    let mut view = crate::download_view::View::default();
    let Ok(()) = view.open();
    let scan = LocalDownloads::run(Catalogue::scan(root))?;
    let Ok(()) = view.replace(scan);
    Ok(view)
  }

  #[test]
  fn a_click_still_selects_the_drawn_id_after_a_catalogue_refresh()
  -> Result<(), Box<dyn std::error::Error>> {
    let temporary = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      Staging::temporary("download-catalogue-click"),
    )?;
    let root = temporary.as_ref();
    add_download(&root.join(FIRST), b"first", br#"{"saved_at":1}"#)?;
    let mut view = loaded_view(root)?;
    refresh_while_visible(root, &mut view)
  }

  fn refresh_while_visible(
    root: &Path,
    view: &mut crate::download_view::View,
  ) -> Result<(), Box<dyn std::error::Error>> {
    use crate::download_view::Action;
    use console_core_color::palette;
    use console_core_fonts::TextStyle;
    use console_core_geometry::{Point, Size};
    use console_panel_user_interface::ui::painting::Frame;

    let Ok(shipped) = palette::read(include_str!(
      "../../../files/usr/local/lib/console/palette.sh"
    ));
    let colors = palette::Wearing::out_of(&shipped)?;
    let Ok(font) = TextStyle::Footnote.font();
    const VIEWPORT: Size<u32> = Size {
      width: 640,
      height: 320,
    };
    const PIXEL_BYTES: u32 = VIEWPORT.width * VIEWPORT.height * 4;
    let frame = Frame {
      points: VIEWPORT,
      device: VIEWPORT,
    };
    let Ok(length) = index(PIXEL_BYTES);
    let mut pixels = vec![0; length.min(const { 1024 * 1024 })];
    view.paint(&mut pixels, frame, &colors, &font)?;

    add_download(&root.join(SECOND), b"second", br#"{"saved_at":2}"#)?;
    let catalogue_scan = LocalDownloads::run(Catalogue::scan(root))?;
    let Ok(()) = view.replace(catalogue_scan);

    let point = Point { x: 40, y: 140 };
    let menu = Point { x: 604, y: 140 };
    let trash = Point { x: 550, y: 225 };
    let Ok(selected) = view.click(point);
    assert!(
      matches!(selected, Action::Open(crate::download_view::Target::File(id)) if id.as_str() == Ok(FIRST))
    );
    let Ok(open_menu) = view.click(menu);
    assert!(matches!(open_menu, Action::Handled));
    use console_panel_user_interface::ui::browsing::{Control, WindowInput};
    let Ok(reveal) = view.input(WindowInput::Control(Control::Activate));
    assert!(
      matches!(reveal, Action::File { id, action: FileAction::Reveal } if id.as_str() == Ok(FIRST))
    );
    let Ok(reopen_menu) = view.click(menu);
    assert!(matches!(reopen_menu, Action::Handled));
    let Ok(before_draw) = view.click(trash);
    assert!(matches!(before_draw, Action::Handled));
    view.paint(&mut pixels, frame, &colors, &font)?;
    let Ok(removed) = view.click(trash);
    assert!(
      matches!(removed, Action::File { id, action: FileAction::Trash } if id.as_str() == Ok(FIRST))
    );
    let Ok(new_choice) = view.click(point);
    assert!(
      matches!(new_choice, Action::Open(crate::download_view::Target::File(id)) if id.as_str() == Ok(SECOND))
    );
    Ok(())
  }
}
