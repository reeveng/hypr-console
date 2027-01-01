use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_program_lifetime::{Effect, capture_output};
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;

const PUBLISHER: &str = env!("CARGO_BIN_EXE_console-just-recipes");

fn prepare(fixture: &Fixture) -> Result<(String, String), Box<dyn Error>> {
  let source = &fixture.source;
  write(source.join("snapshot"), "first committed snapshot\n")?;
  let earlier = commit(source)?;
  write(source.join("snapshot"), "latest committed snapshot\n")?;
  let latest = commit(source)?;
  dirty_worktrees(fixture)?;
  Ok((earlier, latest))
}

fn dirty_worktrees(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
  write(fixture.source.join("snapshot"), "uncommitted content\n")?;
  write(fixture.source.join("untracked"), "untracked content\n")?;
  write(
    fixture.checkout.join("dirty"),
    "local public checkout content\n",
  )
}

#[cfg(test)]
mod snapshots {
  use super::*;

  fn check_snapshot(
    remote: &Path,
    (reference, revision, expected): (&str, &str, &str),
  ) -> Result<String, Box<dyn Error>> {
    let head = git(remote, &["rev-parse", "main"])?;
    let tag = git(remote, &["rev-parse", reference])?;
    let content = git(remote, &["show", "main:snapshot"])?;
    let message = git(remote, &["log", "-1", "--format=%B", "main"])?;
    assert_eq!(tag, head);
    assert_eq!(content, expected);
    assert!(message.contains(revision));
    Ok(head)
  }

  fn check_worktrees(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
    let author = git(&fixture.remote, &["log", "-1", "--format=%ae", "main"])?;
    let tree = git(&fixture.remote, &["ls-tree", "--name-only", "main"])?;
    let private = LocalFiles::run(filesystem::read_text(fixture.source.join("snapshot")))?;
    let public = LocalFiles::run(filesystem::read_text(fixture.checkout.join("dirty")))?;
    assert_eq!(author, "console-public@example.invalid");
    assert!(!tree.contains("untracked"));
    assert_eq!(private, "uncommitted content\n");
    assert_eq!(public, "local public checkout content\n");
    Ok(())
  }

  fn tag_commits(fixture: &Fixture, (first, second): (&str, &str)) -> Result<(), Box<dyn Error>> {
    fixture.success(&["release-tag", "0.1.3", first, "--no-latest"])?;
    let remote = &fixture.remote;
    let earlier = git(remote, &["rev-parse", "console-v0.1.3^{commit}"])?;
    assert_eq!(earlier, first);
    let annotation = git(remote, &["cat-file", "tag", "console-v0.1.3"])?;
    assert!(annotation.contains("Console-Latest: false"));
    fixture.success(&["release-tag", "0.1.4"])?;
    let latest = git(remote, &["rev-parse", "console-v0.1.4^{commit}"])?;
    assert_eq!(latest, second);
    Ok(())
  }

  fn check_duplicate(
    fixture: &Fixture,
    (first, second): (&str, &str),
  ) -> Result<(), Box<dyn Error>> {
    let duplicate = fixture.release(&["publish", "0.1.1"])?;
    assert!(!duplicate.status.success());
    let main = git(&fixture.remote, &["rev-parse", "main"])?;
    let original = git(&fixture.remote, &["rev-parse", "console-v0.1.1^{commit}"])?;
    assert_eq!(main, second);
    assert_eq!(original, first);
    Ok(())
  }

  fn release_both(fixture: &Fixture) -> Result<(String, String), Box<dyn Error>> {
    let (earlier, latest) = prepare(fixture)?;
    fixture.success(&["publish", "0.1.1", &earlier])?;
    let first = check_snapshot(
      &fixture.remote,
      (
        "console-v0.1.1^{commit}",
        &earlier,
        "first committed snapshot",
      ),
    )?;
    fixture.success(&["publish", "console-v0.1.2"])?;
    let second = check_snapshot(
      &fixture.remote,
      (
        "console-v0.1.2^{commit}",
        &latest,
        "latest committed snapshot",
      ),
    )?;

    Ok((first, second))
  }

  #[test]
  fn publishes_committed_snapshots_and_tags_public_commits() -> Result<(), Box<dyn Error>> {
    let fixture = Fixture::new()?;

    let (first, second) = release_both(&fixture)?;
    check_worktrees(&fixture)?;
    tag_commits(&fixture, (&first, &second))?;
    check_duplicate(&fixture, (&first, &second))
  }
}

#[test]
fn a_failed_privacy_check_leaves_public_refs_untouched() -> Result<(), Box<dyn Error>> {
  let fixture = Fixture::new()?;
  let main = git(&fixture.remote, &["rev-parse", "main"])?;

  fn add_private_data(source: &Path) -> Result<(), Box<dyn Error>> {
    write(source.join("private"), "console-private@example.invalid\n")?;
    let _private = commit(source)?;
    Ok(())
  }

  fn verify_rejection(fixture: &Fixture, main: &str) -> Result<(), Box<dyn Error>> {
    let release = fixture.release(&["publish", "0.1.1"])?;
    let diagnostics = String::from_utf8(release.stderr)?;
    assert!(!release.status.success());
    assert!(diagnostics.contains("private contains the configured Git email"));
    let unchanged = git(&fixture.remote, &["rev-parse", "main"])?;
    let tags = git(&fixture.remote, &["tag", "--list"])?;
    assert_eq!(unchanged, main);
    assert_eq!(tags, "");
    Ok(())
  }

  add_private_data(&fixture.source)?;
  verify_rejection(&fixture, &main)
}

fn write(path: PathBuf, contents: &str) -> Result<(), Box<dyn Error>> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &path,
    contents.as_bytes(),
  ))?;
  Ok(())
}

struct Fixture {
  directory: filesystem::TemporaryPath,
  source: PathBuf,
  checkout: PathBuf,
  remote: PathBuf,
}

impl Fixture {
  fn new() -> Result<Self, Box<dyn Error>> {
    let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("publish-release-test"),
    )?;
    let Ok(scratch) = filesystem::TemporaryPath::directory(directory, |path, fault| {
      eprintln!("{}: {fault}", path.display())
    });
    let fixture = Self {
      source: scratch.join("private"),
      checkout: scratch.join("public checkout"),
      remote: scratch.join("remote"),
      directory: scratch,
    };
    fixture.prepare_source()?;
    fixture.prepare_remote()?;
    fixture.prepare_checkout()?;
    Ok(fixture)
  }

  fn prepare_source(&self) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(filesystem::create_folders(
      self.source.join(".github/workflows"),
    ))?;
    self.source_identity()?;
    write(self.source.join("desktop.conf"), "[desktop]\n")?;
    write(
      self.source.join(".github/workflows/console-release.yml"),
      "name: Fixture\n",
    )
  }

  fn source_identity(&self) -> Result<(), Box<dyn Error>> {
    git(&self.source, &["init", "--quiet", "--initial-branch=main"])?;
    git(&self.source, &["config", "user.name", "Private Fixture"])?;
    git(
      &self.source,
      &["config", "user.email", "console-private@example.invalid"],
    )?;
    Ok(())
  }

  fn prepare_remote(&self) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(filesystem::create_directory(&self.remote))?;
    git(
      &self.remote,
      &["init", "--quiet", "--bare", "--initial-branch=main"],
    )?;
    Ok(())
  }

  fn prepare_checkout(&self) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(filesystem::create_directory(&self.checkout))?;
    self.public_identity()?;
    write(self.checkout.join("existing"), "public base\n")?;
    let _base = commit(&self.checkout)?;
    git(&self.checkout, &["push", "--quiet", "origin", "main"])?;
    Ok(())
  }

  fn public_identity(&self) -> Result<(), Box<dyn Error>> {
    git(
      &self.checkout,
      &["init", "--quiet", "--initial-branch=main"],
    )?;
    git(&self.checkout, &["config", "user.name", "Public Fixture"])?;
    git(
      &self.checkout,
      &["config", "user.email", "console-public@example.invalid"],
    )?;
    git(&self.checkout, &["remote", "add", "origin", "../remote"])?;
    Ok(())
  }

  fn release(&self, arguments: &[&str]) -> std::io::Result<Output> {
    let Ok(mut publisher) = console_device_external_programs::command_for(PUBLISHER);
    publisher
      .current_dir(&self.source)
      .env("TMPDIR", &*self.directory)
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("CARGO_NET_OFFLINE", "true")
      .args(arguments)
      .arg("--repository")
      .arg(&self.checkout);
    capture_output().run(&mut publisher)
  }

  fn success(&self, arguments: &[&str]) -> Result<(), Box<dyn Error>> {
    let output = self.release(arguments)?;
    output
      .status
      .success()
      .then_some(())
      .ok_or_else(|| io::Error::other(format!("{output:?}")))?;
    Ok(())
  }
}

fn git(directory: &Path, arguments: &[&str]) -> Result<String, Box<dyn Error>> {
  let Ok(mut command) = Program::Git.command();
  command
    .current_dir(directory)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .args(arguments);
  let output = capture_output().run(&mut command)?;
  output
    .status
    .success()
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("git {arguments:?} returned {output:?}")))?;
  let text = String::from_utf8(output.stdout)?;
  Ok(text.trim_end().to_owned())
}

fn commit(directory: &Path) -> Result<String, Box<dyn Error>> {
  git(directory, &["add", "--all"])?;
  git(directory, &["commit", "--quiet", "-m", "Fixture snapshot"])?;
  git(directory, &["rev-parse", "HEAD"])
}
