use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufReader};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use cargo_metadata::{Message, MetadataCommand, TargetKind};
use console_concurrency::{Cores, for_each};
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::{Unwritten, whole_without_overwriting};
use console_core_external_programs::Program;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition, effect_services};

type Failure = Box<dyn std::error::Error + Send + Sync>;
const HELP: &str = "parser-fuzz [--runs COUNT] [--asan] [--build-dir PATH] [TARGET ...]";
const COVERAGE: [&str; 5] = [
  "-Cpasses=sancov-module",
  "-Cllvm-args=-sanitizer-coverage-level=4",
  "-Cllvm-args=-sanitizer-coverage-inline-8bit-counters",
  "-Cllvm-args=-sanitizer-coverage-pc-table",
  "-Cllvm-args=-sanitizer-coverage-trace-compares",
];

fn main() -> ExitCode {
  let words: Vec<_> = env::args_os().skip(1).collect();

  match words
    .iter()
    .find(|word| matches!(word.to_str(), Some("-h" | "--help")))
  {
    Some(_help) => {
      println!("{HELP}");

      return ExitCode::SUCCESS;
    }
    None => {}
  }

  match run(words) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("parser-fuzz: {fault}");
      ExitCode::FAILURE
    }
  }
}

struct Plan {
  root: PathBuf,
  suite: PathBuf,
  build: PathBuf,
  runs: NonZeroU32,
  sanitizer: Sanitizer,
  names: Vec<String>,
}

#[derive(Clone, Copy)]
enum Sanitizer {
  Coverage,
  Address,
}

enum Next {
  Option,
  RunCount,
  BuildDirectory,
}

struct Selection {
  runs: NonZeroU32,
  sanitizer: Sanitizer,
  directory: Option<PathBuf>,
  targets: Vec<String>,
}

fn parse(words: Vec<OsString>) -> Result<Selection, Failure> {
  let mut request = Selection {
    runs: NonZeroU32::MIN.within_limits_add(127),
    sanitizer: Sanitizer::Coverage,
    directory: None,
    targets: Vec::new(),
  };
  let mut next = Next::Option;

  for word in words {
    next = match next {
      Next::RunCount => {
        let text = word
          .to_str()
          .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let count = run_count(text)?;
        request.runs = count;

        Next::Option
      }
      Next::BuildDirectory => {
        request.directory = Some(PathBuf::from(word));

        Next::Option
      }
      Next::Option => request.option(&word)?,
    };
  }

  match next {
    Next::Option => Ok(request),
    Next::RunCount => Err(Box::new(io::Error::other(
      "--runs requires a positive integer",
    ))),
    Next::BuildDirectory => Err(Box::new(io::Error::other("--build-dir requires a path"))),
  }
}

impl Selection {
  fn option(&mut self, word: &OsStr) -> Result<Next, Failure> {
    match word.to_str() {
      Some("--runs") => Ok(Next::RunCount),
      Some("--build-dir") => Ok(Next::BuildDirectory),
      Some("--asan") => {
        self.sanitizer = Sanitizer::Address;

        Ok(Next::Option)
      }
      Some(text) => match text.split_once('=') {
        Some(("--runs", count)) => {
          let limit = run_count(count)?;
          self.runs = limit;

          Ok(Next::Option)
        }
        Some(("--build-dir", path)) => {
          self.directory = Some(PathBuf::from(path));

          Ok(Next::Option)
        }
        Some(_) | None => self.option_for_text(word, text),
      },
      None => Err(Box::new(io::Error::other(format!(
        "unknown argument {word:?}. {HELP}"
      )))),
    }
  }

  fn option_for_text(&mut self, word: &OsStr, text: &str) -> Result<Next, Failure> {
    match PrefixMatch::from(text.starts_with('-')) {
      PrefixMatch::Found => Err(Box::new(io::Error::other(format!(
        "unknown argument {word:?}. {HELP}"
      )))),
      PrefixMatch::NotFound => {
        self.targets.push(text.to_owned());

        Ok(Next::Option)
      }
    }
  }
}

fn run_count(text: &str) -> Result<NonZeroU32, io::Error> {
  text
    .parse()
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))
}

fn plan(words: Vec<OsString>) -> Result<Plan, Failure> {
  let Ok(workspace) = console_repository::LocalFiles::run(console_repository::above(Path::new(
    env!("CARGO_MANIFEST_DIR"),
  )));
  let root = workspace.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
  let suite = root.join("tools/parser-fuzz");
  let request = parse(words)?;
  let Ok(configured) = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::configured_root(),
  );
  let build = match request.directory {
    Some(path) => std::path::absolute(path)?,
    None => match configured {
      Some(scratch) => scratch.join("builds/legion-go-parser-fuzz"),
      None => root.join("target/parser-fuzz"),
    },
  };
  let names = selected(&suite, request.targets)?;

  Ok(Plan {
    root,
    suite,
    build,
    runs: request.runs,
    sanitizer: request.sanitizer,
    names,
  })
}

fn selected(suite: &Path, names: Vec<String>) -> Result<Vec<String>, Failure> {
  let metadata = MetadataCommand::new()
    .current_dir(suite)
    .no_deps()
    .other_options(vec!["--locked".to_owned()])
    .exec()?;
  let available: BTreeSet<_> = metadata
    .workspace_packages()
    .iter()
    .flat_map(|package| &package.targets)
    .reject(|target| {
      !matches!(
        (target.kind.as_slice(), target.test),
        ([TargetKind::Test], false)
      )
    })
    .map(|target| target.name.clone())
    .collect();

  (!(available.is_empty())).then_some(()).ok_or_else(|| {
    Box::new(io::Error::other(
      "Cargo metadata did not name any fuzz targets",
    ))
  })?;

  match names.as_slice() {
    [] => return Ok(available.into_iter().collect()),
    [_, ..] => {}
  }

  selected_with_available(names, &available)
}

fn selected_with_available(
  names: Vec<String>,
  available: &BTreeSet<String>,
) -> Result<Vec<String>, Failure> {
  let mut seen = BTreeSet::new();
  let mut selected = Vec::new();

  for name in names {
    let _available = available.get(&name).ok_or_else(|| {
      io::Error::other(format!(
        "unknown target {name}. Available targets: {}",
        available.iter().cloned().collect::<Vec<_>>().join(", ")
      ))
    })?;

    match TargetSelection::from(seen.insert(name.clone())) {
      TargetSelection::New => selected.push(name),
      TargetSelection::Repeated => {}
    }
  }

  Ok(selected)
}

struct Task {
  name: String,
  executable: PathBuf,
}

fn build_targets(plan: &Plan) -> Result<Vec<Task>, Failure> {
  let Ok(mut rustc) = Program::Rustc.command();
  rustc.arg("-vV").current_dir(&plan.root);
  let compiler = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut rustc,
  )?;

  let triple = build_triple(&compiler)?;
  let instrumentation = flags(plan.sanitizer)?;
  let Ok(mut command) = Program::Cargo.command();
  command
    .current_dir(&plan.root)
    .env_remove("RUSTFLAGS")
    .env("CARGO_ENCODED_RUSTFLAGS", instrumentation)
    .args(["test", "--locked", "--manifest-path"])
    .arg(plan.suite.join("Cargo.toml"))
    .arg("--target-dir")
    .arg(&plan.build)
    .args([
      "--target",
      triple,
      "--no-run",
      "--message-format=json-render-diagnostics",
    ])
    .args(plan.names.iter().flat_map(|name| ["--test", name]))
    .stdout(Stdio::piped());
  let mut cargo =
    console_program_lifetime::Effect::run(console_program_lifetime::let_go(), &mut command)?;
  let Ok(stdout) = cargo.take_stdout();
  let pipe = stdout.ok_or("Cargo stdout was not piped")?;
  let observed = executables(BufReader::new(pipe));
  build_observed(plan, &mut cargo, observed)
}

fn build_triple(compiler: &std::process::Output) -> Result<&str, Failure> {
  (compiler.status.success()).then_some(()).ok_or_else(|| {
    Box::new(io::Error::other(format!(
      "rustc -vV exited with {}",
      compiler.status
    )))
  })?;

  let version = std::str::from_utf8(&compiler.stdout)?;
  let triple = version
    .lines()
    .find_map(|line| line.strip_prefix("host: "))
    .ok_or("rustc did not report a host triple")?;
  Ok(triple)
}

fn build_observed(
  plan: &Plan,
  cargo: &mut console_program_lifetime::Detached,
  observed: Result<
    BTreeMap<String, PathBuf>,
    Box<dyn std::error::Error + std::marker::Send + std::marker::Sync>,
  >,
) -> Result<Vec<Task>, Failure> {
  let status = console_program_lifetime::LocalChildren::run(cargo.wait())?;

  (status.success()).then_some(()).ok_or_else(|| {
    Box::new(io::Error::other(format!(
      "building fuzz targets exited with {status}"
    )))
  })?;

  let mut executables = observed?;
  let mut jobs = Vec::new();

  for name in &plan.names {
    let executable = executables
      .remove(name)
      .ok_or_else(|| io::Error::other(format!("Cargo produced no executable for {name}")))?;
    jobs.push(Task {
      name: name.clone(),
      executable,
    });
  }

  Ok(jobs)
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "the fuzz launcher owns the interpretation of Cargo flag overrides in its isolated build"
  )
)]
fn compiler_flags(name: &str) -> Result<String, env::VarError> {
  match env::var(name) {
    Ok(value) => Ok(value),
    Err(env::VarError::NotPresent) => Ok(String::new()),
    Err(fault @ env::VarError::NotUnicode(_)) => Err(fault),
  }
}

fn flags(sanitizer: Sanitizer) -> Result<String, env::VarError> {
  let encoded = compiler_flags("CARGO_ENCODED_RUSTFLAGS")?;
  let spaced = compiler_flags("RUSTFLAGS")?;
  let mut flags: Vec<_> = encoded
    .split('\x1f')
    .reject(|flag| flag.is_empty())
    .collect();

  match flags.as_slice() {
    [] => flags.extend(spaced.split_whitespace()),
    [_, ..] => {}
  }

  flags.extend(COVERAGE);

  match sanitizer {
    Sanitizer::Coverage => {}
    Sanitizer::Address => flags.push("-Zsanitizer=address"),
  }

  Ok(flags.join("\x1f"))
}

fn executables(pipe: impl io::BufRead) -> Result<BTreeMap<String, PathBuf>, Failure> {
  let mut paths = BTreeMap::new();

  for parsed in Message::parse_stream(pipe) {
    let message = parsed?;
    #[cfg_attr(
      dylint_lib = "explicit016_no_wildcard_arm",
      expect(
        explicit016_no_wildcard_arm,
        reason = "Cargo metadata messages can add variants and the launcher only consumes executable artifacts"
      )
    )]
    let artifact = match message {
      Message::CompilerArtifact(artifact) => artifact,
      _ => continue,
    };

    match artifact.executable {
      Some(path) => {
        let _ = paths.insert(artifact.target.name, path.into_std_path_buf());
      }
      None => {}
    }
  }

  Ok(paths)
}

fn seed(name: &str) -> Result<Option<&'static str>, Never> {
  Ok(match name {
    "audio_metadata" | "ogg" => {
      Some("crates/console-core-audio-decoding-ogg-container/tests/fixtures/vorbis-stereo.ogg")
    }
    "epub" => Some("crates/console-core-electronic-publication-files/tests/a-short-book.epub"),
    "fonts" => Some("crates/console-core-text-layout/fonts/FiraMono-Medium.ttf"),
    "gif" => {
      Some("crates/console-core-graphics-interchange-format-files/tests/pictures/interlaced.gif")
    }
    "icc" => Some(
      "crates/console-core-international-color-consortium-profiles/assets/ProPhoto-v2-micro.icc",
    ),
    "image_headers" => Some("tools/parser-fuzz/corpus/png/basn2c16.png"),
    "jpeg" => Some(
      "crates/console-core-joint-photographic-experts-group-files/tests/pictures/progressive.jpg",
    ),
    "jpeg_2000" => Some(
      "crates/console-core-joint-photographic-experts-group-2000-files/tests/fixtures/ordinary.j2k",
    ),
    "matroska" => Some("crates/console-film-decoding/tests/films/red-then-blue.av1.mkv"),
    "mp4" => Some("crates/console-film-decoding/tests/films/dark-then-green.h264.mp4"),
    "pdf" => Some("tools/parser-fuzz/fixtures/paint.pdf"),
    "svg" => Some("tools/parser-fuzz/fixtures/paint.svg"),
    "webp" => Some("crates/console-core-webp-files/tests/pictures/alpha.webp"),
    "zip" => Some("crates/console-core-zip-files/tests/two-things.zip"),
    _ => None,
  })
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "job names come from the isolated Cargo manifest and match its declared targets"
  )
)]
fn campaign(plan: &Plan, job: &Task) -> Result<(), Failure> {
  let fixtures = plan.suite.join("corpus").join(&job.name);
  let recorded = plan.build.join("corpus").join(&job.name);
  let artifacts = plan.build.join("artifacts").join(&job.name);
  let mut prefix = campaign_prefix(plan, job, &recorded, &artifacts)?;
  prefix.push(&artifacts);
  prefix.push(OsStr::new("/"));
  let Ok(mut command) = console_core_external_programs::command_for(&job.executable);
  command
    .current_dir(&plan.suite)
    .arg(format!("-runs={}", plan.runs))
    .args(["-max_len=262144", "-timeout=5", "-rss_limit_mb=1536"])
    .arg(prefix)
    .arg(recorded);

  let fixture_directory = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(&fixtures),
  ) {
    Ok(entry) => FixtureDirectory::from(entry.is_dir()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => FixtureDirectory::Unavailable,
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Box::new(fault));
      }
    },
  };

  campaign_with_fixture_directory(job, fixtures, &mut command, fixture_directory)
}

fn campaign_prefix(
  plan: &Plan,
  job: &Task,
  recorded: &PathBuf,
  artifacts: &PathBuf,
) -> Result<OsString, Failure> {
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    recorded,
  ))?;
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    artifacts,
  ))?;

  let Ok(seed_path) = seed(&job.name);

  match seed_path {
    Some(relative) => install_seed(&plan.root, relative, recorded)?,
    None => {}
  }

  Ok(OsString::from("-artifact_prefix="))
}

fn campaign_with_fixture_directory(
  job: &Task,
  fixtures: PathBuf,
  command: &mut std::process::Command,
  fixture_directory: FixtureDirectory,
) -> Result<(), Failure> {
  match fixture_directory {
    FixtureDirectory::Available => {
      command.arg(fixtures);
    }
    FixtureDirectory::Unavailable => {}
  }

  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Box::new(io::Error::other(format!(
      "{} exited with {status}",
      job.name
    )))),
  }
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "seed paths are source-tree literals and only their final filename is joined to the corpus"
  )
)]
fn install_seed(root: &Path, relative: &str, recorded: &Path) -> Result<(), Failure> {
  let source = root.join(relative);
  let file = source
    .file_name()
    .ok_or("seed path ends without a filename")?;
  let destination = recorded.join(file);
  let bytes = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(source),
  )?;

  install_seed_with_destination(&destination, &bytes)
}

fn install_seed_with_destination(destination: &PathBuf, bytes: &[u8]) -> Result<(), Failure> {
  match LocalFiles::run(whole_without_overwriting(destination, bytes)) {
    Ok(()) => Ok(()),
    Err(Unwritten::Moving(at, fault)) => match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(Box::new(Unwritten::Moving(at, fault)))
      }
    },
    Err(fault) => Err(Box::new(fault)),
  }
}

fn campaigns(plan: &Plan, jobs: &[Task]) -> Result<(), Failure> {
  let limit = NonZeroU32::MIN.within_limits_add(1);
  let Ok(cores) = Cores::limited(limit);
  let results = for_each(cores, jobs, |job| campaign(plan, job))?;
  let failures: Vec<_> = jobs
    .iter()
    .zip(results)
    .flat_map(|(job, result)| match result {
      Ok(()) => None,
      Err(fault) => Some(format!("{}: {fault}", job.name)),
    })
    .collect();

  match failures.as_slice() {
    [] => Ok(()),
    [_, ..] => Err(Box::new(io::Error::other(format!(
      "failed fuzz targets: {}",
      failures.join(", ")
    )))),
  }
}

struct Runner;

enum State {
  Building,
  Running,
  Finished(Result<(), Failure>),
}

enum Effect {
  Build,
  Run(Vec<Task>),
}

enum Reply {
  Built(Result<Vec<Task>, Failure>),
  Ran(Result<(), Failure>),
}

effect_services! {
  Effect {
    Self::Build => [Process, FileSystem, Configuration],
    Self::Run(_) => [Process, FileSystem],
  }
}

#[doc = "Owner = the fuzz campaign owns its prepared jobs"]
#[doc = "Lifetime = 1 turn per campaign report"]
#[doc = "Cost = 1 build followed by at most one run"]
#[doc = "Failure = finish with the build or campaign error"]
#[doc = "Recovery = start another campaign with a new plan"]
#[doc = "Late events = ignore reports from an inactive phase"]
#[doc = "Authorize Initialize by campaign driver -> Build"]
#[doc = "Authorize Built by target builder -> Run"]
#[doc = "Authorize Ran by campaign runner -> none"]
impl SingleEffectMachine for Runner {
  type Input = ();
  type State = State;
  type Request = Reply;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Building,
      effect: Some(Effect::Build),
    })
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, reply) {
      (State::Building, Reply::Built(Ok(jobs))) => (State::Running, Some(Effect::Run(jobs))),
      (State::Building, Reply::Built(Err(fault))) => (State::Finished(Err(fault)), None),
      (State::Running, Reply::Ran(result)) => (State::Finished(result), None),
      (
        unchanged @ (State::Building | State::Running | State::Finished(_)),
        Reply::Built(_) | Reply::Ran(_),
      ) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn run(words: Vec<OsString>) -> Result<(), Failure> {
  let mut request = plan(words)?;
  let Ok(turn) = Runner::initialize(&(), None);
  let completed = Runner::run_effects(turn, 2, &mut request, |plan, effect| match effect {
    Effect::Build => Reply::Built(build_targets(plan)),
    Effect::Run(jobs) => Reply::Ran(campaigns(plan, &jobs)),
  });

  match completed {
    Ok(State::Finished(result)) => result,
    Ok(State::Building | State::Running) | Err(SingleTransition { .. }) => {
      Err(Box::new(io::Error::other("parser fuzzing did not finish")))
    }
  }
}

enum PrefixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for PrefixMatch {
  fn from(prefix_matches: bool) -> Self {
    match prefix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}

enum TargetSelection {
  New,
  Repeated,
}

impl From<bool> for TargetSelection {
  fn from(inserted: bool) -> Self {
    match inserted {
      true => Self::New,
      false => Self::Repeated,
    }
  }
}

enum FixtureDirectory {
  Available,
  Unavailable,
}

impl From<bool> for FixtureDirectory {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Available,
      false => Self::Unavailable,
    }
  }
}
