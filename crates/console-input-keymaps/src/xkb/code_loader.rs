use crate::xkb::code::Code;
use crate::xkb::interner::Interned;
use crate::xkb::interner::Interner;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_never::Never;
use console_core_number_conversion::index;
use hashbrown::HashMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::slice;

pub(crate) struct CodeLoader {
  include_paths: Vec<PathBuf>,
  cache: HashMap<Key, Vec<Option<CodeFromPath>>>,
  partial_path: Vec<u8>,
  full_path: PathBuf,
}

#[derive(Clone)]
struct CodeFromPath {
  path: PathBuf,
  code: Code,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
struct Key {
  ty: CodeType,
  path: Interned,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum CodeType {
  Keycodes,
  Types,
  Compat,
  Symbols,
  Geometry,
  Keymap,
  Rules,
}

#[derive(Debug)]
pub(crate) struct CodeLoaderError {
  path: String,
  err: io::Error,
}

impl std::fmt::Display for CodeLoaderError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "could not read file {}", self.path)
  }
}

impl std::error::Error for CodeLoaderError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    Some(&self.err)
  }
}

type Loaded = Result<(PathBuf, Code), CodeLoaderError>;

enum Cached {
  Found(CodeFromPath),
  Absent,
  Unread,
}

fn push_later_sub_dir(ty: CodeType, directory: &mut PathBuf) -> Result<(), Never> {
  match ty {
    CodeType::Geometry => directory.push("geometry"),
    CodeType::Keymap => directory.push("keymap"),
    CodeType::Rules => directory.push("rules"),
    CodeType::Keycodes | CodeType::Types | CodeType::Compat | CodeType::Symbols => {}
  }

  Ok(())
}

impl CodeType {
  fn push_sub_dir(self, directory: &mut PathBuf) -> Result<(), Never> {
    match self {
      CodeType::Keycodes => directory.push("keycodes"),
      CodeType::Types => directory.push("types"),
      CodeType::Compat => directory.push("compat"),
      CodeType::Symbols => directory.push("symbols"),
      CodeType::Geometry | CodeType::Keymap | CodeType::Rules => {
        let Ok(()) = push_later_sub_dir(self, directory);
      }
    }

    Ok(())
  }
}

impl CodeLoader {
  pub(crate) fn new(include_paths: &[PathBuf]) -> Result<Self, Never> {
    Ok(Self {
      include_paths: include_paths.to_vec(),
      cache: Default::default(),
      partial_path: vec![],
      full_path: Default::default(),
    })
  }

  pub(crate) fn load<'request>(
    &'request mut self,
    interner: &Interner,
    ty: CodeType,
    path: Interned,
    files: &'request mut dyn FileSystem,
  ) -> Result<CodeIter<'request>, Never> {
    let key = Key { ty, path };
    let entry = self.cache.entry(key).or_default();
    let Ok(name) = interner.get(path);
    self.partial_path.clear();
    self.partial_path.extend_from_slice(name);
    let wanted = Path::new(OsStr::from_bytes(&self.partial_path));

    let walk = match PathOrigin::from(wanted.is_absolute()) {
      PathOrigin::Absolute => CodeIterTy::Absolute { path: Some(wanted) },
      PathOrigin::Relative => {
        let Ok(relative) = RelativeName::new(wanted);

        match relative {
          Some(relative_name) => CodeIterTy::Relative {
            directories: self.include_paths.iter(),
            search: Relative {
              at: 0,
              path: relative_name,
              ty,
              full_path: &mut self.full_path,
            },
          },
          None => CodeIterTy::Rejected { path: Some(wanted) },
        }
      }
    };

    Ok(CodeIter {
      entry,
      ty: walk,
      files,
    })
  }
}

pub(crate) struct CodeIter<'a> {
  entry: &'a mut Vec<Option<CodeFromPath>>,
  ty: CodeIterTy<'a>,
  files: &'a mut dyn FileSystem,
}

enum CodeIterTy<'a> {
  Absolute {
    path: Option<&'a Path>,
  },
  Relative {
    directories: slice::Iter<'a, PathBuf>,
    search: Relative<'a>,
  },
  Rejected {
    path: Option<&'a Path>,
  },
}

struct Relative<'a> {
  at: u32,
  path: RelativeName<'a>,
  ty: CodeType,
  full_path: &'a mut PathBuf,
}

struct RelativeName<'a>(&'a Path);

impl<'a> RelativeName<'a> {
  #[must_use]
  fn new(path: &'a Path) -> Result<Option<Self>, Never> {
    let mut components = path.components();

    Ok(match components.next() {
      None => None,
      Some(first) => std::iter::once(first)
        .chain(components)
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        .then_some(Self(path)),
    })
  }
}

impl AsRef<Path> for RelativeName<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

impl Iterator for CodeIter<'_> {
  type Item = Loaded;

  fn next(&mut self) -> Option<Self::Item> {
    match &mut self.ty {
      CodeIterTy::Absolute { path } => {
        let wanted = path.take()?;
        let Ok(outcome) = next_absolute(self.entry, wanted, self.files);
        outcome
      }
      CodeIterTy::Relative {
        directories,
        search,
      } => {
        let Ok(found) = search.next_in(directories, self.entry, self.files);
        found
      }
      CodeIterTy::Rejected { path } => {
        let wanted = path.take()?;
        Some(rejected_include(wanted))
      }
    }
  }
}

fn next_absolute(
  entry: &mut Vec<Option<CodeFromPath>>,
  wanted: &Path,
  files: &mut dyn FileSystem,
) -> Result<Option<Loaded>, Never> {
  let Ok(remembered) = cached(entry, 0);

  Ok(match remembered {
    Cached::Found(code) => Some(Ok((code.path, code.code))),
    Cached::Absent => None,
    Cached::Unread => {
      let Ok(outcome) = read(entry, wanted, files);
      outcome
    }
  })
}

fn rejected_include(wanted: &Path) -> Loaded {
  Err(CodeLoaderError {
    path: wanted.display().to_string(),
    err: io::Error::new(
      io::ErrorKind::InvalidInput,
      "relative include must stay inside its search directory",
    ),
  })
}

impl Relative<'_> {
  fn next_in(
    &mut self,
    directories: &mut slice::Iter<'_, PathBuf>,
    entry: &mut Vec<Option<CodeFromPath>>,
    files: &mut dyn FileSystem,
  ) -> Result<Option<Loaded>, Never> {
    for directory in directories {
      let Ok(found) = self.step_directory(directory, entry, files);

      match found {
        Some(loaded) => return Ok(Some(loaded)),
        None => {}
      }
    }

    Ok(None)
  }

  fn step_directory(
    &mut self,
    directory: &PathBuf,
    entry: &mut Vec<Option<CodeFromPath>>,
    files: &mut dyn FileSystem,
  ) -> Result<Option<Loaded>, Never> {
    let Ok(remembered) = cached(entry, self.at);
    self.at = self.at.within_limits_add(1);

    Ok(match remembered {
      Cached::Found(code) => Some(Ok((code.path, code.code))),
      Cached::Absent => None,
      Cached::Unread => {
        let Ok(found) = self.read_unread(directory, entry, files);
        found
      }
    })
  }

  fn read_unread(
    &mut self,
    directory: &PathBuf,
    entry: &mut Vec<Option<CodeFromPath>>,
    files: &mut dyn FileSystem,
  ) -> Result<Option<Loaded>, Never> {
    self.full_path.clone_from(directory);
    let Ok(()) = self.ty.push_sub_dir(self.full_path);
    self.full_path.push(&self.path);
    read(entry, self.full_path.as_path(), files)
  }
}

fn cached(entry: &[Option<CodeFromPath>], position: u32) -> Result<Cached, Never> {
  let Ok(at) = index(position);

  Ok(match entry.get(at) {
    Some(Some(code)) => Cached::Found(code.clone()),
    Some(None) => Cached::Absent,
    None => Cached::Unread,
  })
}

fn read(
  entry: &mut Vec<Option<CodeFromPath>>,
  path: &Path,
  files: &mut dyn FileSystem,
) -> Result<Option<Loaded>, Never> {
  let bytes = match files.read(path) {
    Ok(read_bytes) => read_bytes,
    Err(err) => match err.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {
        entry.push(None);
        return Ok(None);
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Ok(Some(Err(CodeLoaderError {
          path: path.display().to_string(),
          err,
        })));
      }
    },
  };
  let Ok(code) = Code::owning(bytes);
  let res = CodeFromPath {
    path: path.to_path_buf(),
    code,
  };
  entry.push(Some(res.clone()));
  Ok(Some(Ok((res.path, res.code))))
}

enum PathOrigin {
  Absolute,
  Relative,
}

impl ::core::convert::From<bool> for PathOrigin {
  fn from(absolute: bool) -> Self {
    match absolute {
      true => Self::Absolute,
      false => Self::Relative,
    }
  }
}
