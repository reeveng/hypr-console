//! Open the object selected by the owner without following a link in any
//! component. The returned descriptor stays bound to that object.

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_effect::portable::Effect;
use console_core_file_names::privacy::Visibility;
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

mod rules;
mod workspace;
pub use rules::{Decision, Permission, Rule, change, list, revoke_all};
pub use workspace::{Admission, Launch, request};

const DIRECT: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);

fn visible(path: &Path) -> io::Result<()> {
  let Ok(visibility) = Visibility::of(path.as_os_str().as_encoded_bytes());
  let special = ["/proc", "/sys", "/dev", "/run"]
    .iter()
    .any(|root| path.starts_with(root));

  (path.is_absolute() && visibility == Visibility::Visible && !special)
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "this Linux adapter needs openat2 to refuse links in every path component in one lookup"
  )
)]
fn direct(path: &Path, flags: OFlags) -> io::Result<File> {
  let opened = openat2(CWD, path, flags | OFlags::CLOEXEC, Mode::empty(), DIRECT)?;
  Ok(File::from(opened))
}

#[must_use = "open only when the owner completes the selection"]
pub fn selected(path: &Path) -> impl Effect<File, io::Error, ()> {
  move |_: &mut ()| {
    visible(path)?;
    let file = direct(path, OFlags::RDONLY | OFlags::NONBLOCK)?;
    let metadata = filesystem::file_metadata().run(&mut &file)?;

    (metadata.is_file() && metadata.nlink() == 1)
      .then_some(file)
      .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
  }
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "the destination is a unique private staging file, published only after the copy completes"
  )
)]
fn new_selection(destination: &Path) -> io::Result<File> {
  use std::os::unix::fs::OpenOptionsExt;
  let mut options = File::options();
  options.write(true).create_new(true).mode(0o600);
  LocalFiles::run(filesystem::open(destination, &options))
}

#[cfg_attr(
  dylint_lib = "explicit088_no_arriving_length",
  expect(
    explicit088_no_arriving_length,
    reason = "the bound is measured on the pinned regular file, and streaming uses a fixed buffer"
  )
)]
#[must_use = "copy only a checked descriptor into a new private destination"]
pub fn copy_selection<'a>(
  path: &'a Path,
  destination: &'a Path,
) -> impl Effect<(), io::Error, ()> + 'a {
  move |services: &mut ()| {
    let source = selected(path).run(services)?;
    let metadata = filesystem::file_metadata().run(&mut &source)?;
    let mut output = new_selection(destination)?;
    let length = metadata.len();
    let copied = io::copy(&mut source.take(length), &mut output)?;

    (copied == length)
      .then_some(())
      .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_temporary_directories::{LocalTemporaryDirectories, private};
  use filesystem::TemporaryPath;

  pub(super) fn fixture() -> io::Result<TemporaryPath> {
    let path =
      LocalTemporaryDirectories::run(private("folder-permissions")).map_err(io::Error::other)?;
    let Ok(fixture) = TemporaryPath::directory(path, |_, _| {});
    Ok(fixture)
  }

  pub(super) fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    LocalFiles::run(console_core_atomic_writes::whole(path, content)).map_err(io::Error::other)
  }

  fn private_files(root: &Path) -> io::Result<()> {
    let secret = root.join(".env.local");
    write(&secret, b"secret")?;
    LocalFiles::run(filesystem::create_directory(root.join(".config")))?;
    write(&root.join(".config/token"), b"secret")?;
    LocalFiles::run(filesystem::symbolic_link(&secret, root.join("alias")))?;
    LocalFiles::run(filesystem::symbolic_link(
      root.join(".config"),
      root.join("config"),
    ))?;
    LocalFiles::run(filesystem::hard_link(&secret, root.join("backup")))
  }

  #[test]
  fn selections_never_follow_links_or_include_hidden_ancestors() -> io::Result<()> {
    let root = fixture()?;
    private_files(&root)?;

    for path in [
      root.join(".env.local"),
      root.join("alias"),
      root.join("backup"),
      root.join(".config/token"),
      root.join("config/token"),
    ] {
      let failure = match selected(&path).run(&mut ()) {
        Ok(_) => return Err(io::Error::other("private file was visible")),
        Err(fault) => fault,
      };
      let Ok(()) = check_denial(failure);
    }

    root.remove()
  }

  fn check_denial(failure: io::Error) -> Result<(), console_core_never::Never> {
    assert!(
      failure.kind() == io::ErrorKind::PermissionDenied
        || failure.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
    );
    Ok(())
  }

  #[test]
  fn the_renderer_receives_an_independent_copy() -> io::Result<()> {
    let root = fixture()?;
    let plain = root.join("report.txt");
    let output = root.join("selected");
    write(&plain, b"report")?;
    copy_selection(&plain, &output).run(&mut ())?;
    write(&plain, b"later")?;
    let bytes = LocalFiles::run(filesystem::read(&output))?;
    assert_eq!(bytes, b"report");
    root.remove()
  }
}
