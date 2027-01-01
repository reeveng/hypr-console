use console_core_iteration::reject::*;
use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::io::BufReader;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};

use cargo_metadata::MetadataCommand;
use console_development_architecture_metadata::{ConsoleMetadata, Freestanding};
use console_core_number_conversion::index;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_relative_paths::RelativePath;
use console_operating_system_workers::for_each;

type Failure = Box<dyn std::error::Error + Send + Sync>;
const TOOLCHAIN: &str = "nightly-2026-05-28";
const RULES: &str = "tools/explicit-rust";
const COLLECTOR: &str = "tools/explicit-rust/migration-collector/Cargo.toml";
const HELP: &str =
  "explicit-ci audit BASE | explicit-ci portable BUILD_DIR | explicit-ci freestanding BUILD_DIR";

fn main() -> ExitCode {
  let words: Vec<_> = std::env::args_os().skip(1).collect();
  let subcommand = words.first().and_then(|word| word.to_str());
  let result = match (subcommand, words.as_slice()) {
    (Some("audit"), [_, base]) => audit(base),
    (Some("portable"), [_, folder]) => portable(Path::new(folder), Checks::All),
    (Some("freestanding"), [_, folder]) => portable(Path::new(folder), Checks::Freestanding),
    (Some("--help" | "-h"), [_]) => {
      println!("{HELP}");
      return ExitCode::SUCCESS;
    }
    (Some(_) | None, _) => {
      eprintln!("{HELP}");
      return ExitCode::from(2);
    }
  };

  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("explicit-ci: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn workspace() -> Result<PathBuf, Failure> {
  let above = Path::new(env!("CARGO_MANIFEST_DIR"))
    .parent()
    .and_then(Path::parent)
    .ok_or_else(|| io::Error::other("the development tasks crate has no workspace parent"))?;
  let root = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(&above),
  )?;

  Ok(root)
}

fn cargo(root: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Cargo.command();
  command.current_dir(root).env("RUSTUP_TOOLCHAIN", TOOLCHAIN);

  Ok(command)
}

fn git(root: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Git.command();
  command.current_dir(root);

  Ok(command)
}

fn output(command: &mut Command) -> Result<Vec<u8>, Failure> {
  let output =
    console_program_lifetime::Effect::run(console_program_lifetime::capture_output(), command)?;

  match output.status.code() {
    Some(0) => Ok(output.stdout),
    Some(_) | None => {
      let diagnostics = String::from_utf8(output.stderr)?;
      Err(Box::new(io::Error::other(format!(
        "{command:?} exited with {}\n{diagnostics}",
        output.status
      ))))
    }
  }
}

mod support;
use support::checked;

#[derive(Default)]
struct HostServices {
  entries: Vec<String>,
  portable: Vec<String>,
}

impl HostServices {
  fn declare(&mut self, package: &str, metadata: &serde_json::Value) -> Result<(), Failure> {
    let declared = ConsoleMetadata::read(package, metadata)?;
    let name = serde_json::to_string(package)?;
    let limits = declared.service_limits()?;
    self
      .portable
      .extend(declared.portable.then(|| package.to_owned()));
    self.entries.push(format!("{name} = {limits}"));
    Ok(())
  }

  fn check(&self, root: &Path, destination: &Path, flags: Option<&str>) -> Result<(), Failure> {
    let Ok(mut lint) = cargo(root);
    let config = format!("host-services = {{ {} }}", self.entries.join(", "));
    checked(
      lint
        .env("DYLINT_TOML", config)
        .env("CARGO_TARGET_DIR", destination.join("services-target"))
        .env_remove("CONSOLE_ARCHITECTURE_FACTS")
        .args([
          "dylint",
          "--quiet",
          "--path",
          RULES,
          "--pattern",
          "architecture_facts",
          "--",
          "--locked",
          "--workspace",
          "--all-targets",
        ])
        .args(flags),
    )
  }
}

enum Checks {
  All,
  Freestanding,
}

fn portable(build: &Path, checks: Checks) -> Result<(), Failure> {
  let root = workspace()?;
  let metadata = MetadataCommand::new()
    .current_dir(&root)
    .no_deps()
    .other_options(vec!["--locked".to_owned()])
    .exec()?;
  check_freestanding(&root, build, &metadata)?;
  match checks {
    Checks::Freestanding => return Ok(()),
    Checks::All => {}
  }
  let services = portable_services(&metadata)?;

  let packages = &services.portable;

  match packages.as_slice() {
    [] => {
      return Err(Box::new(io::Error::other(
        "Cargo metadata did not list any portable packages",
      )));
    }
    [_, ..] => {}
  }

  portable_with_packages(build, &root, &services, packages)
}

#[derive(Default)]
struct LibraryBuild<'a> {
  packages: Vec<&'a str>,
  features: Vec<String>,
}

impl<'a> LibraryBuild<'a> {
  fn include(&mut self, package: &'a cargo_metadata::Package) -> Result<(), Never> {
    let name = package.name.as_str();
    self.packages.push(name);
    let math = ["no-std-float", "libm"]
      .into_iter()
      .find(|feature| package.features.contains_key(*feature));
    self
      .features
      .extend(math.map(|feature| format!("{name}/{feature}")));

    Ok(())
  }

  #[doc = "Build the target libraries from source. Omitting alloc also rejects heap use in dependencies."]
  fn check(&self, root: &Path, build: &Path, libraries: &str) -> Result<(), Failure> {
    match self.packages.as_slice() {
      [] => return Err(format!("no freestanding libraries selected for {libraries}").into()),
      [_, ..] => {}
    }

    for target in ["x86_64-unknown-none", "thumbv7em-none-eabi"] {
      let Ok(mut check) = cargo(root);
      checked(
        check
          .env("CARGO_TARGET_DIR", build.join("freestanding"))
          .args(["check", "--locked", "--lib", "--no-default-features"])
          .args(["--target", target])
          .arg(format!("-Zbuild-std={libraries}"))
          .args(self.packages.iter().flat_map(|&name| ["-p", name]))
          .args(
            self
              .features
              .iter()
              .flat_map(|feature| ["--features", feature.as_str()]),
          ),
      )?;
    }

    Ok(())
  }
}

fn check_freestanding(
  root: &Path,
  build: &Path,
  metadata: &cargo_metadata::Metadata,
) -> Result<(), Failure> {
  let mut core = LibraryBuild::default();
  let mut alloc = LibraryBuild::default();

  for package in metadata.workspace_packages() {
    let contract = ConsoleMetadata::read(package.name.as_str(), &package.metadata)?;
    let Ok(()) = match contract.freestanding {
      None => continue,
      Some(Freestanding::Core) => core.include(package),
      Some(Freestanding::Alloc) => alloc.include(package),
    };
  }

  core.check(root, build, "core")?;
  alloc.check(root, build, "core,alloc")
}

fn portable_services(metadata: &cargo_metadata::Metadata) -> Result<HostServices, Failure> {
  let mut services = HostServices::default();

  for package in &metadata.packages {
    services.declare(package.name.as_str(), &package.metadata)?;
  }

  Ok(services)
}

fn portable_with_packages(
  build: &Path,
  root: &Path,
  services: &HostServices,
  packages: &[String],
) -> Result<(), Failure> {
  let destination = std::path::absolute(build)?;

  for (variant, flags) in [
    (destination.join("default"), None),
    (destination.join("all-features"), Some("--all-features")),
  ] {
    let facts = variant.join("facts");
    services.check(root, &destination, flags)?;
    let Ok(mut lint) = cargo(root);
    checked(
      lint
        .env("CONSOLE_ARCHITECTURE_FACTS", &facts)
        .env("CARGO_TARGET_DIR", variant.join("target"))
        .args([
          "dylint",
          "--quiet",
          "--path",
          RULES,
          "--pattern",
          "architecture_facts",
          "--",
          "--locked",
          "--lib",
        ])
        .args(packages.iter().flat_map(|package| ["-p", package.as_str()]))
        .args(flags),
    )?;
    let Ok(mut verify) = cargo(root);
    checked(
      verify
        .args([
          "run",
          "--locked",
          "--quiet",
          "-p",
          "console-development-architecture",
          "--",
          "--check-portable",
        ])
        .arg(facts),
    )?;
  }

  Ok(())
}

struct Checkout {
  root: PathBuf,
  scratch: PathBuf,
  baseline: PathBuf,
}

impl Checkout {
  fn clean(self) -> Result<(), Failure> {
    let Ok(mut detach) = git(&self.root);
    let removed = checked(
      detach
        .args(["worktree", "remove", "--force"])
        .arg(&self.baseline),
    );

    match removed {
      Ok(()) => {}
      Err(fault) => match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&self.baseline),
      ) {
        Err(absent) => match absent.kind().cmp(&io::ErrorKind::NotFound) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
        },
        Ok(_) => return Err(fault),
      },
    }

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&self.scratch),
    )?;

    Ok(())
  }
}

enum Scope {
  Unchanged,
  HeadOnly(Vec<String>),
  Both {
    head: Vec<String>,
    baseline: Vec<String>,
  },
}

fn changed(root: &Path, base: &OsStr) -> Result<(String, Vec<PathBuf>), Failure> {
  let mut commit = base.to_os_string();
  commit.push("^{commit}");
  let Ok(mut resolve) = git(root);
  let hash = output(
    resolve
      .args(["rev-parse", "--verify", "--end-of-options"])
      .arg(commit),
  )?;
  let printed = String::from_utf8(hash)?;
  let revision = printed.trim().to_owned();
  let Ok(mut diff) = git(root);
  let paths = output(diff.args([
    "diff",
    "--name-only",
    "--no-renames",
    "-z",
    &revision,
    "HEAD",
    "--",
  ]))?;
  let changed_paths = paths
    .split(|byte| *byte == 0)
    .reject(|path| path.is_empty())
    .map(|path| PathBuf::from(OsStr::from_bytes(path)))
    .collect();

  Ok((revision, changed_paths))
}

fn rust_source(path: &Path) -> Result<Option<()>, Never> {
  Ok(match path.extension().and_then(OsStr::to_str) {
    Some("rs" | "toml" | "lock") => Some(()),
    Some(_) | None => None,
  })
}

fn packages(root: &Path, paths: &[PathBuf]) -> Result<Vec<String>, Failure> {
  let metadata = MetadataCommand::new()
    .current_dir(root)
    .env("RUSTUP_TOOLCHAIN", TOOLCHAIN)
    .other_options(vec![
      "--offline".to_owned(),
      "--locked".to_owned(),
      "--all-features".to_owned(),
    ])
    .exec()?;
  let sources: Vec<_> = paths
    .iter()
    .reject(|path| {
      let Ok(source) = rust_source(path);
      source.is_none()
    })
    .collect();
  let whole = sources.iter().any(|path| {
    matches!(
      (
        path.as_path() == Path::new(".cargo/config.toml"),
        path.starts_with(RULES)
      ),
      (true, _) | (_, true)
    )
  });
  let affected: BTreeSet<_> = sources.iter().flat_map(|path| path.ancestors()).collect();
  let members: BTreeSet<_> = metadata.workspace_members.iter().collect();
  let mut packages: Vec<_> = metadata
    .packages
    .iter()
    .flat_map(|package| {
      let absolute = package.manifest_path.as_std_path().parent()?;
      let relative = match absolute.strip_prefix(root) {
        Ok(relative) => relative,
        Err(_external_dependency) => return None,
      };

      match (
        members.contains(&package.id),
        &package.source,
        relative.starts_with("forks"),
      ) {
        (true, ..) | (false, None, true) => {}
        _ => return None,
      }

      let name = match RelativePath::new(Path::new(package.name.as_str())) {
        Ok(name) => name,
        Err(_invalid_package_name) => return None,
      };
      let generated = Path::new("generated").join(name);

      match (
        whole,
        affected.contains(relative),
        affected.contains(generated.as_path()),
      ) {
        (false, false, false) => None,
        _ => Some(package.name.to_string()),
      }
    })
    .collect();
  packages.sort_unstable();
  packages.dedup();

  Ok(packages)
}

fn prepare(checkout: &Checkout, paths: &[PathBuf]) -> Result<Scope, Failure> {
  let results = prepare_results(checkout, paths)?;
  let [baseline, discovered]: [_; 2] = results
    .try_into()
    .map_err(|_| io::Error::other("audit package discovery was incomplete"))?;
  let head = discovered?;

  match head.as_slice() {
    [] => {
      println!("No changed packages in the Explicit Rust audit.");
      return Ok(Scope::Unchanged);
    }
    [_, ..] => {}
  }

  let previous = prepare_baseline(checkout, paths, baseline)?;

  prepare_with_head(checkout, head, previous)
}

fn prepare_with_head(
  checkout: &Checkout,
  head: Vec<String>,
  previous: Vec<String>,
) -> Result<Scope, Failure> {
  let mut build = prepare_build(checkout)?;
  checked(
    build
      .args([
        "build",
        "--locked",
        "--manifest-path",
        COLLECTOR,
        "--bin",
        "batch",
        "--target-dir",
      ])
      .arg(checkout.scratch.join("target")),
  )?;

  prepare_head(head, previous)
}

fn prepare_results(
  checkout: &Checkout,
  paths: &[PathBuf],
) -> Result<
  Vec<Result<Vec<String>, Box<dyn std::error::Error + std::marker::Send + std::marker::Sync>>>,
  Failure,
> {
  for root in [&checkout.root, &checkout.baseline] {
    let Ok(mut fetch) = cargo(root);
    checked(fetch.args(["fetch", "--locked", "--manifest-path", "Cargo.toml"]))?;
  }

  let Ok(cores) = SystemProcessorBudget::run(cores());
  let results = cores.run(for_each(&[&checkout.baseline, &checkout.root], |root| {
    packages(root, paths)
  }))?;
  Ok(results)
}

fn prepare_baseline(
  checkout: &Checkout,
  paths: &[PathBuf],
  baseline: Result<
    Vec<String>,
    Box<dyn std::error::Error + std::marker::Send + std::marker::Sync>,
  >,
) -> Result<Vec<String>, Failure> {
  let previous = baseline?;

  match paths.iter().find(|path| path.starts_with(RULES)) {
    Some(_changed_rule) => use_head_lints(checkout)?,
    None => {}
  }

  Ok(previous)
}

fn prepare_build(checkout: &Checkout) -> Result<Command, Failure> {
  for root in [&checkout.root, &checkout.baseline] {
    let Ok(mut fetch) = cargo(root);
    checked(fetch.args([
      "fetch",
      "--locked",
      "--manifest-path",
      "tools/explicit-rust/Cargo.toml",
    ]))?;
    let Ok(mut verify) = cargo(root);
    checked(verify.args([
      "dylint",
      "--lib",
      "explicit012_safety_doc",
      "--",
      "--locked",
      "-p",
      "console-core-never",
    ]))?;
  }

  let Ok(build) = cargo(&checkout.root);
  Ok(build)
}

fn prepare_head(head: Vec<String>, previous: Vec<String>) -> Result<Scope, Failure> {
  Ok(match previous.as_slice() {
    [] => Scope::HeadOnly(head),
    [_, ..] => Scope::Both {
      baseline: previous,
      head,
    },
  })
}

fn use_head_lints(checkout: &Checkout) -> Result<(), Failure> {
  let Ok(mut head) = git(&checkout.root);
  let hash = output(head.args(["rev-parse", "--verify", "HEAD"]))?;
  let revision = String::from_utf8(hash)?;
  let Ok(mut restore) = git(&checkout.baseline);
  checked(restore.args([
    "restore",
    "--source",
    revision.trim(),
    "--staged",
    "--worktree",
    "--",
    RULES,
  ]))?;

  Ok(())
}

fn run_audit(
  command: &Path,
  root: &Path,
  destination: &Path,
  packages: &[String],
  baseline: Option<&Path>,
) -> Result<ExitStatus, Failure> {
  let Ok(mut run) = console_device_external_programs::command_for(command);
  run
    .env("RUSTUP_TOOLCHAIN", TOOLCHAIN)
    .current_dir(root)
    .arg("audit")
    .arg("--root")
    .arg(root)
    .arg("--output")
    .arg(destination)
    .args(packages.iter().flat_map(|package| ["--package", package]));

  match baseline {
    Some(report) => {
      run.arg("--baseline").arg(report);
    }
    None => {}
  }

  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut run)?;

  Ok(status)
}

fn baseline(checkout: &Checkout, packages: &[String]) -> Result<PathBuf, Failure> {
  let destination = checkout.scratch.join("baseline");
  let command = checkout.scratch.join("target/debug/batch");
  let status = run_audit(&command, &checkout.baseline, &destination, packages, None)?;

  let entries = baseline_entries(&destination, status)?;
  let mut reports = entries.collect::<Result<Vec<_>, _>>()?;
  reports
    .sort_by_key(console_operating_system_atomic_writes::filesystem::DirectoryEntry::file_name);
  let located = reports
    .into_iter()
    .reject(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"run-"))
    .map(|entry| entry.path().join("remaining.json"))
    .find(|path| matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(path)), Ok(metadata) if metadata.is_file()))
    .ok_or_else(|| io::Error::other("baseline audit produced no remaining.json"))?;

  Ok(located)
}

fn baseline_entries(
  destination: &PathBuf,
  status: ExitStatus,
) -> Result<console_operating_system_atomic_writes::filesystem::ReadDir, Failure> {
  match status.code() {
    Some(0 | 2) => {}
    Some(_) | None => {
      diagnostics(destination, Diagnostic::Compiler)?;
      return Err(Box::new(io::Error::other(format!(
        "baseline audit exited with {status}"
      ))));
    }
  }

  let entries = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(destination),
  )?;
  Ok(entries)
}

#[derive(Clone, Copy)]
enum Diagnostic {
  Compiler,
  Regression,
}

enum DiagnosticFile {
  Matching,
  Other,
}

impl From<bool> for DiagnosticFile {
  fn from(matching: bool) -> Self {
    match matching {
      true => Self::Matching,
      false => Self::Other,
    }
  }
}

impl Diagnostic {
  fn matches(self, path: &Path) -> Result<DiagnosticFile, Never> {
    let matching = match self {
      Self::Compiler => path.extension() == Some(OsStr::new("stderr")),
      Self::Regression => path.file_name() == Some(OsStr::new("regressions.json")),
    };

    Ok(DiagnosticFile::from(matching))
  }

  fn print(self, file: fs::File) -> io::Result<()> {
    let Ok(lines) = console_core_bounded_reads::text_lines(BufReader::new(file), 1_048_576);

    match self {
      Self::Regression => {
        for line in lines.take(160) {
          let text = line?;
          eprintln!("{text}");
        }
      }
      Self::Compiler => {
        let Ok(limit) = index(60_u32);
        let mut tail = VecDeque::with_capacity(60);

        for line in lines {
          match ::core::cmp::PartialOrd::partial_cmp(&(tail.len()), &(limit)) {
            Some(::core::cmp::Ordering::Equal) => {
              let _oldest = tail.pop_front();
            }
            Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater) | None => {}
          }

          let text = line?;
          tail.push_back(text);
        }

        for line in tail {
          eprintln!("{line}");
        }
      }
    }

    Ok(())
  }
}

fn diagnostics(root: &Path, kind: Diagnostic) -> Result<(), Failure> {
  let Ok(files) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::files(root),
  );

  for path in files {
    let Ok(matching) = kind.matches(&path);

    match matching {
      DiagnosticFile::Matching => {
        eprintln!("{}", path.display());
        let file = console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::open_read_only(path),
        )?;
        kind.print(file)?;
      }
      DiagnosticFile::Other => {}
    }
  }

  Ok(())
}

fn compare(
  checkout: &Checkout,
  head: &[String],
  baseline: Option<PathBuf>,
) -> Result<(), Failure> {
  let destination = checkout.root.join("target/explicit-ci");
  let command = checkout.scratch.join("target/debug/batch");
  let status = run_audit(
    &command,
    &checkout.root,
    &destination,
    head,
    baseline.as_deref(),
  )?;

  match status.code() {
    Some(0) => return Ok(()),
    Some(1) => diagnostics(&destination, Diagnostic::Compiler)?,
    Some(2) => diagnostics(&destination, Diagnostic::Regression)?,
    Some(_) | None => {}
  }

  Err(Box::new(io::Error::other(format!(
    "changed package audit exited with {status}"
  ))))
}

struct Audit;

enum State {
  Preparing,
  BuildingBaseline(Vec<String>),
  Comparing,
  Finished(Result<(), Failure>),
}

enum Effect {
  Prepare,
  Baseline(Vec<String>),
  Compare(Vec<String>, Option<PathBuf>),
}

enum Reply {
  Prepared(Result<Scope, Failure>),
  Baseline(Result<PathBuf, Failure>),
  Compared(Result<(), Failure>),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Prepare | Self::Baseline(_) | Self::Compare(..) => {
        &[Service::Process, Service::FileSystem, Service::Console]
      }
    })
  }
}

#[doc = "Owner = the CI job owns its baseline and head reports"]
#[doc = "Lifetime = 1 turn per build report"]
#[doc = "Cost = 1 build or comparison per turn"]
#[doc = "Failure = stop on preparation or baseline failure"]
#[doc = "Recovery = recompute scope on a new invocation"]
#[doc = "Late events = accept only reports from the expected build phase"]
#[doc = "Authorize Initialize by CI driver -> Prepare"]
#[doc = "Authorize Baseline by baseline builder -> Compare"]
#[doc = "Authorize Compared by report comparator -> none"]
#[doc = "Authorize Prepared by scope resolver -> Baseline, Compare"]
impl SingleEffectMachine for Audit {
  type Input = ();
  type State = State;
  type Request = Reply;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Preparing,
      effect: Some(Effect::Prepare),
    })
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, reply) {
      (State::Preparing, Reply::Prepared(Ok(Scope::Unchanged))) => {
        (State::Finished(Ok(())), None)
      }
      (State::Preparing, Reply::Prepared(Ok(Scope::HeadOnly(head)))) => {
        (State::Comparing, Some(Effect::Compare(head, None)))
      }
      (State::Preparing, Reply::Prepared(Ok(Scope::Both { head, baseline }))) => (
        State::BuildingBaseline(head),
        Some(Effect::Baseline(baseline)),
      ),
      (State::BuildingBaseline(head), Reply::Baseline(Ok(report))) => {
        (State::Comparing, Some(Effect::Compare(head, Some(report))))
      }
      (State::Preparing, Reply::Prepared(Err(fault)))
      | (State::BuildingBaseline(_), Reply::Baseline(Err(fault))) => {
        (State::Finished(Err(fault)), None)
      }
      (State::Comparing, Reply::Compared(result)) => (State::Finished(result), None),
      (
        unchanged @ (State::Preparing
        | State::BuildingBaseline(_)
        | State::Comparing
        | State::Finished(_)),
        Reply::Prepared(_) | Reply::Baseline(_) | Reply::Compared(_),
      ) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn audit(base: &OsStr) -> Result<(), Failure> {
  let root = workspace()?;
  let (revision, paths) = changed(&root, base)?;

  match paths.as_slice() {
    [] => return Ok(()),
    [_, ..] => {}
  }

  let scratch = audit_scratch(&root)?;
  let checkout = Checkout {
    root,
    baseline: scratch.join("base"),
    scratch,
  };
  let outcome = std::panic::catch_unwind(|| run_checkout(&checkout, revision, paths));
  let cleanup = checkout.clean();

  let audit = match outcome {
    Ok(Ok(())) => return cleanup,
    Ok(Err(fault)) => Ok(fault),
    Err(payload) => Err(payload),
  };

  let Ok(()) = audit_cleanup(cleanup);

  match audit {
    Ok(fault) => Err(fault),
    Err(payload) => std::panic::resume_unwind(payload),
  }
}

fn audit_scratch(root: &PathBuf) -> Result<PathBuf, Failure> {
  let Ok(configured) =
    console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::configured_root(),
    );
  Ok(match configured {
    Some(parent) => {
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::private_under(&parent, "explicit-ci"),
      )?
    }
    None => {
      let parent = root.join("target/explicit-ci-worktrees");
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::create_folders(&parent),
      )?;
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::private_under(&parent, "explicit-ci"),
      )?
    }
  })
}

fn audit_cleanup(
  cleanup: Result<(), Box<dyn std::error::Error + std::marker::Send + std::marker::Sync>>,
) -> Result<(), Never> {
  match cleanup {
    Ok(()) => {}
    Err(fault) => eprintln!("explicit-ci: checkout cleanup failed: {fault}"),
  }

  Ok(())
}

fn run_checkout(
  checkout: &Checkout,
  revision: String,
  paths: Vec<PathBuf>,
) -> Result<(), Failure> {
  let Ok(mut attach) = git(&checkout.root);
  checked(
    attach
      .args(["worktree", "add", "--quiet", "--detach"])
      .arg(&checkout.baseline)
      .arg(revision),
  )?;
  run_turn(checkout, paths)
}

fn run_turn(checkout: &Checkout, paths: Vec<PathBuf>) -> Result<(), Failure> {
  let Ok(turn) = Audit::initialize(&(), None);

  match Audit::run_effects(
    turn,
    3,
    &mut (checkout, paths),
    |(held, changes), effect| match effect {
      Effect::Prepare => Reply::Prepared(prepare(held, changes)),
      Effect::Baseline(packages) => Reply::Baseline(baseline(held, &packages)),
      Effect::Compare(head, report) => Reply::Compared(compare(held, &head, report)),
    },
  ) {
    Ok(State::Finished(result)) => result,
    Ok(State::Preparing | State::BuildingBaseline(_) | State::Comparing)
    | Err(SingleTransition { .. }) => Err(Box::new(io::Error::other(
      "the Explicit Rust audit did not finish",
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::{Failure, HostServices};
  use serde_json::json;

  #[test]
  fn host_service_configuration_keeps_tests_separate() -> Result<(), Failure> {
    let mut limits = HostServices::default();
    limits.declare("new", &json!(null))?;
    limits.declare("portable", &json!({ "console": { "portable": true } }))?;
    limits.declare("pure", &json!({ "console": { "host-services": [] } }))?;
    let provider = json!({ "console": {
      "host-services": ["Clock"], "test-host-services": ["FileSystem"]
    } });
    limits.declare("provider", &provider)?;
    assert_eq!(limits.portable, ["portable"]);
    assert_eq!(
      limits.entries,
      [
        r#""new" = [[],[]]"#,
        r#""portable" = [[],[]]"#,
        r#""pure" = [[],[]]"#,
        r#""provider" = [["Clock"],["FileSystem"]]"#,
      ]
    );
    Ok(())
  }

  #[test]
  fn malformed_or_unscoped_test_services_are_rejected() {
    for declaration in [
      json!({ "test-host-services": ["Process"] }),
      json!({ "host-services": "Clock" }),
      json!({ "host-services": ["Clok"] }),
      json!({ "host-services": [], "test-host-services": [1] }),
    ] {
      let mut limits = HostServices::default();
      let result = limits.declare("bad", &json!({ "console": declaration }));
      assert!(matches!(result, Err(fault) if fault.is::<serde_json::Error>()));
      assert!(limits.entries.is_empty());
      assert!(limits.portable.is_empty());
    }
  }
}
