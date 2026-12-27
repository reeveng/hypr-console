//! Publish a checked snapshot on top of the public repository's main branch.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Output};

use console_core_arguments::{Flag, Operands, Presence, Reason, Takes, ValidationError};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_program_lifetime::{Effect, capture_output, wait_for_exit};

const MAIN: &str = "refs/heads/main";
const WORKFLOW: &str = ".github/workflows/console-release.yml";
const PRIVATE_IDENTIFIERS: Flag = Flag {
  spelling: "--private-identifiers",
  takes: Takes::Value("FILE"),
  about: "also check for identifiers from FILE, one per line",
};
const REPOSITORY: Flag = Flag {
  spelling: "--repository",
  takes: Takes::Value("PATH"),
  about: "public checkout with origin and a public Git identity (default sibling hypr-console)",
};
const NO_LATEST: Flag = Flag {
  spelling: "--no-latest",
  takes: Takes::None,
  about: "publish the release without marking it latest",
};
const PUBLISH: console_core_arguments::Command = console_core_arguments::Command {
  name: "just publish",
  about: "export a source commit (default HEAD) and push the public main branch and release tag",
  flags: &[REPOSITORY, NO_LATEST, PRIVATE_IDENTIFIERS],
  operands: Operands::Any("VERSION [SOURCE-REVISION]"),
};
const TAG: console_core_arguments::Command = console_core_arguments::Command {
  name: "just release-tag",
  about: "push a release tag for an existing public commit (default origin/main)",
  flags: &[REPOSITORY, NO_LATEST],
  operands: Operands::Any("VERSION [PUBLIC-REVISION]"),
};

struct Release {
  tag: String,
  revision: Option<String>,
  repository: Option<PathBuf>,
  no_latest: Presence,
  private_identifiers: Option<PathBuf>,
}

pub(super) fn publish_main(words: &[String]) -> Result<ExitCode, Never> {
  console_core_arguments::run_main(&PUBLISH, words, |args| parse(&PUBLISH, args), publish)
}

pub(super) fn tag_main(words: &[String]) -> Result<ExitCode, Never> {
  console_core_arguments::run_main(&TAG, words, |args| parse(&TAG, args), tag)
}

fn parse(
  command: &console_core_arguments::Command,
  words: &[String],
) -> Result<Release, ValidationError> {
  let line = console_core_arguments::read(command, words)?;
  let Ok(operands) = line.operands();
  let (version, revision) = operands_for_release(operands).map_err(|reason| {
    let Ok(refusal) = line.refusal(reason);
    refusal
  })?;
  let Ok(parsed) = valid_name(version);
  let tag = parsed.ok_or_else(|| {
    let Ok(refusal) = line.refusal(Reason::InvalidValue {
      of: "VERSION (X.Y.Z or console-vX.Y.Z)",
      value: version.to_owned(),
    });
    refusal
  })?;
  let Ok(repository) = line.value(REPOSITORY);
  let Ok(no_latest) = line.presence(NO_LATEST);
  let Ok(private_identifiers) = line.value(PRIVATE_IDENTIFIERS);

  Ok(Release {
    tag,
    revision,
    repository: repository.map(PathBuf::from),
    no_latest,
    private_identifiers: private_identifiers.map(PathBuf::from),
  })
}

fn operands_for_release(operands: &[String]) -> Result<(&str, Option<String>), Reason> {
  match operands {
    [version] => Ok((version, None)),
    [version, revision] => Ok((version, Some(revision.clone()))),
    [] => Err(Reason::MissingOperands(vec!["VERSION"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn valid_name(version: &str) -> Result<Option<String>, Never> {
  let number = match version.strip_prefix("console-v") {
    Some(suffix) => suffix,
    None => version,
  };
  let mut parts = number.split('.');
  let Ok(valid) = valid_components(&mut parts);
  Ok(valid.map(|()| format!("console-v{number}")))
}

fn valid_components(parts: &mut std::str::Split<'_, char>) -> Result<Option<()>, Never> {
  match (parts.next(), parts.next(), parts.next(), parts.next()) {
    (Some(major), Some(minor), Some(patch), None) => Ok(
      [major, minor, patch]
        .into_iter()
        .all(|component| {
          !component.is_empty()
            && (component == "0" || !component.starts_with('0'))
            && component.bytes().all(|byte| byte.is_ascii_digit())
        })
        .then_some(()),
    ),
    _ => Ok(None),
  }
}

#[derive(Debug)]
enum ReleaseFault {
  Source(console_repository::NotFound),
  Io(io::Error),
  Git(ExitStatus, String),
  GitText(std::string::FromUtf8Error),
  Refused(Refusal),
}

#[derive(Debug)]
enum Refusal {
  Scratch(console_core_temporary_directories::Unmade),
  PublicCheckout(PathBuf, io::Error),
  Snapshot(SnapshotFault),
}

#[derive(Debug)]
enum SnapshotFault {
  SourceIsPublicCheckout,
  MissingWorkflow(String),
  UnsupportedSourceEntry(String),
  TrackedBuildDirectory,
  ExistingTag(String),
}

impl fmt::Display for ReleaseFault {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Source(fault) => write!(to, "{fault}"),
      Self::Io(fault) => write!(to, "{fault}"),
      Self::Git(status, details) => write!(to, "Git exited with {status}\n{details}"),
      Self::GitText(fault) => write!(to, "Git returned invalid text: {fault}"),
      Self::Refused(fault) => fault.fmt(to),
    }
  }
}

impl fmt::Display for Refusal {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Scratch(fault) => write!(to, "{fault}"),
      Self::PublicCheckout(path, fault) => {
        write!(
          to,
          "could not open the hypr-console checkout at {}: {fault}; use --repository PATH to select it",
          path.display()
        )
      }
      Self::Snapshot(fault) => fault.fmt(to),
    }
  }
}

impl fmt::Display for SnapshotFault {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::SourceIsPublicCheckout => {
        to.write_str("use a separate checkout for the public repository")
      }
      Self::MissingWorkflow(commit) => {
        write!(to, "source commit {commit} does not contain {WORKFLOW}")
      }
      Self::UnsupportedSourceEntry(entry) => {
        write!(to, "source contains a symlink or submodule: {entry}")
      }
      Self::TrackedBuildDirectory => {
        to.write_str("the source commit tracks the reserved target build directory")
      }
      Self::ExistingTag(tag) => write!(to, "the public repository already has tag {tag}"),
    }
  }
}

impl From<SnapshotFault> for ReleaseFault {
  fn from(fault: SnapshotFault) -> Self {
    Self::Refused(Refusal::Snapshot(fault))
  }
}

impl From<io::Error> for ReleaseFault {
  fn from(fault: io::Error) -> Self {
    Self::Io(fault)
  }
}

fn scratch() -> Result<filesystem::TemporaryPath, ReleaseFault> {
  use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
  let requested = crate::recipes::temporary_dir()?;
  let root = LocalFiles::run(filesystem::canonicalize(requested))?;
  let private = LocalTemporaryDirectories::run(private_under(&root, "hypr-console-release"))
    .map_err(|error| ReleaseFault::Refused(Refusal::Scratch(error)))?;
  let Ok(directory) = filesystem::TemporaryPath::directory(private, |path, fault| {
    eprintln!(
      "could not remove release scratch directory {}: {fault}",
      path.display()
    )
  });
  Ok(directory)
}

fn publish(release: Release) -> Result<ExitCode, ReleaseFault> {
  let source = console_repository::LocalFiles::run(console_repository::root())
    .map_err(ReleaseFault::Source)?;
  let commit = source_commit(&source, &release)?;
  let scratch = scratch()?;
  export_snapshot(&source, &release, &commit, &scratch)
}

fn source_commit(source: &Path, release: &Release) -> Result<String, ReleaseFault> {
  let revision = match release.revision.as_deref() {
    Some(name) => name,
    None => "HEAD",
  };
  resolve(source, revision)
}

fn export_snapshot(
  source: &Path,
  release: &Release,
  commit: &str,
  scratch: &Path,
) -> Result<ExitCode, ReleaseFault> {
  let snapshot = scratch.join("source");
  checkout_source(&source, &snapshot, &commit)?;

  let export = scratch.join("export");
  let checked = export_source(&snapshot, &export, release.private_identifiers.as_deref())?;

  match checked {
    ExitCode::SUCCESS => publish_checked(&source, &scratch, &release, &commit, &export),
    _ => Ok(checked),
  }
}

fn publish_checked(
  source: &Path,
  scratch: &Path,
  release: &Release,
  commit: &str,
  export: &Path,
) -> Result<ExitCode, ReleaseFault> {
  let checkout = public_checkout(&source, release.repository.as_deref())?;
  let public = scratch.join("public");
  clone_public(&checkout, &public)?;
  require_new_tag(&public, &release.tag)?;
  let old_main = resolve(&public, "HEAD")?;
  install_export(export, &public)?;
  push_export(&public, release, (commit, &old_main))
}

fn install_export(export: &Path, public: &Path) -> Result<(), ReleaseFault> {
  let entries = LocalFiles::run(filesystem::read_directory(export))?;

  for result in entries {
    let entry = result?;
    let filename = entry.file_name();
    let name = crate::recipes::Relative::new(Path::new(&filename))?;
    LocalFiles::run(filesystem::rename(entry.path(), public.join(name)))?;
  }

  Ok(())
}

fn push_export(
  public: &Path,
  release: &Release,
  (commit, old_main): (&str, &str),
) -> Result<ExitCode, ReleaseFault> {
  let Ok(mut stage) = git(&public);
  checked_git(stage.args(["add", "--force", "--all"]))?;
  let message = format!("Publish {}\n\nConsole-Source-Commit: {commit}", release.tag);
  let Ok(mut save) = git(&public);
  checked_git(save.args(["commit", "--allow-empty", "-m", &message]))?;
  let exported = resolve(&public, "HEAD")?;
  let reference = create_tag(&public, &release, &exported)?;
  let Ok(mut push) = git(&public);
  checked_git(push.args([
    "push",
    "--atomic",
    "--no-follow-tags",
    &format!("--force-with-lease={MAIN}:{old_main}"),
    "origin",
    &format!("HEAD:{MAIN}"),
    &reference,
  ]))?;
  println!(
    "Pushed {} on {} from source {}.",
    release.tag, exported, commit
  );

  Ok(ExitCode::SUCCESS)
}

fn checkout_source(source: &Path, snapshot: &Path, commit: &str) -> Result<(), ReleaseFault> {
  let Ok(mut repository_command) = git(source);
  let listing = git_text(repository_command.args(["ls-tree", "-r", commit]))?;

  match listing
    .lines()
    .find(|line| line.starts_with("120000 ") || line.starts_with("160000 "))
  {
    Some(entry) => Err(ReleaseFault::from(SnapshotFault::UnsupportedSourceEntry(
      entry.to_owned(),
    ))),
    None => checkout_commit(source, snapshot, commit),
  }
}

fn checkout_commit(source: &Path, snapshot: &Path, commit: &str) -> Result<(), ReleaseFault> {
  let Ok(mut clone) = git(source);
  checked_git(
    clone
      .args(["clone", "--quiet", "--shared", "--no-checkout", "--"])
      .arg(source)
      .arg(snapshot),
  )?;
  let Ok(mut checkout) = git(snapshot);
  checked_git(checkout.args(["checkout", "--quiet", "--detach", commit]))?;
  validate_snapshot(snapshot, commit)?;
  copy_identity(source, snapshot)
}

fn validate_snapshot(snapshot: &Path, commit: &str) -> Result<(), ReleaseFault> {
  match LocalFiles::run(filesystem::link_metadata(snapshot.join("target"))) {
    Ok(_entry) => return Err(ReleaseFault::from(SnapshotFault::TrackedBuildDirectory)),
    Err(fault) => crate::recipes::ignore_missing(fault)?,
  }

  crate::recipes::require_file(&snapshot.join(WORKFLOW))
    .map_err(|_| ReleaseFault::from(SnapshotFault::MissingWorkflow(commit.to_owned())))
}

fn export_source(
  source: &Path,
  export: &Path,
  identifiers: Option<&Path>,
) -> Result<ExitCode, ReleaseFault> {
  let root = Path::new(env!("CARGO_MANIFEST_DIR"))
    .ancestors()
    .nth(2)
    .ok_or_else(|| io::Error::other("missing workspace root"))?;
  let manifest = root.join("Cargo.toml");
  let Ok(mut cargo) = Program::Cargo.command();
  cargo
    .current_dir(source)
    .args(["run", "--quiet", "--locked", "--manifest-path"])
    .arg(manifest)
    .args(["--bin", "console-manifest-publish", "--", "--export-only"])
    .arg(export);

  match identifiers {
    Some(path) => {
      let resolved = LocalFiles::run(filesystem::canonicalize(path))?;
      cargo.arg("--private-identifiers").arg(resolved);
    }
    None => {}
  }

  run_export(cargo)
}

fn run_export(mut cargo: Command) -> Result<ExitCode, ReleaseFault> {
  let status = wait_for_exit().run(&mut cargo)?;

  match status.code() {
    Some(code) => {
      let Ok(exit) = crate::recipes::status_code(code);
      Ok(exit)
    }
    None => Ok(ExitCode::FAILURE),
  }
}

fn tag(release: Release) -> Result<ExitCode, ReleaseFault> {
  let source = console_repository::LocalFiles::run(console_repository::root())
    .map_err(ReleaseFault::Source)?;
  let checkout = public_checkout(&source, release.repository.as_deref())?;
  let scratch = scratch()?;
  let public = scratch.join("public");
  clone_public(&checkout, &public)?;
  require_new_tag(&public, &release.tag)?;

  tag_checked(&public, &checkout, &release)
}

fn tag_checked(
  public: &Path,
  checkout: &Path,
  release: &Release,
) -> Result<ExitCode, ReleaseFault> {
  let commit = match release.revision.as_deref() {
    None => resolve(public, MAIN)?,
    Some(revision) => public_commit(public, checkout, revision)?,
  };
  check_workflow(public, &commit)?;
  push_tag(public, release, &commit)
}

fn check_workflow(public: &Path, commit: &str) -> Result<(), ReleaseFault> {
  let Ok(mut workflow) = git(public);
  workflow.args(["cat-file", "-e", &format!("{commit}:{WORKFLOW}")]);
  let reply = capture_output().run(&mut workflow)?;

  match reply.status.code() {
    Some(0) => {}
    Some(_) | None => eprintln!(
      "Commit {commit} has no {WORKFLOW}. Pushing its tag will not build a GitHub release."
    ),
  }

  Ok(())
}

fn push_tag(public: &Path, release: &Release, commit: &str) -> Result<ExitCode, ReleaseFault> {
  let reference = create_tag(public, release, commit)?;
  let Ok(mut repository_command) = git(public);
  checked_git(repository_command.args(["push", "--no-follow-tags", "origin", &reference]))?;
  println!("Pushed {} on {}.", release.tag, commit);
  Ok(ExitCode::SUCCESS)
}

fn public_commit(public: &Path, checkout: &Path, revision: &str) -> Result<String, ReleaseFault> {
  match resolve(public, revision) {
    Ok(commit) => Ok(commit),
    Err(ReleaseFault::Git(..)) => {
      let commit = resolve(checkout, revision)?;
      let Ok(mut repository_command) = git(public);
      checked_git(
        repository_command
          .args(["fetch", "--quiet", "--no-tags", "--"])
          .arg(checkout)
          .arg(&commit),
      )?;

      Ok(commit)
    }
    Err(fault) => Err(fault),
  }
}

fn public_checkout(source: &Path, requested: Option<&Path>) -> Result<PathBuf, ReleaseFault> {
  let default = source.with_file_name("hypr-console");
  let path = match requested {
    Some(chosen) => chosen,
    None => &default,
  };
  let canonical = LocalFiles::run(filesystem::canonicalize(path))
    .map_err(|fault| ReleaseFault::Refused(Refusal::PublicCheckout(path.to_path_buf(), fault)))?;
  let Ok(mut repository_command) = git(&canonical);
  let top = git_text(repository_command.args(["rev-parse", "--show-toplevel"]))?;
  separate_checkout(source, PathBuf::from(top))
}

fn separate_checkout(source: &Path, root: PathBuf) -> Result<PathBuf, ReleaseFault> {
  let common_dir = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
  let Ok(mut public_dir) = git(&root);
  let public = git_text(public_dir.args(common_dir))?;
  let Ok(mut private_dir) = git(source);
  let private = git_text(private_dir.args(common_dir))?;
  (public != private)
    .then_some(root)
    .ok_or(ReleaseFault::from(SnapshotFault::SourceIsPublicCheckout))
}

fn clone_public(checkout: &Path, snapshot: &Path) -> Result<(), ReleaseFault> {
  let Ok(mut fetch_url) = git(checkout);
  let fetch = git_text(fetch_url.args(["remote", "get-url", "origin"]))?;
  let Ok(mut push_url) = git(checkout);
  let push = git_text(push_url.args(["remote", "get-url", "--push", "origin"]))?;
  let origin = remote_path(checkout, &fetch)?;
  let destination = remote_path(checkout, &push)?;
  set_remotes(checkout, snapshot, origin, destination)
}

fn set_remotes(
  checkout: &Path,
  snapshot: &Path,
  origin: PathBuf,
  destination: PathBuf,
) -> Result<(), ReleaseFault> {
  let Ok(mut clone) = git(checkout);
  checked_git(
    clone
      .args([
        "clone",
        "--quiet",
        "--no-checkout",
        "--branch",
        "main",
        "--",
      ])
      .arg(origin)
      .arg(snapshot),
  )?;
  let Ok(mut remote) = git(snapshot);
  checked_git(
    remote
      .args(["remote", "set-url", "--push", "origin"])
      .arg(destination),
  )?;
  copy_identity(checkout, snapshot)
}

fn copy_identity(source: &Path, destination: &Path) -> Result<(), ReleaseFault> {
  for key in ["user.name", "user.email"] {
    copy_key(source, destination, key)?;
  }

  Ok(())
}

fn copy_key(source: &Path, destination: &Path, key: &str) -> Result<(), ReleaseFault> {
  let Ok(mut command) = git(source);
  command.args(["config", "--get", key]);
  let reply = capture_output().run(&mut command)?;

  match reply.status.code() {
    Some(0) => {
      set_identity(destination, key, reply)?;
    }
    Some(1) => {}
    Some(_) | None => {
      let Ok(failure) = git_failure(&reply);
      return Err(failure);
    }
  }

  Ok(())
}

fn set_identity(destination: &Path, key: &str, reply: Output) -> Result<(), ReleaseFault> {
  let value = text(reply)?;
  let Ok(mut command) = git(destination);
  checked_git(command.args(["config", key, &value]))?;
  Ok(())
}

fn remote_path(checkout: &Path, url: &str) -> io::Result<PathBuf> {
  let path = Path::new(url);

  match path.components().next() {
    Some(std::path::Component::RootDir) => Ok(path.to_path_buf()),
    Some(_) | None => local_or_remote(checkout, path),
  }
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "A configured Git remote can be a sibling repository such as ../remote. Resolve the checkout owner's relative path before cloning into scratch."
  )
)]
fn local_or_remote(checkout: &Path, path: &Path) -> io::Result<PathBuf> {
  let relative = checkout.join(path);

  match LocalFiles::run(filesystem::metadata(&relative)) {
    Ok(_) => Ok(relative),
    Err(fault) => matches!(
      fault.kind(),
      io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
    .then(|| path.to_path_buf())
    .ok_or(fault),
  }
}

fn require_new_tag(public: &Path, tag: &str) -> Result<(), ReleaseFault> {
  let reference = format!("refs/tags/{tag}");
  let Ok(mut command) = git(public);
  command.args(["show-ref", "--exists", &reference]);
  let reply = capture_output().run(&mut command)?;

  match reply.status.code() {
    Some(2) => Ok(()),
    Some(0) => Err(ReleaseFault::from(SnapshotFault::ExistingTag(
      tag.to_owned(),
    ))),
    Some(_) | None => {
      let Ok(failure) = git_failure(&reply);
      Err(failure)
    }
  }
}

fn create_tag(public: &Path, release: &Release, commit: &str) -> Result<String, ReleaseFault> {
  let tag = &release.tag;
  let message = match release.no_latest {
    Presence::Absent => format!("Release {tag}"),
    Presence::Present => format!("Release {tag}\n\nConsole-Latest: false"),
  };
  let Ok(mut repository_command) = git(public);
  checked_git(repository_command.args(["tag", "--annotate", "-m", &message, tag, commit]))?;

  Ok(format!("refs/tags/{tag}"))
}

fn resolve(repository: &Path, revision: &str) -> Result<String, ReleaseFault> {
  let Ok(mut repository_command) = git(repository);
  git_text(repository_command.args([
    "rev-parse",
    "--verify",
    "--end-of-options",
    &format!("{revision}^{{commit}}"),
  ]))
}

fn git(repository: &Path) -> Result<Command, Never> {
  let Ok(mut git) = Program::Git.command();
  git.current_dir(repository);

  for variable in [
    "GIT_DIR",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  ] {
    git.env_remove(variable);
  }

  Ok(git)
}

fn git_text(command: &mut Command) -> Result<String, ReleaseFault> {
  let output = checked_git(command)?;
  text(output)
}

fn text(output: Output) -> Result<String, ReleaseFault> {
  let text = String::from_utf8(output.stdout).map_err(ReleaseFault::GitText)?;

  Ok(match text.strip_suffix('\n') {
    Some(line) => line.to_owned(),
    None => text,
  })
}

fn checked_git(command: &mut Command) -> Result<Output, ReleaseFault> {
  let output = capture_output().run(command)?;

  match output.status.code() {
    Some(0) => Ok(output),
    Some(_) | None => {
      let Ok(failure) = git_failure(&output);
      Err(failure)
    }
  }
}

fn git_failure(output: &Output) -> Result<ReleaseFault, Never> {
  let details = match String::from_utf8(output.stderr.clone()) {
    Ok(details) => details,
    Err(binary) => format!("{:?}", binary.as_bytes()),
  };

  Ok(ReleaseFault::Git(output.status, details))
}
