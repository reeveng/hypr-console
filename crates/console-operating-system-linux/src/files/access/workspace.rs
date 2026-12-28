//! A restricted command receives individual pinned file mounts. Mounting a
//! whole tree would also expose secrets added after the launcher scanned it.

use super::rules::{self, Decision, Permission, Rule};
use super::visible;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_effect::portable::Effect;
use console_core_file_names::privacy::Visibility;
use console_operating_system_linux_files::selection::{self, Name, Purpose, child, direct};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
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
  access: Workspace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Network {
  Offline,
  Online,
}

enum Workspace {
  Disposable(Network),
  Read,
  Edit,
}

#[doc = "An online grant belongs to the pinned executable. A disposable launch never includes a host folder."]
#[must_use = "network access requires an owner decision"]
pub fn disposable(application: &Path, network: Network) -> impl Effect<Admission, io::Error, ()> {
  move |_: &mut ()| {
    let executable = LocalFiles::run(filesystem::canonicalize(application))?;
    let program = direct(&executable, Purpose::Inspect)?;
    let app = executable_metadata(&program)?;
    let label = display(&executable)?;
    disposable_admission(program, &executable, network, label, app)
  }
}

fn disposable_admission(
  program: File,
  path: &Path,
  network: Network,
  application: String,
  app: Metadata,
) -> io::Result<Admission> {
  let launch = Launch::pinned(program, path, Workspace::Disposable(network))?;

  match network {
    Network::Offline => Ok(Admission::Approved(launch)),
    Network::Online => {
      let rule = Rule {
        application,
        folder: String::from("-"),
        identity: format!(
          "{}:{}:{}:{}",
          app.dev(),
          app.ino(),
          app.ctime(),
          app.ctime_nsec()
        ),
        permission: Permission::Network,
        decision: Decision::Ask,
        session: None,
      };
      admission(rule, |_no_folders| Ok(launch))
    }
  }
}

pub(super) fn display(path: &Path) -> io::Result<String> {
  let text = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
  path
    .is_absolute()
    .then_some(())
    .ok_or(io::ErrorKind::InvalidInput)?;
  text.chars().all(|c| {
    !matches!((c.is_control(), c), (true, _) | (_, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
  })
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
    match permission {
      Permission::Network => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
      Permission::Read | Permission::Edit => {}
    }

    folder_request(application, folder, permission)
  }
}

fn folder_request(
  application: &Path,
  folder: &Path,
  permission: Permission,
) -> io::Result<Admission> {
  let executable = LocalFiles::run(filesystem::canonicalize(application))?;
  let root = workspace(folder)?;
  let program = direct(&executable, Purpose::Inspect)?;
  let rule = identify(&executable, &program, folder, &root, permission)?;

  admission(rule, |excluded| {
    let access = Workspace::folder(permission)?;
    Launch::new(program, &executable, access, root, excluded)
  })
}

fn admission(
  rule: Rule,
  launch: impl FnOnce(Vec<PathBuf>) -> io::Result<Launch>,
) -> io::Result<Admission> {
  let (decision, excluded) = rules::check(rule)?;

  match decision {
    Decision::Deny => Ok(Admission::Denied),
    Decision::Ask => Ok(Admission::Review),
    Decision::Once | Decision::Session | Decision::Allow => {
      launch(excluded).map(Admission::Approved)
    }
  }
}

fn workspace(folder: &Path) -> io::Result<File> {
  visible(folder)?;
  let policy = rules::directory()?;
  matches!(
    (folder == Path::new("/"), folder.starts_with(&policy)),
    (false, false)
  )
  .then_some(())
  .ok_or(io::ErrorKind::PermissionDenied)?;
  direct(folder, Purpose::List)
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
  matches!((app.is_file(), app.mode() & 0o111), (true, 1..))
    .then_some(app)
    .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
}

struct Scan {
  pending: Vec<(PathBuf, File)>,
  policy: Metadata,
  excluded: Vec<PathBuf>,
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

  fn entries(&mut self, launch: &mut Launch, path: &Path, directory: &File) -> io::Result<()> {
    let entries = selection::entries(directory)?;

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
    match (metadata.is_dir(), metadata.is_file(), metadata.nlink()) {
      (true, _, _) => self.descend(launch, metadata, next, file)?,
      (false, true, 1) => launch.files.push((next, file)),
      (false, _, _) => {}
    }

    launch.capacity()
  }

  fn descend(
    &mut self,
    launch: &mut Launch,
    metadata: &Metadata,
    next: PathBuf,
    file: File,
  ) -> io::Result<()> {
    let policy = (metadata.dev(), metadata.ino()) == (self.policy.dev(), self.policy.ino());
    let generated = matches!(
      next.file_name().map(OsStr::as_bytes),
      Some(b"target" | b"_build" | b"node_modules")
    );

    match (policy, generated) {
      (true, _) | (_, true) => Ok(()),
      (false, false) => {
        let opened = selection::reopen_directory(&file)?;
        launch.folders.push(next.clone());
        self.pending.push((next, opened));
        Ok(())
      }
    }
  }
}

impl Workspace {
  fn folder(permission: Permission) -> io::Result<Self> {
    match permission {
      Permission::Read => Ok(Self::Read),
      Permission::Edit => Ok(Self::Edit),
      Permission::Network => Err(io::Error::from(io::ErrorKind::InvalidInput)),
    }
  }

  fn display_socket(&self, socket: &Path) -> io::Result<File> {
    use std::os::unix::fs::FileTypeExt;
    matches!((self, socket.is_absolute()), (Self::Disposable(_), true))
      .then_some(())
      .ok_or(io::ErrorKind::PermissionDenied)?;
    let display = direct(socket, Purpose::Inspect)?;
    let metadata = filesystem::file_metadata().run(&mut &display)?;
    metadata
      .file_type()
      .is_socket()
      .then_some(display)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
  }
}

impl Launch {
  #[doc = "Keep the returned socket pinned through exec. Expose only this socket from the session runtime directory."]
  pub fn window(&self, command: &mut Command, socket: &Path) -> io::Result<File> {
    let display = self.access.display_socket(socket)?;
    command.args([
      "--perms",
      "0700",
      "--dir",
      "/run/app",
      "--setenv",
      "XDG_RUNTIME_DIR",
      "/run/app",
      "--setenv",
      "WAYLAND_DISPLAY",
      "wayland-0",
      "--setenv",
      "GDK_BACKEND",
      "wayland",
      "--setenv",
      "QT_QPA_PLATFORM",
      "wayland",
      "--ro-bind-try",
      "/etc/fonts",
      "/etc/fonts",
    ]);
    pass(
      command,
      "--ro-bind-fd",
      &display,
      Path::new("/run/app/wayland-0"),
    )?;
    Ok(display)
  }

  fn capacity(&self) -> io::Result<()> {
    (self.files.len().max(self.folders.len()) < 32000)
      .then_some(())
      .ok_or_else(|| io::Error::from(io::ErrorKind::QuotaExceeded))
  }

  fn pinned(program: File, path: &Path, access: Workspace) -> io::Result<Self> {
    let leaf = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let name = Name::checked(leaf)?;
    Ok(Self {
      program,
      executable: Path::new("/app").join(name),
      files: Vec::new(),
      folders: Vec::new(),
      access,
    })
  }

  fn new(
    program: File,
    path: &Path,
    access: Workspace,
    root: File,
    excluded: Vec<PathBuf>,
  ) -> io::Result<Self> {
    let mut launch = Self::pinned(program, path, access)?;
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

    self.mount_workspace(command)?;
    pass(command, "--ro-bind-fd", &self.program, &self.executable)?;
    command.arg("--").arg(&self.executable);
    Ok(())
  }

  fn mount_workspace(&self, command: &mut Command) -> io::Result<()> {
    match self.access {
      Workspace::Disposable(Network::Offline) => Ok(()),
      Workspace::Disposable(Network::Online) => {
        command.arg("--share-net");

        for path in [
          "/etc/resolv.conf",
          "/etc/nsswitch.conf",
          "/etc/hosts",
          "/etc/ssl/certs",
          "/etc/ca-certificates",
          "/etc/pki/tls/certs",
        ] {
          command.args(["--ro-bind-try", path, path]);
        }

        Ok(())
      }
      Workspace::Read => self.mount_files(command, "--ro-bind-fd"),
      Workspace::Edit => self.mount_files(command, "--bind-fd"),
    }
  }

  fn mount_files(&self, command: &mut Command, bind: &str) -> io::Result<()> {
    for (path, file) in &self.files {
      pass(command, bind, file, path)?;
    }

    command.args(["--remount-ro", "/work"]);
    Ok(())
  }
}

fn pass(command: &mut Command, bind: &str, file: &File, path: &Path) -> io::Result<()> {
  let descriptor = selection::inherit(file)?;
  command.arg(bind).arg(descriptor).arg(path);
  Ok(())
}
