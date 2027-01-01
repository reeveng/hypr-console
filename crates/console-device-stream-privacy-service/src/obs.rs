use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::Path;

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
use console_core_state_machine::Never;
use console_operating_system::files::LocalFileDescriptors;

use console_operating_system::program_runtime::Tell;
use console_device_stream_privacy_service::{Obs, Observation, Output};

use crate::log_changes::LogChanges;

const READ_LIMIT: u64 = 1024 * 1024;
const PROCESS_RECORD_BYTES: u32 = 4096;

#[derive(Default)]
pub struct Logs {
  progress: BTreeMap<(u64, u64), Progress>,
  changes: Option<LogChanges>,
}

pub trait LogFiles {
  type Files: FileSystem;

  fn files(&mut self) -> &mut Self::Files;

  fn open_descriptor(&mut self, at: &Path) -> io::Result<File>;
}

pub struct LocalLogFiles(LocalFiles);

impl Default for LocalLogFiles {
  fn default() -> Self {
    Self(LocalFiles)
  }
}

impl LogFiles for LocalLogFiles {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }

  fn open_descriptor(&mut self, at: &Path) -> io::Result<File> {
    LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::Follow))
  }
}

impl Logs {
  pub fn watch(&mut self, tell: Tell<Observation>) -> io::Result<()> {
    let changes = LogChanges::start(tell)?;
    self.changes = Some(changes);

    Ok(())
  }

  pub fn stop_watching(&mut self) -> Result<(), Never> {
    drop(self.changes.take());

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read<'logs, Dependency: LogFiles>(
    &'logs mut self,
    processes: &'logs Path,
    user: u32,
  ) -> impl Effect<Obs, io::Error, Dependency> + 'logs {
    move |files: &mut Dependency| self.read_logs(processes, user, files)
  }

  fn read_logs(
    &mut self,
    processes: &Path,
    user: u32,
    files: &mut impl LogFiles,
  ) -> io::Result<Obs> {
    let Ok(()) = self.read_changes();

    let processes_2 = filesystem::read_directory(processes).run(files.files())?;
    let mut reading = Obs::CLOSED;
    let mut previous = std::mem::take(&mut self.progress);

    for process in processes_2.flatten() {
      let path = process.path();
      let Ok(kind) = process_kind(&path, user).run(files.files());

      let Ok(observed) = match kind {
        Process::Obs => self.read_process(&path, &mut previous, files),
        Process::Other => continue,
      };
      let Ok(combined) = combine(reading, observed);
      reading = combined;
    }

    self.read_reading(reading)
  }

  fn read_changes(&mut self) -> core::result::Result<(), Never> {
    match &self.changes {
      Some(changes) => {
        let Ok(()) = changes.observing();
      }
      None => {}
    }

    Ok(())
  }

  fn read_reading(&mut self, reading: Obs) -> io::Result<Obs> {
    match &mut self.changes {
      Some(changes) => {
        let Ok(()) = changes.retain(&self.progress);
      }
      None => {}
    }

    Ok(reading)
  }

  fn read_process(
    &mut self,
    process: &Path,
    previous: &mut BTreeMap<(u64, u64), Progress>,
    files: &mut impl LogFiles,
  ) -> Result<Obs, Never> {
    let fds = match filesystem::read_directory(process.join("fd")).run(files.files()) {
      Ok(fds) => fds,
      Err(_descriptors_unavailable) => return Ok(Obs::UNREADABLE),
    };

    let mut reading = None;

    for fd in fds.flatten() {
      let Ok(observation) = self.read_descriptor(&fd.path(), previous, files);

      match observation {
        Some(observed) => {
          let Ok(combined) = Self::read_fd(reading, observed);
          reading = Some(combined);
        }
        None => {}
      }
    }

    Self::read_process_with_reading(reading)
  }

  fn read_descriptor(
    &mut self,
    path: &Path,
    previous: &mut BTreeMap<(u64, u64), Progress>,
    files: &mut impl LogFiles,
  ) -> Result<Option<Obs>, Never> {
    let (file, metadata) = match open_log(path, files) {
      Ok(Some(log)) => log,
      Ok(None) => return Ok(None),
      Err(_descriptor_unavailable) => return Ok(None),
    };
    let Ok(key) = self.read_process_on_fd(&file, &metadata);
    let Ok(progress) = self.progress_for(previous, key);
    Ok(Some(match progress.read(file, metadata.len()) {
      Ok(observed) => observed,
      Err(_log_unreadable) => Obs::UNREADABLE,
    }))
  }

  fn progress_for(
    &mut self,
    previous: &mut BTreeMap<(u64, u64), Progress>,
    key: (u64, u64),
  ) -> Result<&mut Progress, Never> {
    use std::collections::btree_map::Entry;

    Ok(match self.progress.entry(key) {
      Entry::Occupied(known) => known.into_mut(),
      Entry::Vacant(slot) => {
        let Ok(saved) = Self::read_vacant(previous, key);
        slot.insert(saved)
      }
    })
  }

  fn read_process_on_fd(
    &mut self,
    file: &File,
    metadata: &Metadata,
  ) -> Result<(u64, u64), Never> {
    let key = (metadata.dev(), metadata.ino());

    match &mut self.changes {
      Some(changes) => {
        let Ok(()) = changes.observe(key, file);
      }
      None => {}
    }

    Ok(key)
  }

  fn read_vacant(
    previous: &mut BTreeMap<(u64, u64), Progress>,
    key: (u64, u64),
  ) -> Result<Progress, Never> {
    Ok(match previous.remove(&key) {
      Some(saved) => saved,
      None => Progress::default(),
    })
  }

  fn read_fd(reading: Option<Obs>, observed: Obs) -> Result<Obs, Never> {
    Ok(match reading {
      Some(earlier) => {
        let Ok(merged) = combine(earlier, observed);
        merged
      }
      None => observed,
    })
  }

  fn read_process_with_reading(reading: Option<Obs>) -> Result<Obs, Never> {
    Ok(match reading {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => Obs::UNREADABLE,
    })
  }
}

fn combine(first: Obs, second: Obs) -> Result<Obs, Never> {
  let Ok(streaming) = combine_output(first.streaming, second.streaming);
  let Ok(recording) = combine_output(first.recording, second.recording);

  Ok(Obs {
    streaming,
    recording,
  })
}

fn combine_output(first: Output, second: Output) -> Result<Output, Never> {
  Ok(match (first, second) {
    (Output::Active, _) | (_, Output::Active) => Output::Active,
    (Output::Invalid, _) | (_, Output::Invalid) => Output::Invalid,
    (Output::Idle, _) | (_, Output::Idle) => Output::Idle,
    (Output::Closed, Output::Closed) => Output::Closed,
  })
}

enum Process {
  Obs,
  Other,
}

impl From<bool> for Process {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Obs,
      false => Self::Other,
    }
  }
}

#[must_use]
fn process_kind<F: FileSystem>(process: &Path, user: u32) -> impl Effect<Process, Never, F> {
  move |files: &mut F| {
    let numeric = process
      .file_name()
      .is_some_and(|name| name.as_bytes().iter().all(u8::is_ascii_digit));

    match Equality::from(numeric) {
      Equality::Unequal => return Ok(Process::Other),
      Equality::Equal => {}
    }

    let owned = filesystem::metadata(process)
      .run(files)
      .is_ok_and(|metadata| metadata.uid() == user);

    match Equality::from(owned) {
      Equality::Unequal => Ok(Process::Other),
      Equality::Equal => identify_process(process, files),
    }
  }
}

fn identify_process(process: &Path, files: &mut impl FileSystem) -> Result<Process, Never> {
  let name = process_record(&process.join("comm"), files);

  match name.as_deref() {
    Ok(b"obs\n") => {}
    Ok(_) => return Ok(Process::Other),
    Err(_name_unavailable) => return Ok(Process::Other),
  }

  let live = process_record(&process.join("stat"), files).is_ok_and(|stat| {
    stat
      .rsplit(|byte| *byte == b')')
      .next()
      .and_then(|tail| tail.get(1))
      .is_some_and(|state| !matches!(state, b'Z' | b'X' | b'x'))
  });
  Ok(Process::from(live))
}

fn process_record(at: &Path, files: &mut impl FileSystem) -> io::Result<Vec<u8>> {
  let file = filesystem::open_read_only(at).run(files)?;

  console_core_bounded_reads::run(
    file,
    console_core_bounded_reads::bytes(PROCESS_RECORD_BYTES),
  )
  .map_err(io::Error::from)
}

fn open_log(fd: &Path, files: &mut impl LogFiles) -> io::Result<Option<(File, Metadata)>> {
  let target = filesystem::read_link(fd).run(files.files())?;
  let name = target.as_os_str().as_bytes();
  let Ok(log_name) = open_log_name(name);
  let path = Path::new(OsStr::from_bytes(log_name));
  let directory = path
    .parent()
    .reject(|dir| !dir.ends_with("obs-studio/logs"));
  let extension = path.extension().and_then(OsStr::to_str);

  match (directory, extension) {
    (Some(_), Some("txt")) => {}
    (None, _) | (Some(_), _) => return Ok(None),
  }

  open_writable_log(fd, files)
}

fn open_writable_log(
  fd: &Path,
  files: &mut impl LogFiles,
) -> io::Result<Option<(File, Metadata)>> {
  let link = filesystem::link_metadata(fd).run(files.files())?;

  match link.mode() & 0o200 {
    0 => return Ok(None),
    _writable => {}
  }

  let file = files.open_descriptor(fd)?;
  let metadata = console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::file_metadata(),
    &file,
  )?;

  Ok(metadata.is_file().then_some((file, metadata)))
}

fn open_log_name(name: &[u8]) -> core::result::Result<&[u8], Never> {
  Ok(match name.strip_suffix(b" (deleted)") {
    Some(before_deleted) => before_deleted,
    None => name,
  })
}

#[derive(Clone, Copy, Default)]
struct Progress {
  offset: u64,
  streaming: Activity,
  recording: Activity,
  line: Line,
}

#[derive(Clone, Copy, Default)]
enum Line {
  #[default]
  Starting,
  SkippingOversized,
}

#[derive(Clone, Copy, Default)]
enum Activity {
  #[default]
  Idle,
  Active,
}

impl Activity {
  fn output(self) -> Result<Output, Never> {
    Ok(match self {
      Self::Idle => Output::Idle,
      Self::Active => Output::Active,
    })
  }
}

enum Mark {
  Streaming(Activity),
  Recording(Activity),
}

impl Progress {
  fn read(&mut self, mut file: impl Read + Seek, length: u64) -> io::Result<Obs> {
    match length.cmp(&self.offset) {
      ::core::cmp::Ordering::Less => {
        *self = Self::default();
      }
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {}
    }

    let bytes = self.read_chunk(&mut file)?;
    self.consume(&bytes)
  }

  fn read_chunk(&self, file: &mut (impl Read + Seek)) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(self.offset))?;
    let limit = u32::try_from(READ_LIMIT).map_err(io::Error::other)?;
    let bytes = console_core_bounded_reads::run(
      file.take(READ_LIMIT),
      console_core_bounded_reads::bytes(limit),
    )?;
    Ok(bytes)
  }

  fn consume(&mut self, bytes: &[u8]) -> io::Result<Obs> {
    let read = u64::try_from(bytes.len()).map_err(io::Error::other)?;

    let complete_bytes = self.read_complete_bytes(bytes)?;

    let advance = match (read, complete_bytes) {
      (READ_LIMIT, 0) => {
        self.line = Line::SkippingOversized;

        read
      }
      (_, _) => complete_bytes,
    };
    self.offset = self.offset.within_limits_add(advance);

    self.read_limit(read)
  }

  fn read_complete_bytes(&mut self, bytes: &[u8]) -> io::Result<u64> {
    let mut complete_bytes = 0_u64;

    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
      let text = match line.strip_suffix(b"\n") {
        Some(text) => text,
        None => break,
      };

      let Ok(()) = self.read_line(text);

      let line_length = u64::try_from(line.len()).map_err(io::Error::other)?;
      complete_bytes = complete_bytes.within_limits_add(line_length);
    }

    Ok(complete_bytes)
  }

  fn read_line(&mut self, text: &[u8]) -> core::result::Result<(), Never> {
    match self.line {
      Line::Starting => {
        let Ok(mark) = marker(text);

        match mark {
          Some(Mark::Streaming(state)) => self.streaming = state,
          Some(Mark::Recording(state)) => self.recording = state,
          None => {}
        }
      }
      Line::SkippingOversized => self.line = Line::Starting,
    }

    Ok(())
  }

  fn read_limit(&mut self, read: u64) -> io::Result<Obs> {
    let Ok(streaming) = self.streaming.output();
    let Ok(recording) = self.recording.output();

    Ok(match Equality::from(read == READ_LIMIT) {
      Equality::Equal => Obs::UNREADABLE,
      Equality::Unequal => Obs {
        streaming,
        recording,
      },
    })
  }
}

fn marker(line: &[u8]) -> Result<Option<Mark>, Never> {
  let message = match line.get(12..) {
    Some(message) => message,
    None => return Ok(None),
  };

  Ok(
    [
      (
        b": ==== Streaming Start =".as_slice(),
        Mark::Streaming(Activity::Active),
      ),
      (
        b": ==== Streaming Stop =".as_slice(),
        Mark::Streaming(Activity::Idle),
      ),
      (
        b": ==== Recording Start =".as_slice(),
        Mark::Recording(Activity::Active),
      ),
      (
        b": ==== Recording Stop =".as_slice(),
        Mark::Recording(Activity::Idle),
      ),
    ]
    .into_iter()
    .find_map(|(prefix, mark)| message.starts_with(prefix).then_some(mark)),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use Output::{Active, Idle};
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_atomic_writes::whole;

  use std::io::Cursor;

  #[test]
  fn output_markers_track_each_stream_independently() -> io::Result<()> {
    let mut log = Progress::default();
    let mut bytes = b"00:00:00.000: ==== Recording Start ======\n".to_vec();
    let read = |log_2: &mut Progress, bytes_2: &[u8]| {
      let length = bytes_2.len().try_into().map_err(io::Error::other)?;
      log_2.read(Cursor::new(bytes_2), length)
    };

    for (appended, streaming, recording) in [
      (b"".as_slice(), Idle, Active),
      (
        b"00:00:01.000: ==== Streaming Start ===".as_slice(),
        Idle,
        Active,
      ),
      (b"===\n".as_slice(), Active, Active),
      (
        b"00:00:02.000: warning: ==== Streaming Stop ====\n".as_slice(),
        Active,
        Active,
      ),
      (
        b"00:00:03.000: ==== Streaming Stop ======\n".as_slice(),
        Idle,
        Active,
      ),
      (
        b"00:00:04.000: ==== Recording Stop ======\n".as_slice(),
        Idle,
        Idle,
      ),
    ] {
      bytes.extend(appended);
      let observed = read(&mut log, &bytes)?;
      assert_eq!(
        observed,
        Obs {
          streaming,
          recording
        }
      );
    }

    Ok(())
  }

  #[test]
  fn an_oversized_line_cannot_start_streaming_from_its_tail() -> io::Result<()> {
    let mut log = Progress::default();
    let mut bytes = vec![b' '; 1_048_576];
    bytes.extend_from_slice(b"00:00:01.000: ==== Streaming Start ======\n");
    bytes.extend_from_slice(b"00:00:02.000: ==== Recording Start ======\n");
    let length = u64::try_from(bytes.len()).map_err(io::Error::other)?;

    let first = log.read(Cursor::new(&bytes), length)?;
    assert_eq!(first, Obs::UNREADABLE);

    let second = log.read(Cursor::new(&bytes), length)?;
    assert_eq!(
      second,
      Obs {
        streaming: Idle,
        recording: Active,
      },
    );

    Ok(())
  }

  #[test]
  fn a_stale_log_has_no_effect_without_a_running_obs_holding_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("stream-privacy"),
    )?;
    let proc = root.join("proc");
    let running = proc.join("1234");
    let log_dir = root.join("obs-studio/logs");
    let log = log_dir.join("current.txt");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(running.join("fd")),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(&log_dir),
    )?;
    let mut logs = prepare_logs(&running, &log_dir, log)?;
    check_logs(&proc, &running, &mut logs)
  }

  #[cfg(test)]
  fn prepare_logs(
    running: &std::path::PathBuf,
    log_dir: &std::path::PathBuf,
    log: std::path::PathBuf,
  ) -> Result<Logs, Box<dyn std::error::Error>> {
    LocalFiles::run(whole(&running.join("comm"), b"obs\n"))?;
    LocalFiles::run(whole(&running.join("stat"), b"1234 (obs) S 1 2\n"))?;
    LocalFiles::run(whole(&log, b"00:00:01.000: ==== Streaming Start ======\n"))?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(log, running.join("fd/11")),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(
        log_dir.join("rotated.txt"),
        running.join("fd/12"),
      ),
    )?;
    Ok(Logs::default())
  }

  #[cfg(test)]
  fn check_logs(
    proc: &std::path::PathBuf,
    running: &std::path::PathBuf,
    logs: &mut Logs,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let uid = {
      let Ok(user) =
        console_device_locations::Locations::user_id(&mut console_device_locations::LocalPlaces);
      user
    };

    let mut files = LocalLogFiles::default();
    let read = logs.read(proc, uid).run(&mut files)?;
    assert_eq!(
      read,
      Obs {
        streaming: Active,
        recording: Idle
      }
    );
    LocalFiles::run(whole(&running.join("stat"), b"1234 (obs) Z 1 2\n"))?;
    let logs_read = logs.read(proc, uid).run(&mut files)?;
    assert_eq!(logs_read, Obs::CLOSED);

    Ok(())
  }
}
