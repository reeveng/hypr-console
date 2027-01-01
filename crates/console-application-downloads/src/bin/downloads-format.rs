//! Make everything in a folder the one format this device keeps.
//!
//!     downloads-format                     the music folder and the videos folder
//!     downloads-format /run/media/stick    whatever is in there
//!     downloads-format --music-library     audio within the configured music folder
//!
//! Sound becomes opus and a film becomes mkv, which are what the fetcher
//! already writes, so a folder this has been over is a folder one program can
//! play the whole of. Independently: a film in the music folder is still made a
//! film, because what a file is is a question about the file rather than about
//! which folder someone left it in.
//!
//! What is replaced goes to the wastebasket. `gio trash` rather than unlinking,
//! the same as the Files panel deletes with, so an afternoon's conversion
//! someone regrets is an afternoon's walk back rather than a loss.
//!
//! The folder command works on the selected directory. Music Library walks
//! album subfolders as well and converts regular audio files.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Output};

use console_core_arguments::{Flag, Operands, Presence, Takes, read};
use console_operating_system_directory_listing::Descend;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;

use console_application_downloads::getting;
use console_application_downloads::same::{self, Threads, Wants};
use console_application_downloads::store::{self, Kind};
use console_device_applications::service;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_music_library::selection::Selection;
use console_notifications_client::saying::Content;
use console_operating_system::gio::Gio;
use console_program_lifetime::{Effect, wait_for_exit};

#[path = "downloads-format/music.rs"]
mod music;

const THERE: &str = "there";

const KIND: &str = "downloads-format";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Made {
  It,
  None,
}

enum SourceFile {
  Regular,
  Other,
}

impl From<bool> for SourceFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ran {
  Fine,
  Badly,
}

#[derive(Clone, Copy)]
enum Purpose {
  MusicLibrary,
  Folder,
}

const MUSIC_LIBRARY: Flag = Flag {
  spelling: "--music-library",
  takes: Takes::None,
  about: "convert audio in the configured Music Library and its album folders to Opus",
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "downloads-format",
  about: "make everything in FOLDER the one format this device keeps; with no FOLDER, the music folder and the videos folder",
  flags: &[MUSIC_LIBRARY],
  operands: Operands::Optional("FOLDER"),
};

fn main() -> ExitCode {
  let native: Vec<OsString> = std::env::args_os().skip(1).collect();
  use console_operating_system::program_runtime::background_job::queue::WORKER;

  match (
    native.first().and_then(|mode| mode.to_str()),
    native.as_slice(),
  ) {
    (Some(WORKER), [_, folder]) => {
      let Ok(status) = worker(Path::new(folder));
      return status;
    }
    _ => {}
  }

  let Ok(folder) = main_folder(&native);

  match folder {
    Some(path) => {
      let Ok(_) = format(Some(Path::new(path)));

      return ExitCode::SUCCESS;
    }
    None => {}
  }

  let Ok(status) = command(native);
  status
}

fn worker(path: &Path) -> Result<ExitCode, Never> {
  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_directory(path)) {
    Ok(_) => {}
    Err(fault) => {
      console_core_logging::warn!("reading the conversion folder: {fault}");
      return Ok(ExitCode::FAILURE);
    }
  }

  let Ok(converted) = format(Some(path));
  Ok(match converted.left {
    0 => ExitCode::SUCCESS,
    1.. => ExitCode::FAILURE,
  })
}

fn command(native: Vec<OsString>) -> Result<ExitCode, Never> {
  let words = match native
    .into_iter()
    .map(OsString::into_string)
    .collect::<Result<Vec<_>, _>>()
  {
    Ok(words) => words,
    Err(word) => {
      eprintln!("invalid downloads-format argument {word:?}");

      return Ok(ExitCode::from(2));
    }
  };

  let line = match read(&COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };
  selected(&line)
}

fn selected(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<ExitCode, Never> {
  let Ok(operands) = line.operands();
  let Ok(music) = line.presence(MUSIC_LIBRARY);

  match (music, operands.first()) {
    (Presence::Present, Some(_)) => {
      eprintln!("--music-library uses the configured library folder; omit FOLDER");

      return Ok(ExitCode::from(2));
    }
    (Presence::Present, None) => {
      let Ok(library) = getting::into(Kind::Sound).run(&mut (LocalPlaces, LocalFiles));
      let Ok(status) = music::format(&library);

      return Ok(status);
    }
    (Presence::Absent, chosen) => {
      let Ok(_) = format(chosen.map(Path::new));
    }
  }

  Ok(ExitCode::SUCCESS)
}

fn main_folder(native: &Vec<OsString>) -> Result<Option<&OsString>, Never> {
  Ok(match native.as_slice() {
    [path] => (matches!(
      (path.to_str(), path.as_encoded_bytes().starts_with(b"--")),
      (None, false)
    ))
    .then_some(path),
    [end, path] => (matches!((end == "--", path.to_str()), (true, None))).then_some(path),
    _ => None,
  })
}

fn format(folder: Option<&Path>) -> Result<Converted, Never> {
  let Ok(where_) = format_where(folder);
  let mut converted = Converted::default();

  for folder_2 in &where_ {
    let Ok(wanting) = wanting(folder_2);

    for path in wanting {
      let Ok(wanted) = same::wants_at(&path);
      let Ok(result) = match what(&path, wanted) {
        Ok(Some(kind)) => made_one(&path, kind, Purpose::Folder),
        Ok(None) => Ok(Made::None),
        Err(fault) => {
          console_core_logging::warn!("probing {} for conversion: {fault}", path.display());

          Ok(Made::None)
        }
      };
      let Ok(()) = converted.record(result);
    }
  }

  let Ok(()) = notify(converted, &where_);
  Ok(converted)
}

fn format_where(folder: Option<&Path>) -> Result<Vec<PathBuf>, Never> {
  let where_: Vec<PathBuf> = match folder {
    Some(chosen) => vec![chosen.to_path_buf()],
    None => Kind::BOTH
      .iter()
      .map(|kind| {
        let Ok(into) = getting::into(*kind).run(&mut (LocalPlaces, LocalFiles));

        into
      })
      .collect(),
  };
  Ok(where_)
}

fn refresh_music_catalogue() -> Result<(), Never> {
  let Ok(mut index) = LocalInternalPrograms::run(InternalProgram::MusicIndex.command());

  match Effect::run(wait_for_exit(), &mut index) {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => {
        console_core_logging::warn!("refreshing the converted Music Library: {status}")
      }
    },
    Err(fault) => console_core_logging::warn!("refreshing the converted Music Library: {fault}"),
  }

  Ok(())
}

fn visible_entry(path: &Path) -> Result<Descend, Never> {
  Ok(match path.file_name().map(OsStr::as_encoded_bytes) {
    Some([b'.', ..]) => Descend::Past,
    Some(_) | None => Descend::Into,
  })
}

fn music_candidate(path: &Path) -> std::io::Result<Option<Kind>> {
  let Ok(visibility) = visible_entry(path);
  let Ok(wanted) = same::wants_at(path);

  match (visibility, wanted) {
    (Descend::Into, Wants::Made(Kind::Sound) | Wants::Ask) => {}
    (Descend::Past, _) | (Descend::Into, _) => return Ok(None),
  }

  let metadata = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(path),
  )?;

  music_candidate_with_metadata(path, wanted, &metadata)
}

fn music_candidate_with_metadata(
  path: &Path,
  wanted: Wants,
  metadata: &std::fs::Metadata,
) -> std::io::Result<Option<Kind>> {
  match SourceFile::from(metadata.is_file()) {
    SourceFile::Regular => {}
    SourceFile::Other => return Ok(None),
  }

  let kind = what(path, wanted)?;

  Ok(kind.reject(|media| *media != Kind::Sound))
}

fn wanting(folder: &Path) -> Result<Vec<PathBuf>, Never> {
  let reading = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(folder),
  ) {
    Ok(reading) => reading,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  let mut found: Vec<PathBuf> = reading
    .flatten()
    .flat_map(|entry| {
      let path = entry.path();
      let metadata = match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&path),
      ) {
        Ok(metadata) => metadata,
        Err(fault) => {
          eprintln!("examining {}: {fault}", path.display());

          return None;
        }
      };
      let Ok(wanted) = same::wants_at(&path);

      (matches!(
        (metadata.is_file(), wanted),
        (true, Wants::Ask | Wants::Made(_))
      ))
      .then_some(path)
    })
    .collect();
  found.sort();
  Ok(found)
}

fn what(path: &Path, wanted: Wants) -> std::io::Result<Option<Kind>> {
  Ok(match wanted {
    Wants::Made(kind) => Some(kind),
    Wants::Ask => {
      let Ok(about) = same::about(path);
      let said = run_output(&about)?;
      let Ok(inside) = same::inside(&said);

      Some(inside)
    }
    Wants::None | Wants::Leave => None,
  })
}

fn made_one(path: &Path, conversion: Kind, purpose: Purpose) -> Result<Made, Never> {
  let Ok(to) = same::beside(path, conversion);

  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(&to),
  ) {
    Ok(_existing) => return Ok(Made::None),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        eprintln!("checking {}: {fault}", to.display());

        return Ok(Made::None);
      }
    },
  }

  made_one_with_to(path, conversion, purpose, &to)
}

fn made_one_with_to(
  path: &Path,
  conversion: Kind,
  purpose: Purpose,
  to: &PathBuf,
) -> Result<Made, Never> {
  let parent = match path.parent().reject(|parent| parent.as_os_str().is_empty()) {
    Some(parent) => parent,
    None => Path::new("."),
  };
  let work = match store::Scratch::beside(parent, "conversion") {
    Ok(work) => work,
    Err(fault) => {
      eprintln!(
        "preparing conversion scratch beside {}: {fault}",
        path.display()
      );

      return Ok(Made::None);
    }
  };
  let Ok(folder) = work.path();
  let result = made_in(folder, path, to, conversion, purpose);
  let Ok(()) = LocalFiles::run(work.cleanup());

  result
}

fn made_in(
  folder: &Path,
  path: &Path,
  to: &Path,
  conversion: Kind,
  purpose: Purpose,
) -> Result<Made, Never> {
  let part = match conversion {
    Kind::Film => folder.join("converted.mkv"),
    Kind::Sound => folder.join("converted.opus"),
    Kind::Book => return Ok(Made::None),
  };
  let files = Conversion {
    original: path,
    prepared: &part,
    destination: to,
  };
  made_in_with_files(path, conversion, purpose, &files)
}

fn made_in_with_files(
  path: &Path,
  conversion: Kind,
  purpose: Purpose,
  files: &Conversion<'_>,
) -> Result<Made, Never> {
  let original = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(path),
  ) {
    Ok(original) => match (purpose, original.is_file().then_some(())) {
      (Purpose::MusicLibrary, None) => return Ok(Made::None),
      (Purpose::Folder, _) | (Purpose::MusicLibrary, Some(())) => {
        let Ok(revision) = FileRevision::of(&original);

        revision
      }
    },
    Err(fault) => {
      console_core_logging::warn!("reading {} before conversion: {fault}", path.display());

      return Ok(Made::None);
    }
  };
  made_in_with_original(conversion, purpose, files, original)
}

fn made_in_with_original(
  conversion: Kind,
  purpose: Purpose,
  files: &Conversion<'_>,
  original: FileRevision,
) -> Result<Made, Never> {
  let threads = match purpose {
    Purpose::Folder => Threads::Automatic,
    Purpose::MusicLibrary => Threads::One,
  };
  let Ok(converted) = convert(files, conversion, threads);

  match converted {
    Ran::Fine => put_in_place(files, original, purpose),
    Ran::Badly => Ok(Made::None),
  }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct FileRevision {
  device: u64,
  inode: u64,
  changed: i64,
  nanos: i64,
}

impl FileRevision {
  fn of(info: &std::fs::Metadata) -> Result<Self, Never> {
    Ok(Self {
      device: info.dev(),
      inode: info.ino(),
      changed: info.ctime(),
      nanos: info.ctime_nsec(),
    })
  }
}

struct Conversion<'a> {
  original: &'a Path,
  prepared: &'a Path,
  destination: &'a Path,
}

fn convert(files: &Conversion<'_>, kind: Kind, threads: Threads) -> Result<Ran, Never> {
  match kind {
    Kind::Film => {
      let Ok(film) = same::film(files.original, files.prepared);

      ran(&film)
    }
    Kind::Sound => {
      let Ok(image) = cover(files, threads);
      let Ok(sound) = same::sound(files.original, files.prepared, image.as_deref(), threads);

      ran(&sound)
    }
    Kind::Book => Ok(Ran::Badly),
  }
}

enum SourceRevision {
  Unchanged,
  Modified,
}

impl From<bool> for SourceRevision {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Unchanged,
      false => Self::Modified,
    }
  }
}

fn put_in_place(
  files: &Conversion<'_>,
  revision: FileRevision,
  purpose: Purpose,
) -> Result<Made, Never> {
  let editable = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(files.original),
  ) {
    Ok(file) => {
      let Ok(current) = FileRevision::of(&file);

      SourceRevision::from(current == revision)
    }
    Err(fault) => {
      console_core_logging::warn!(
        "checking {} after conversion: {fault}",
        files.original.display()
      );

      return Ok(Made::None);
    }
  };

  put_editable(files, purpose, editable)
}

fn put_editable(
  files: &Conversion<'_>,
  purpose: Purpose,
  editable: SourceRevision,
) -> Result<Made, Never> {
  match editable {
    SourceRevision::Unchanged => {}
    SourceRevision::Modified => {
      console_core_logging::warn!("{} changed during conversion", files.original.display());

      return Ok(Made::None);
    }
  }

  let to = files.destination;

  match LocalFiles::run(console_operating_system_atomic_writes::rename_without_overwriting(
    files.prepared,
    to,
  )) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!("putting {} in place: {fault}", to.display());

      return Ok(Made::None);
    }
  }

  put_to(files, purpose, to)
}

fn put_to(files: &Conversion<'_>, purpose: Purpose, to: &Path) -> Result<Made, Never> {
  match replace_original(files, purpose) {
    Err(fault) => {
      console_core_logging::warn!("replacing {}: {fault}", files.original.display());

      match store::remove_if_present(to) {
        Ok(()) => {}
        Err(fault_2) => eprintln!(
          "removing the converted copy {}: {fault}",
          to.display(),
          fault = fault_2
        ),
      }

      Ok(Made::None)
    }
    Ok(()) => Ok(Made::It),
  }
}

fn replace_original(files: &Conversion<'_>, purpose: Purpose) -> std::io::Result<()> {
  match purpose {
    Purpose::MusicLibrary => {
      Selection::copy_decision(files.original, files.destination)
        .run(&mut (LocalPlaces, LocalFiles))?;
    }
    Purpose::Folder => {}
  }

  Gio::run(service::trash(files.original))
}

fn cover(files: &Conversion<'_>, threads: Threads) -> Result<Option<String>, Never> {
  let jpg = files.prepared.with_file_name("cover.jpg");
  let Ok(arguments) = same::cover(files.original, &jpg, threads);
  let Ok(read) = ran(&arguments);

  match read {
    Ran::Badly => return Ok(None),
    Ran::Fine => {}
  }

  cover_with_jpg(&jpg)
}

fn cover_with_jpg(jpg: &PathBuf) -> Result<Option<String>, Never> {
  let held = match LocalFiles::run(console_operating_system_atomic_writes::read_bytes(jpg)) {
    Ok(held) => held,
    Err(fault) => {
      eprintln!("reading back the cover ffmpeg wrote: {fault}");

      return Ok(None);
    }
  };

  Ok(match held.as_slice() {
    [] => None,
    [_, ..] => {
      let Ok(block) = same::block("image/jpeg", &held);

      Some(block)
    }
  })
}

fn invoke(arguments: &[OsString]) -> std::io::Result<Output> {
  let (program, rest) = arguments
    .split_first()
    .ok_or_else(|| std::io::Error::other("missing program"))?;

  console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    }
    .args(rest),
  )
}

fn ran(arguments: &[OsString]) -> Result<Ran, Never> {
  Ok(match invoke(arguments) {
    Ok(done) => match done.status.code() {
      Some(0) => Ran::Fine,
      Some(_) | None => Ran::Badly,
    },
    Err(fault) => {
      eprintln!("the conversion tool could not start: {fault}");

      Ran::Badly
    }
  })
}

fn run_output(arguments: &[OsString]) -> std::io::Result<String> {
  let done = invoke(arguments)?;

  match done.status.code() {
    Some(0) => String::from_utf8(done.stdout).map_err(std::io::Error::other),
    Some(_) | None => Err(std::io::Error::other(format!(
      "format probe exited with {}",
      done.status
    ))),
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Converted {
  made: u32,
  left: u32,
}

impl Converted {
  fn record(&mut self, result: Made) -> Result<(), Never> {
    match result {
      Made::It => self.made = self.made.within_limits_add(1),
      Made::None => self.left = self.left.within_limits_add(1),
    }

    Ok(())
  }
}

fn notify(converted: Converted, where_: &[PathBuf]) -> Result<(), Never> {
  let Converted { made, left } = converted;
  let Ok(folders) = notify_folders(where_);
  let Ok(said) = converted.message();
  let options = console_notifications_client::delivery::Options {
    app_name: Some("Downloads"),
    icon: Some("folder-music"),
    ..Default::default()
  };
  let Ok(mut notify) = options.command(&folders.join(" and "), Some(&said));
  let started = Effect::run(wait_for_exit(), &mut notify);

  match started {
    Ok(_) => {}
    Err(fault) => {
      eprintln!("telling someone the folder is one format: {fault}");
      println!("{} {said}", folders.join(" and "));
    }
  }

  match (left, made) {
    (1.., 0) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::saying::report(
          console_notifications_client::Application("Downloads"),
          KIND,
          Content {
            summary: &format!("Couldn't convert {}", folders.join(" and ")),
            body: &said,
          },
        ),
      );
    }
    (0, _) | (1.., 1..) => {}
  }

  Ok(())
}

impl Converted {
  fn message(self) -> Result<String, Never> {
    Ok(match (self.made, self.left) {
      (0, 0) => "Already converted".to_string(),
      (0, left) => format!("Couldn't convert {left} files"),
      (made, 0) => format!("Converted {made} files"),
      (made, left) => format!("Converted {made} files, skipped {left}"),
    })
  }
}

fn notify_folders(where_: &[PathBuf]) -> Result<Vec<String>, Never> {
  let folders: Vec<String> = where_
    .iter()
    .map(|at| match at.file_name() {
      Some(name) => match name.to_str() {
        Some(text) => text.to_string(),
        None => format!("{name:?}"),
      },
      None => THERE.to_string(),
    })
    .collect();
  Ok(folders)
}
