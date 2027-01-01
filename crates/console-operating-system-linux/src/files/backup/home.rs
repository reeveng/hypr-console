//! A versioned, length-framed stream. Names are relative Linux bytes. No
//! archive field can request links, devices, ownership, or a program launch.
use super::*;
use console_core_number_conversion::FromBytes;
use console_operating_system_unix::files::transactions::PathFailure;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Component;

const MAGIC: &[u8; 8] = b"COSHOME1";
const ROOTS: &[&str] = &[
  "Documents",
  "Notes",
  "Desktop",
  "Downloads",
  "Music",
  "Pictures",
  "Videos",
  ".config/console",
  ".local/share/console",
  ".local/state/console",
  ".local/share/Trash",
];
const MAX_ENTRIES: u32 = 1_000_000;
const MAX_NAME: usize = 4096;

fn skip_profile_link(parent: &Path, name: &OsStr, error: io::Error) -> io::Result<()> {
  match (PathFailure::from(&error), parent.as_os_str().as_bytes()) {
    (PathFailure::SymlinkLoop, b".local/state/console/software-store") => {}
    _ => return Err(error),
  }

  let bytes = name.as_bytes();
  let generation = bytes
    .strip_prefix(b"profile-")
    .and_then(|suffix| suffix.strip_suffix(b"-link"))
    .and_then(i64::from_bytes_dec);

  match (bytes, generation) {
    (b"profile", _) | (_, Some(_)) => Ok(()),
    (_, None) => Err(error),
  }
}

fn count_entry(count: &mut u32) -> io::Result<()> {
  *count = match count.checked_add(1) {
    Some(next @ 1..=MAX_ENTRIES) => next,
    Some(_) | None => return Err(io::Error::from(LIMIT)),
  };
  Ok(())
}

pub struct Environment {
  pub(super) home: Directory,
  pub(super) path: PathBuf,
}

pub(super) fn allowed(path: &Path, roots: &[&str]) -> io::Result<()> {
  let bytes = path.as_os_str().as_bytes();
  let normalized = bytes
    .split(|byte| *byte == b'/')
    .all(|part| !matches!(part, b"" | b"." | b"..") && !part.contains(&0));
  (normalized
    && bytes.len() <= MAX_NAME
    && path.components().count() <= 64
    && path
      .components()
      .all(|part| matches!(part, Component::Normal(_)))
    && roots.iter().any(|root| path.starts_with(root)))
  .then_some(())
  .ok_or_else(|| io::ErrorKind::PermissionDenied.into())
}

impl Environment {
  pub fn open(path: &Path) -> io::Result<Self> {
    let home = Directory::open(path)?;
    home.handle().try_lock()?;
    let path = LocalFiles::run(filesystem::canonicalize(path))?;
    Ok(Self { home, path })
  }

  pub fn backup(&self, path: &Path) -> io::Result<Receipt> {
    let (parent, name) = split(path)?;
    let directory = Directory::open(parent)?;
    let canonical = LocalFiles::run(filesystem::canonicalize(parent))?;
    if let Ok(relative) = canonical.strip_prefix(&self.path) {
      let target = relative.join(name);
      if ROOTS.iter().any(|root| target.starts_with(root)) {
        return Err(io::Error::other(
          "choose a destination outside the captured folders",
        ));
      }
    }
    self.capture(&directory, name, &|| Ok(()))
  }

  pub(super) fn capture(
    &self,
    directory: &Directory,
    name: &Path,
    authorize: &dyn Fn() -> io::Result<()>,
  ) -> io::Result<Receipt> {
    authorized_generation(directory, name, authorize, |output| {
      output.write_all(MAGIC)?;
      let count = self.walk(ROOTS, |path, file| encode(output, path, file))?;
      (count > 0).then_some(()).ok_or(io::ErrorKind::NotFound)?;
      output.write_all(&0_u16.to_le_bytes())
    })
  }

  pub(super) fn walk(
    &self,
    roots: &[&str],
    mut visit: impl FnMut(&Path, &mut File) -> io::Result<()>,
  ) -> io::Result<u32> {
    let mut count = 0;
    for root in roots {
      let path = Path::new(root);
      let file = match self.home.read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
        result => result?,
      };
      self.visit(path, file, &mut count, &mut visit)?;
    }
    Ok(count)
  }

  fn visit(
    &self,
    path: &Path,
    mut file: File,
    count: &mut u32,
    visit: &mut dyn FnMut(&Path, &mut File) -> io::Result<()>,
  ) -> io::Result<()> {
    allowed(path, ROOTS)?;
    count_entry(count)?;
    let before = run_shared(filesystem::file_metadata(), &file)?;
    visit(path, &mut file)?;

    if before.is_dir() {
      selection::entries(&file, |entry| {
        match entry.as_bytes() {
          b"." | b".." => return Ok(()),
          _ => {}
        }

        let name = selection::Name::checked(entry)?;
        let child = path.join(name);

        match self.home.read(&child) {
          Ok(opened) => self.visit(&child, opened, count, visit),
          Err(error) => {
            skip_profile_link(path, entry, error)?;
            count_entry(count)
          }
        }
      })?;
    }

    let current = self.home.read(path)?;
    let after = run_shared(filesystem::file_metadata(), &current)?;
    let stamp = |m: &std::fs::Metadata| (m.ino(), m.len(), m.ctime(), m.ctime_nsec());
    (stamp(&before) == stamp(&after))
      .then_some(())
      .ok_or_else(|| io::Error::other("source changed during capture"))
  }
}

fn encode(output: &mut dyn Write, path: &Path, file: &mut File) -> io::Result<()> {
  let name = path.as_os_str().as_bytes();
  let length = u16::try_from(name.len()).map_err(|_| LIMIT)?;
  output.write_all(&length.to_le_bytes())?;
  output.write_all(name)?;
  let metadata = run_shared(filesystem::file_metadata(), file)?;
  if metadata.is_dir() {
    return output.write_all(&u64::MAX.to_le_bytes());
  }
  let size = regular(file, MAX_BYTES)?;
  output.write_all(&size.to_le_bytes())?;
  exact(file, size, output)
}

struct Restore<'a> {
  source: Archive,
  destination: &'a Path,
}

impl Verification for Restore<'_> {
  type Error = io::Error;
  fn verify(&mut self) -> io::Result<Receipt> {
    self.source.verify()
  }
}

impl Restoration for Restore<'_> {
  fn install(&mut self, selection: Selection<'_>, expected: Receipt) -> io::Result<()> {
    let (base, target) = split(self.destination)?;
    let parent = match selection {
      Selection::FreshInstallation => Directory::open(base)?,
      Selection::File(_) => {
        let home = Directory::open(self.destination)?;
        home.handle().try_lock()?;
        home
      }
    };
    let stage = random_name()?;
    let tree = parent.mkdir(&stage)?;
    let result = self
      .extract(&tree, selection, expected)
      .and_then(|()| match selection {
        Selection::FreshInstallation => parent.place(&stage, &parent, target, Placement::Replace),
        Selection::File(bytes) => {
          let path = Path::new(OsStr::from_bytes(bytes));
          let (folder, leaf) = split(path)?;
          let source = tree.directory(folder)?;
          let destination = parent.ensure(folder)?;
          source.place(leaf, &destination, leaf, Placement::Vacant)
        }
      });
    if result.is_err() || matches!(selection, Selection::File(_)) {
      let pinned =
        console_operating_system_linux_files::transactions::descriptor_path(parent.handle())?;
      match LocalFiles::run(filesystem::remove_folder_tree(pinned.join(stage))) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        cleanup => cleanup?,
      }
    }
    result
  }
}

struct Reading<R> {
  input: R,
  digest: Sha256,
}

impl<R: Read> Read for Reading<R> {
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
    let count = self.input.read(bytes)?;
    let actual = bytes.get(..count).ok_or(INVALID)?;
    let Ok(()) = self.digest.update(actual);
    Ok(count)
  }
}

impl Restore<'_> {
  fn extract(
    &mut self,
    tree: &Directory,
    selection: Selection<'_>,
    expected: Receipt,
  ) -> io::Result<()> {
    self.source.0.rewind()?;
    let mut reader = Reading {
      input: (&mut self.source.0).take(expected.bytes),
      digest: Sha256::default(),
    };
    let mut magic = [0; 8];
    reader.read_exact(&mut magic)?;
    (magic == *MAGIC).then_some(()).ok_or(INVALID)?;
    let mut name = [0; MAX_NAME];
    let mut restored = 0_u32;
    for index in 0..=MAX_ENTRIES {
      let mut length = [0; 2];
      reader.read_exact(&mut length)?;
      let count = usize::from(u16::from_le_bytes(length));
      if count == 0 {
        let Ok(digest) = reader.digest.finalize();
        (reader.input.limit() == 0 && digest == expected.sha256)
          .then_some(())
          .ok_or(INVALID)?;
        return (restored > 0)
          .then_some(())
          .ok_or_else(|| io::ErrorKind::NotFound.into());
      }
      (index < MAX_ENTRIES).then_some(()).ok_or(LIMIT)?;
      let bytes = name.get_mut(..count).ok_or(INVALID)?;
      reader.read_exact(bytes)?;
      let path = Path::new(OsStr::from_bytes(bytes));
      allowed(path, ROOTS)?;
      let mut field = [0; 8];
      reader.read_exact(&mut field)?;
      let size = u64::from_le_bytes(field);
      match (selection, size) {
        (Selection::FreshInstallation, u64::MAX) => {
          tree.ensure(path)?;
        }
        (Selection::File(_), u64::MAX) => continue,
        (Selection::File(wanted), _) if wanted != bytes => {
          exact(&mut reader, size, &mut io::sink())?;
          continue;
        }
        _ => {
          (size <= reader.input.limit())
            .then_some(())
            .ok_or(INVALID)?;
          let (folder, leaf) = split(path)?;
          let directory = tree.ensure(folder)?;
          let mut file = directory.create(leaf)?;
          let mut measured = Measuring::new(&mut file);
          exact(&mut reader, size, &mut measured)?;
          let written = measured.finish();
          run_shared(filesystem::sync_file(), &file)?;
          let mut reopened = directory.read(leaf)?;
          let mut checked = Measuring::new(io::sink());
          exact(&mut reopened, size, &mut checked)?;
          (written == checked.finish()).then_some(()).ok_or(INVALID)?;
          run_shared(filesystem::sync_file(), directory.handle())?;
        }
      }
      restored += 1;
    }
    Err(LIMIT.into())
  }
}

pub fn recover(
  archive: &Path,
  destination: &Path,
  selection: Selection<'_>,
) -> io::Result<Receipt> {
  let source = Archive::open(archive)?;
  backup::restore(selection).run(&mut Restore {
    source,
    destination,
  })
}
