//! A restricted command receives individual pinned file mounts. Mounting a
//! whole tree would also expose secrets added after the launcher scanned it.

use super::rules::{self, Decision, Permission, Rule};
use super::{DIRECT, direct, visible};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_effect::portable::Effect;
use console_core_file_names::privacy::Visibility;
use rustix::fs::{Dir, Mode, OFlags, ResolveFlags, openat2};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub enum Admission {
  Review,
  Denied,
  Approved(Launch),
}

pub struct Launch {
  program: File,
  executable: PathBuf,
  files: Vec<(PathBuf, File)>,
  folders: Vec<PathBuf>,
  permission: Permission,
}

pub(super) fn display(path: &Path) -> io::Result<String> {
  let text = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
  (path.is_absolute()
    && text.chars().all(|c| {
      !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }))
  .then(|| text.to_owned())
  .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

#[must_use = "a launch requires an owner decision"]
pub fn request<'a>(
  application: &'a Path,
  folder: &'a Path,
  permission: Permission,
) -> impl Effect<Admission, io::Error, ()> + 'a {
  move |_: &mut ()| {
    let executable = LocalFiles::run(filesystem::canonicalize(application))?;
    let root = workspace(folder)?;
    let program = direct(&executable, OFlags::PATH)?;
    let rule = identify(&executable, &program, folder, &root, permission)?;

    admission(rule, program, &executable, root)
  }
}

fn admission(rule: Rule, program: File, executable: &Path, root: File) -> io::Result<Admission> {
  let permission = rule.permission;
  let (decision, excluded) = rules::check(rule)?;

  match decision {
    Decision::Deny => Ok(Admission::Denied),
    Decision::Ask => Ok(Admission::Review),
    Decision::Once | Decision::Session | Decision::Allow => {
      Launch::new(program, executable, permission, root, excluded).map(Admission::Approved)
    }
  }
}

fn workspace(folder: &Path) -> io::Result<File> {
  visible(folder)?;
  let policy = rules::directory()?;
  (folder != Path::new("/") && !folder.starts_with(&policy))
    .then_some(())
    .ok_or(io::ErrorKind::PermissionDenied)?;
  direct(folder, OFlags::RDONLY | OFlags::DIRECTORY)
}

fn identify(
  path: &Path,
  program: &File,
  directory: &Path,
  mut root: &File,
  permission: Permission,
) -> io::Result<Rule> {
  let app = executable_metadata(program)?;
  let target = filesystem::file_metadata().run(&mut root)?;
  let application = display(path)?;
  let normalized: PathBuf = directory.components().collect();
  let folder = display(&normalized)?;
  let identity = format!(
    "{}:{}:{}:{}:{}:{}",
    app.dev(),
    app.ino(),
    app.ctime(),
    app.ctime_nsec(),
    target.dev(),
    target.ino()
  );
  Ok(Rule {
    application,
    folder,
    identity,
    permission,
    decision: Decision::Ask,
    session: None,
  })
}

fn executable_metadata(mut program: &File) -> io::Result<Metadata> {
  let app = filesystem::file_metadata().run(&mut program)?;
  (app.is_file() && app.mode() & 0o111 != 0)
    .then_some(app)
    .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
}

struct Name<'a>(&'a OsStr);

impl<'a> Name<'a> {
  fn checked(name: &'a OsStr) -> io::Result<Self> {
    (Path::new(name).file_name() == Some(name))
      .then_some(Self(name))
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
  }
}

impl AsRef<Path> for Name<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

struct Scan {
  pending: Vec<(PathBuf, File)>,
  policy: Metadata,
  excluded: Vec<PathBuf>,
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "openat2 pins a child relative to the scanned directory without following links or crossing mounts"
  )
)]
fn child(directory: &File, name: &Name<'_>) -> io::Result<Option<File>> {
  let flags = DIRECT | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV;

  match openat2(
    directory,
    name.as_ref(),
    OFlags::PATH | OFlags::CLOEXEC,
    Mode::empty(),
    flags,
  ) {
    Ok(fd) => Ok(Some(File::from(fd))),
    Err(rustix::io::Errno::LOOP | rustix::io::Errno::XDEV | rustix::io::Errno::NOENT) => Ok(None),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

impl Scan {
  fn collect(&mut self, launch: &mut Launch) -> io::Result<()> {
    for _ in 0..=32000 {
      match self.pending.pop() {
        Some((path, directory)) => self.entries(launch, &path, &directory)?,
        None => return Ok(()),
      }
    }

    Err(io::Error::from(io::ErrorKind::QuotaExceeded))
  }

  #[cfg_attr(
    dylint_lib = "explicit108_owned_host_operations",
    expect(
      explicit108_owned_host_operations,
      reason = "enumerate the pinned directory descriptor, never a path which can change during scanning"
    )
  )]
  fn entries(&mut self, launch: &mut Launch, path: &Path, directory: &File) -> io::Result<()> {
    let entries = Dir::read_from(directory)?;

    for result in entries {
      let entry = result?;
      self.entry(launch, path, directory, entry.file_name().to_bytes())?;
    }

    Ok(())
  }

  fn entry(
    &mut self,
    launch: &mut Launch,
    path: &Path,
    directory: &File,
    bytes: &[u8],
  ) -> io::Result<()> {
    let Ok(visibility) = Visibility::of(bytes);

    match visibility {
      Visibility::Hidden => Ok(()),
      Visibility::Visible => self.visible_entry(launch, path, directory, bytes),
    }
  }

  fn visible_entry(
    &mut self,
    launch: &mut Launch,
    path: &Path,
    directory: &File,
    bytes: &[u8],
  ) -> io::Result<()> {
    let name = Name::checked(OsStr::from_bytes(bytes))?;
    let next = path.join(&name);
    let visibility = self.access(&next)?;

    match visibility {
      Visibility::Hidden => Ok(()),
      Visibility::Visible => self.include(launch, directory, name, next),
    }
  }

  fn access(&self, path: &Path) -> io::Result<Visibility> {
    let relative = path.strip_prefix("/work").map_err(io::Error::other)?;
    Ok(
      self
        .excluded
        .iter()
        .find(|denied| relative == *denied)
        .map_or(Visibility::Visible, |_| Visibility::Hidden),
    )
  }

  fn include(
    &mut self,
    launch: &mut Launch,
    directory: &File,
    name: Name<'_>,
    next: PathBuf,
  ) -> io::Result<()> {
    let opened = child(directory, &name)?;

    let file = match opened {
      Some(file) => file,
      None => return Ok(()),
    };
    let metadata = filesystem::file_metadata().run(&mut &file)?;
    self.mount(launch, next, file, &metadata)
  }

  fn mount(
    &mut self,
    launch: &mut Launch,
    next: PathBuf,
    file: File,
    metadata: &Metadata,
  ) -> io::Result<()> {
    match (
      metadata.is_dir(),
      metadata.is_file() && metadata.nlink() == 1,
    ) {
      (true, _) => self.descend(launch, metadata, next, file)?,
      (false, true) => launch.files.push((next, file)),
      (false, false) => {}
    }

    launch.capacity()
  }

  #[cfg_attr(
    dylint_lib = "explicit108_owned_host_operations",
    expect(
      explicit108_owned_host_operations,
      reason = "reopen the O_PATH directory for enumeration using its pinned descriptor"
    )
  )]
  fn descend(
    &mut self,
    launch: &mut Launch,
    metadata: &Metadata,
    next: PathBuf,
    file: File,
  ) -> io::Result<()> {
    let policy = metadata.dev() == self.policy.dev() && metadata.ino() == self.policy.ino();
    let generated = matches!(
      next.file_name().map(OsStr::as_bytes),
      Some(b"target" | b"_build" | b"node_modules")
    );

    match (policy, generated) {
      (true, _) | (_, true) => Ok(()),
      (false, false) => {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let opened = openat2(&file, ".", flags, Mode::empty(), DIRECT)?;
        launch.folders.push(next.clone());
        self.pending.push((next, File::from(opened)));
        Ok(())
      }
    }
  }
}

impl Launch {
  fn capacity(&self) -> io::Result<()> {
    (self.files.len() < 32000 && self.folders.len() < 32000)
      .then_some(())
      .ok_or_else(|| io::Error::from(io::ErrorKind::QuotaExceeded))
  }

  fn new(
    program: File,
    path: &Path,
    permission: Permission,
    root: File,
    excluded: Vec<PathBuf>,
  ) -> io::Result<Self> {
    let leaf = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let name = Name::checked(leaf)?;
    let mut launch = Self {
      program,
      executable: Path::new("/app").join(name),
      files: Vec::new(),
      folders: Vec::new(),
      permission,
    };
    let policy = rules::directory()?;
    let metadata = LocalFiles::run(filesystem::metadata(policy))?;
    let mut scan = Scan {
      excluded,
      policy: metadata,
      pending: vec![(PathBuf::from("/work"), root)],
    };
    scan.collect(&mut launch)?;
    Ok(launch)
  }

  #[doc = "Only the single-threaded launcher may prepare inheritable descriptors immediately before exec. Keep this value alive until exec."]
  pub fn prepare(&self, command: &mut Command) -> io::Result<()> {
    command.args(["--tmpfs", "/work", "--chdir", "/work"]);

    for directory in &self.folders {
      command.arg("--dir").arg(directory);
    }

    self.mount_files(command)?;
    command.args(["--remount-ro", "/work"]);
    pass(command, "--ro-bind-fd", &self.program, &self.executable)?;
    command.arg("--").arg(&self.executable);
    Ok(())
  }

  fn mount_files(&self, command: &mut Command) -> io::Result<()> {
    let bind = match self.permission {
      Permission::Read => "--ro-bind-fd",
      Permission::Edit => "--bind-fd",
    };

    for (path, file) in &self.files {
      pass(command, bind, file, path)?;
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit090_no_raw_descriptor",
  expect(
    explicit090_no_raw_descriptor,
    reason = "Bubblewrap reads a descriptor number as an argument and Launch owns the pinned file until exec"
  )
)]
fn pass(command: &mut Command, bind: &str, file: &File, path: &Path) -> io::Result<()> {
  rustix::io::fcntl_setfd(file, rustix::io::FdFlags::empty())?;
  command
    .arg(bind)
    .arg(file.as_raw_fd().to_string())
    .arg(path);
  Ok(())
}
