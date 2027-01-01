//! Fonts read from disk: one file, every font under a directory, and a file read once and shared.
//!
//! A directory is walked depth first in the order it lists, descending into a
//! directory the moment it is met, and a file is a font when its extension says
//! TrueType or OpenType, single or collection, in either case. The walk keeps a
//! stack of the directories it is inside rather than calling itself, so how
//! deep a tree goes is a length rather than a stack frame per level.
//!
//! A link is followed and the walk goes on from where it leads, under that
//! name, and nothing reached through a link is visited a second time. What has
//! been visited is only written down once the first link is met: from then on a
//! path is skipped when it was seen before, and before then nothing is, which
//! is how the upstream reader walked and so is the set of faces it found. A
//! directory or entry that cannot be read is passed over and said in the log.
//!
//! A face read from a file keeps only its path and reads the file again each time
//! its bytes are asked for. `make_shared_face_data` reads it once and hands every
//! face of that file the same owned bytes.

use console_core_arithmetic::WithinLimitsAdd;
#[cfg(feature = "memmap")]
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::FileType;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use console_core_iteration::Step;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Writer};
use console_operating_system_workers::{Cores, for_each};

use crate::{Database, Emptiness, FaceInfo, Source, faces};
#[cfg(feature = "memmap")]
use crate::{SharedFontData, shared_font_data};

pub(crate) type Seen = BTreeSet<PathBuf>;

enum EntryKind {
  File,
  Directory,
  Link,
  Other,
}

impl From<FileType> for EntryKind {
  fn from(file_type: FileType) -> Self {
    let known_kind = file_type
      .is_file()
      .then_some(Self::File)
      .or_else(|| file_type.is_dir().then_some(Self::Directory))
      .or_else(|| file_type.is_symlink().then_some(Self::Link));

    match known_kind {
      Some(kind) => kind,
      None => Self::Other,
    }
  }
}

enum Visit {
  First,
  Repeated,
}

impl From<bool> for Visit {
  fn from(first_visit: bool) -> Self {
    match first_visit {
      true => Self::First,
      false => Self::Repeated,
    }
  }
}

struct Walk<'a> {
  files: Vec<PathBuf>,
  pending: Vec<filesystem::ReadDir>,
  seen: &'a mut Seen,
}

pub trait FontSources {
  type Files: FileSystem + Reader + Writer;
  type Places: Locations;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn read_faces(
    &mut self,
    paths: &[PathBuf],
  ) -> Result<Vec<std::io::Result<Vec<FaceInfo>>>, Never>;

  #[cfg(feature = "fontconfig")]
  fn configuration_file(&mut self) -> Result<Option<PathBuf>, Never>;
}

pub struct LocalFontSources {
  files: LocalFiles,
  places: LocalPlaces,
}

impl LocalFontSources {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalFontSources {
  fn default() -> Self {
    Self {
      files: LocalFiles,
      places: LocalPlaces,
    }
  }
}

impl FontSources for LocalFontSources {
  type Files = LocalFiles;
  type Places = LocalPlaces;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn read_faces(
    &mut self,
    paths: &[PathBuf],
  ) -> Result<Vec<std::io::Result<Vec<FaceInfo>>>, Never> {
    read_files(paths)
  }

  #[cfg(feature = "fontconfig")]
  fn configuration_file(&mut self) -> Result<Option<PathBuf>, Never> {
    crate::system::configuration_file()
  }
}

impl Database {
  #[must_use = "this effect does nothing until it is run"]
  pub fn load_font_file<Dependency: FontSources>(
    &mut self,
    path: impl AsRef<Path>,
  ) -> impl Effect<(), std::io::Error, Dependency> {
    move |sources: &mut Dependency| {
      let file_path = path.as_ref();
      let read = read_faces(file_path, sources.files())?;
      let Ok(()) = self.record_faces(file_path, read);

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn load_fonts_dir<Dependency: FontSources>(
    &mut self,
    dir: impl AsRef<Path>,
  ) -> impl Effect<(), Never, Dependency> {
    move |sources: &mut Dependency| {
      let mut seen = Seen::new();

      self.load_fonts_dir_impl(dir.as_ref(), &mut seen, sources)
    }
  }

  fn record_faces(&mut self, path: &Path, read: Vec<FaceInfo>) -> Result<(), Never> {
    for face in read {
      match self.push_face_info(face) {
        Ok(_id) => {}
        Err(full) => {
          console_core_logging::warn!("loading font '{}': {full}", path.display());
          break;
        }
      }
    }

    Ok(())
  }

  pub(crate) fn load_fonts_dir_impl(
    &mut self,
    dir: &Path,
    seen: &mut Seen,
    sources: &mut impl FontSources,
  ) -> Result<(), Never> {
    let Ok(files) = font_files(dir, seen, sources.files());

    self.load_files(&files, sources)
  }

  pub(crate) fn load_system_font_dir(
    &mut self,
    dir: &Path,
    seen: &mut Seen,
    sources: &mut impl FontSources,
  ) -> Result<(), Never> {
    let Ok(files) = font_files(dir, seen, sources.files());

    match crate::catalogue::load(dir, &files).run(sources) {
      Ok(Some(fonts)) => {
        for (path, faces) in files.iter().zip(fonts) {
          let Ok(()) = self.record_faces(path, faces);
        }

        Ok(())
      }
      Ok(None) => self.load_files(&files, sources),
      Err(fault) => {
        console_core_logging::debug!(
          "Using an uncached font scan for '{}': {fault}",
          dir.display()
        );

        self.load_files(&files, sources)
      }
    }
  }

  fn load_files(
    &mut self,
    files: &[PathBuf],
    sources: &mut impl FontSources,
  ) -> Result<(), Never> {
    let Ok(answers) = sources.read_faces(files);

    for (path, answer) in files.iter().zip(answers) {
      match answer {
        Ok(read) => self.record_faces(path, read)?,
        Err(fault) => console_core_logging::warn!("Failed to load '{}': {fault}", path.display()),
      }
    }

    Ok(())
  }

  #[cfg(feature = "memmap")]
  #[must_use = "this effect does nothing until it is run"]
  pub fn make_shared_face_data<Dependency: FontSources>(
    &mut self,
    id: crate::ID,
  ) -> impl Effect<Option<(SharedFontData, u32)>, Never, Dependency> {
    move |sources: &mut Dependency| self.share_face_data(id, sources.files())
  }

  #[cfg(feature = "memmap")]
  fn share_face_data(
    &mut self,
    id: crate::ID,
    files: &mut impl FileSystem,
  ) -> Result<Option<(SharedFontData, u32)>, Never> {
    let Ok(found) = self.faces.get(id);
    let face_info = match found {
      Some(face_info) => face_info,
      None => return Ok(None),
    };
    let face_index = face_info.index;
    let path = match &face_info.source {
      Source::Binary(data) | Source::SharedFile(_, data) => {
        return Ok(Some((SharedFontData::clone(data), face_index)));
      }
      Source::File(path) => path.clone(),
    };
    let data = match filesystem::read(&path).run(files) {
      Ok(data) => data,
      Err(fault) => {
        console_core_logging::warn!("Cannot read shared font '{}': {}", path.display(), fault);

        return Ok(None);
      }
    };
    let Ok(shared_data) = shared_font_data(data);
    let shared_source = Source::SharedFile(path.clone(), SharedFontData::clone(&shared_data));

    let Ok(()) = self.share_face_data_faces(&path, &shared_source);

    Ok(Some((shared_data, face_index)))
  }

  #[cfg(feature = "memmap")]
  fn share_face_data_faces(
    &mut self,
    path: &PathBuf,
    shared_source: &Source,
  ) -> Result<(), Never> {
    let Ok(faces) = self.faces.iter_mut();

    for face in faces {
      match &face.source {
        Source::File(face_path) => match face_path.cmp(path) {
          Ordering::Equal => face.source = shared_source.clone(),
          Ordering::Less | Ordering::Greater => {}
        },
        Source::Binary(_) | Source::SharedFile(..) => {}
      }
    }

    Ok(())
  }

  #[cfg(feature = "memmap")]
  pub fn make_face_data_unshared(&mut self, id: crate::ID) -> Result<(), Never> {
    let Ok(found) = self.faces.get(id);
    let face_info = match found {
      Some(face_info) => face_info,
      None => return Ok(()),
    };
    let shared_path = match &face_info.source {
      Source::SharedFile(path, _) => path.clone(),
      Source::File(_) | Source::Binary(_) => return Ok(()),
    };
    self.make_shared_path(&shared_path)
  }

  #[cfg(feature = "memmap")]
  fn make_shared_path(&mut self, shared_path: &PathBuf) -> Result<(), Never> {
    let unshared_source = Source::File(shared_path.clone());

    let Ok(faces) = self.faces.iter_mut();

    for face in faces {
      match &face.source {
        Source::SharedFile(face_path, _) => match face_path.cmp(shared_path) {
          Ordering::Equal => face.source = unshared_source.clone(),
          Ordering::Less | Ordering::Greater => {}
        },
        Source::File(_) | Source::Binary(_) => {}
      }
    }

    Ok(())
  }
}

fn font_files(
  dir: &Path,
  seen: &mut Seen,
  files: &mut impl FileSystem,
) -> Result<Vec<PathBuf>, Never> {
  let directory = match filesystem::read_directory(dir).run(files) {
    Ok(directory) => directory,
    Err(fault) => {
      console_core_logging::debug!("Skipping font directory '{}': {fault}", dir.display());

      return Ok(Vec::new());
    }
  };
  let walk = Walk {
    files: Vec::new(),
    pending: Vec::from([directory]),
    seen,
  };

  let walked = console_core_iteration::iterate((walk, files), |(current, files_2)| {
    let Ok(next) = step(current, files_2);
    Ok(match next {
      Step::Again(next_2) => Step::Again((next_2, files_2)),
      Step::Halt(paths) => Step::Halt(paths),
    })
  });
  font_files_with_walked(dir, walked)
}

fn font_files_with_walked(
  dir: &Path,
  walked: Result<Vec<PathBuf>, console_core_iteration::Endless>,
) -> Result<Vec<PathBuf>, Never> {
  Ok(match walked {
    Ok(files_3) => files_3,
    Err(endless) => {
      console_core_logging::error!(
        "Font directory walk under '{}' ended: {endless}",
        dir.display()
      );

      Vec::new()
    }
  })
}

fn read_files(files: &[PathBuf]) -> Result<Vec<std::io::Result<Vec<FaceInfo>>>, Never> {
  let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));

  Ok(
    match cores.run(for_each(files, |path| read_faces(path, &mut LocalFiles))) {
      Ok(answers) => answers,
      Err(fault) => {
        console_core_logging::warn!("Loading fonts concurrently: {fault}");

        files
          .iter()
          .map(|path| read_faces(path, &mut LocalFiles))
          .collect()
      }
    },
  )
}

fn read_faces(path: &Path, files: &mut impl FileSystem) -> std::io::Result<Vec<FaceInfo>> {
  let data = filesystem::read(path).run(files)?;
  let source = Source::File(path.to_path_buf());
  let Ok(read) = faces::read(&source, &data, &format_args!("'{}'", path.display()));

  Ok(read)
}

fn step<'walk>(
  mut walk: Walk<'walk>,
  files: &mut impl FileSystem,
) -> Result<Step<Walk<'walk>, Vec<PathBuf>>, Never> {
  let next = match walk.pending.last_mut() {
    Some(directory) => directory.next(),
    None => return Ok(Step::Halt(walk.files)),
  };

  match next {
    Some(Ok(entry)) => {
      let Ok(()) = visit(&mut walk, entry, files);
    }
    Some(Err(fault)) => {
      console_core_logging::debug!("Skipping unreadable font directory entry: {}", fault)
    }
    None => {
      let _finished = walk.pending.pop();
    }
  }

  Ok(Step::Again(walk))
}

fn visit(
  walk: &mut Walk,
  entry: filesystem::DirectoryEntry,
  files: &mut impl FileSystem,
) -> Result<(), Never> {
  let Ok(reached) = reach(entry, walk.seen, files);
  let (path, kind) = match reached {
    Some(reached_2) => reached_2,
    None => return Ok(()),
  };

  match kind {
    EntryKind::File => {
      let Ok(font) = font_extension(&path);

      match font {
        Extension::Font => walk.files.push(path),
        Extension::Other => {}
      }
    }
    EntryKind::Directory => match filesystem::read_directory(&path).run(files) {
      Ok(directory) => walk.pending.push(directory),
      Err(fault) => {
        console_core_logging::debug!("Skipping font directory '{}': {}", path.display(), fault)
      }
    },
    EntryKind::Link | EntryKind::Other => {}
  }

  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Extension {
  Font,
  Other,
}

fn font_extension(path: &Path) -> Result<Extension, Never> {
  Ok(
    match path.extension().and_then(|extension| extension.to_str()) {
      Some("ttf" | "ttc" | "TTF" | "TTC" | "otf" | "otc" | "OTF" | "OTC") => Extension::Font,
      Some(_) | None => Extension::Other,
    },
  )
}

fn reach(
  entry: filesystem::DirectoryEntry,
  seen: &mut Seen,
  files: &mut impl FileSystem,
) -> Result<Option<(PathBuf, EntryKind)>, Never> {
  let path = entry.path();
  let file_type = match entry.file_type() {
    Ok(file_type) => file_type,
    Err(fault) => {
      console_core_logging::debug!("Cannot inspect font entry '{}': {}", path.display(), fault);

      return Ok(None);
    }
  };

  match EntryKind::from(file_type) {
    EntryKind::Link => followed(path, seen, files),
    kind @ (EntryKind::File | EntryKind::Directory | EntryKind::Other) => {
      reach_for_kind(seen, path, kind)
    }
  }
}

fn reach_for_kind(
  seen: &mut Seen,
  path: PathBuf,
  kind: EntryKind,
) -> Result<Option<(PathBuf, EntryKind)>, Never> {
  match Emptiness::from(seen.is_empty()) {
    Emptiness::Empty => Ok(Some((path, kind))),
    Emptiness::NonEmpty => match Visit::from(seen.insert(path.clone())) {
      Visit::First => Ok(Some((path, kind))),
      Visit::Repeated => Ok(None),
    },
  }
}

fn followed(
  link: PathBuf,
  seen: &mut Seen,
  files: &mut impl FileSystem,
) -> Result<Option<(PathBuf, EntryKind)>, Never> {
  let target = match filesystem::metadata(&link).run(files) {
    Ok(target) => target,
    Err(fault) => {
      console_core_logging::debug!("Cannot follow font link '{}': {}", link.display(), fault);

      return Ok(None);
    }
  };
  let canonical = match filesystem::canonicalize(&link).run(files) {
    Ok(canonical) => canonical,
    Err(fault) => {
      console_core_logging::debug!("Cannot resolve font link '{}': {}", link.display(), fault);

      return Ok(None);
    }
  };

  followed_with_canonical(seen, &target, canonical)
}

fn followed_with_canonical(
  seen: &mut Seen,
  target: &std::fs::Metadata,
  canonical: PathBuf,
) -> Result<Option<(PathBuf, EntryKind)>, Never> {
  Ok(match Visit::from(seen.insert(canonical.clone())) {
    Visit::First => Some((canonical, EntryKind::from(target.file_type()))),
    Visit::Repeated => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn with_file_data<Value, Dependency: FileSystem>(
  path: &Path,
  use_data: impl FnOnce(&[u8]) -> Value,
) -> impl Effect<Option<Value>, Never, Dependency> {
  move |files: &mut Dependency| {
    let read = filesystem::read(path).run(files);

    Ok(match read {
      Ok(data) => Some(use_data(&data)),
      Err(fault) => {
        console_core_logging::warn!("Cannot read font '{}': {}", path.display(), fault);

        None
      }
    })
  }
}
