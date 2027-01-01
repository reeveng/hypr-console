//! `cargo x`: the tasks, run.
//!
//! Everything here is an edge -- git asked, `cargo metadata` read, a file
//! read to see whether it walks out of its crate, a step started and waited
//! for. What any of it means is decided in the library. Every step runs in a
//! control group of its own, the way `just alone` ran it, so what a run starts
//! at whatever depth is stopped with it rather than found weeks later.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use cargo_metadata::DependencyKind;
use console_core_arguments::CommandLine;
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::Stored;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Installed, Program, installed};
use console_core_never::Never;
use console_development_tasks::reached::{
  self, Affected, Change, Dependency, Kind, LOCK, MANIFEST, Member, Package, Scope,
};
use console_development_tasks::ready::{
  Before, Checkout, Ready, ReadyEffect, ReadyEvent, Run, Step, Tree, TreeId,
};
use console_development_tasks::task::{self, Suite, Task};
use console_operating_system::program_lifetime::alongside;
use console_operating_system::program_runtime::{self, Clock, Interpreter};
use console_operating_system::systemd::LocalSystemd;
use console_operating_system::systemd::{Scopes, nothing_left_in, scopes};
use console_program_contract::{Event, Exit};

mod guest;

const MOST: &str = "MemoryHigh=32G";

const THREADS: &str = "TasksMax=8192";

const ARCHITECTURE: &str = "target/architecture";

const FACTS: &str = "target/architecture/facts";

const CHECKED: &str = "target/architecture/dylint/target";

const MAP_SOURCE: &str = "docs/architecture/map.dot";

const MAP_PICTURE: &str = "docs/architecture/map.svg";

const PASSED: &str = "console-ready";

const KERNEL: &str = "console-kernel";
const UEFI_KERNEL: &str = "console-operating-system-unified-extensible-firmware-interface";

const FIRMWARE: &str = "x86_64-unknown-uefi";

const WALKS_OUT: &str = "../..";

enum TaskError {
  Unstarted(String, io::Error),
  Failed(String),
  Unread(String),
  Workspace(WorkspaceError),
  Ready(String),
  Test(String),
}

enum WorkspaceError {
  Metadata(String),
  NoRoot(String),
  Unwritten(String),
  NoToolchain,
}

impl fmt::Display for TaskError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      TaskError::Unstarted(what, why) => write!(to, "could not start {what}: {why}"),
      TaskError::Failed(what) => write!(to, "{what} did not pass"),
      TaskError::Unread(what) => write!(to, "could not read what {what} answered"),
      TaskError::Ready(why) | TaskError::Test(why) => to.write_str(why),
      TaskError::Workspace(fault) => fault.fmt(to),
    }
  }
}

impl fmt::Display for WorkspaceError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Metadata(why) => {
        write!(to, "cargo metadata said something this cannot read: {why}")
      }
      Self::NoRoot(why) => write!(to, "not inside this tree: {why}"),
      Self::Unwritten(why) => write!(to, "the pass could not be written down: {why}"),
      Self::NoToolchain => write!(
        to,
        "rustup is not on PATH, and the lint suite asks it which toolchain it is"
      ),
    }
  }
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let line = match console_core_arguments::read_with::<Task, String>(&task::COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let ran = run(&line);

  match ran {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("cargo x: {fault}");

      ExitCode::FAILURE
    }
  }
}

fn run(line: &CommandLine<Task>) -> Result<(), TaskError> {
  let Ok(named) = line.subcommand();
  let Ok(rest) = line.operands();

  match named {
    None | Some(Task::Help) => {
      let Ok(said) = task::help();
      println!("{said}");
      Ok(())
    }
    Some(Task::Solutions) => solutions(rest),
    Some(Task::Test | Task::Ready | Task::Reached) => workspace_task(named, rest),
    Some(Task::GuestTest) => guest::run(rest).map_err(|fault| TaskError::Test(fault.to_string())),
    Some(Task::Map | Task::Rules | Task::Alone) => tool_task(named, rest),
  }
}

fn solutions(rest: &[String]) -> Result<(), TaskError> {
  let guide = console_development_tasks::solutions::lookup(rest)
    .map_err(|fault| TaskError::Test(fault.to_string()))?;
  println!("{guide}");
  Ok(())
}

fn workspace_task(named: Option<Task>, rest: &[String]) -> Result<(), TaskError> {
  let root = workspace_root()?;

  match named {
    Some(Task::Test) => test_run(rest).and_then(|run| ready(&root, &run)),
    Some(Task::Ready) => ready(&root, &Run::Deploy),
    Some(Task::Reached) => print_scope(&root, rest.first().cloned()),
    None
    | Some(
      Task::Map | Task::Rules | Task::Alone | Task::Solutions | Task::Help | Task::GuestTest,
    ) => Err(TaskError::Test(String::from("expected a workspace task"))),
  }
}

fn print_scope(root: &Path, since: Option<String>) -> Result<(), TaskError> {
  let scope = reached_since(root, since)?;
  let Ok(flags) = scope.flags();
  println!("{}", flags.join(" "));
  Ok(())
}

fn tool_task(named: Option<Task>, rest: &[String]) -> Result<(), TaskError> {
  match named {
    Some(Task::Map) => map_scope(rest),
    Some(Task::Rules) => run_rules(rest),
    Some(Task::Alone) => alone(rest, &[]),
    None
    | Some(
      Task::Test | Task::Ready | Task::Reached | Task::Solutions | Task::Help | Task::GuestTest,
    ) => Err(TaskError::Test(String::from("expected a tool task"))),
  }
}

fn run_rules(rest: &[String]) -> Result<(), TaskError> {
  match rest {
    [] => {
      let Ok(flags) = Scope::Workspace.flags();
      rules(&flags)
    }
    [_, ..] => rules(rest),
  }
}

fn map_scope(rest: &[String]) -> Result<(), TaskError> {
  match rest {
    [] => workspace_root().and_then(|root| map(&root)),
    [scope] => match scope.as_str() {
      "operating-system" => cargo(&[
        "run",
        "--quiet",
        "--locked",
        "--bin",
        "console-architecture",
        "--",
        "--operating-system",
      ]),
      _ => Err(TaskError::Test(String::from(
        "usage: just map [operating-system]",
      ))),
    },
    [_, _, ..] => Err(TaskError::Test(String::from(
      "usage: just map [operating-system]",
    ))),
  }
}

fn workspace_root() -> Result<PathBuf, TaskError> {
  console_repository::LocalFiles::run(console_repository::root())
    .map_err(|why| TaskError::Workspace(WorkspaceError::NoRoot(why.to_string())))
}

fn alone(words: &[String], environment: &[(&str, &str)]) -> Result<(), TaskError> {
  let unit = format!("console-run-{}", std::process::id());
  let Ok(available) = LocalSystemd::run(scopes());
  let wrapped: Vec<String> = match available {
    Scopes::Available => {
      let Ok(said) = Program::SystemdRun.words(
        [
          "--user",
          "--scope",
          "--quiet",
          &format!("--unit={unit}"),
          "-p",
          MOST,
          "-p",
          THREADS,
          "--",
        ]
        .into_iter()
        .map(str::to_string)
        .chain(words.iter().cloned())
        .collect(),
      );

      said
    }
    Scopes::Unavailable => {
      eprintln!("no user manager here, so this run is not in a group of its own");

      words.to_vec()
    }
  };
  let ran = started(&wrapped, environment);
  let Ok(()) = LocalSystemd::run(nothing_left_in(&unit));

  ran
}

fn started(words: &[String], environment: &[(&str, &str)]) -> Result<(), TaskError> {
  let said = words.join(" ");
  let (program, rest) = words
    .split_first()
    .ok_or_else(|| TaskError::Failed(said.clone()))?;
  let Ok(mut command) = console_device_external_programs::command_for(program);

  command.args(rest).envs(environment.iter().copied());

  let began = console_operating_system::Effect::run(alongside(), &mut command);
  let mut running = began.map_err(|why| TaskError::Unstarted(said.clone(), why))?;
  let waited = console_operating_system_waiting::clock::LiveClock::run(running.wait());
  let status = waited.map_err(|why| TaskError::Unstarted(said.clone(), why))?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(TaskError::Failed(said)),
  }
}

fn cargo(arguments: &[&str]) -> Result<(), TaskError> {
  let Ok(words) =
    Program::Cargo.words(arguments.iter().map(|word| (*word).to_string()).collect());

  alone(&words, &[])
}

fn cargo_over(arguments: &[&str], scope: &Scope, after: &[&str]) -> Result<(), TaskError> {
  let Ok(flags) = scope.flags();
  let Ok(words) = Program::Cargo.words(
    arguments
      .iter()
      .map(|word| (*word).to_string())
      .chain(flags)
      .chain(after.iter().map(|word| (*word).to_string()))
      .collect(),
  );

  alone(&words, &[])
}

fn answer(program: Program, arguments: &[&str]) -> Result<String, TaskError> {
  let Ok(mut asking) = program.command();
  let Ok(name) = program.name();
  let said = format!("{name} {}", arguments.join(" "));
  asking.args(arguments);
  let output = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut asking,
  )
  .map_err(|why| TaskError::Unstarted(said.clone(), why))?;

  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout).map_err(|_not_text| TaskError::Unread(said)),
    Some(_) | None => Err(TaskError::Failed(said)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
  Yes,
  No,
}

fn asked(program: Program, arguments: &[&str]) -> Result<Reply, TaskError> {
  let Ok(mut asking) = program.command();
  asking
    .args(arguments)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut asking)
      .map_err(|why| TaskError::Unstarted(arguments.join(" "), why))?;

  Ok(match status.code() {
    Some(0) => Reply::Yes,
    Some(_) | None => Reply::No,
  })
}

fn test_run(arguments: &[String]) -> Result<Run, TaskError> {
  match arguments {
    [] => Ok(Run::Tests(task::QUICK.to_vec())),
    [suite, name] => {
      let Ok(selected) = Suite::from_word(suite);
      panel_test(selected, name)
    }
    [name] => named_tests(name),
    _ => invalid_test_selection(),
  }
}

fn panel_test(suite: Option<Suite>, name: &str) -> Result<Run, TaskError> {
  match (suite, name) {
    (Some(Suite::Panels), "") => Ok(Run::Tests(vec![Suite::Panels])),
    (Some(Suite::Panels), _) => Ok(Run::PanelTest(String::from(name))),
    (Some(_) | None, _) => invalid_test_selection(),
  }
}

fn named_tests(name: &str) -> Result<Run, TaskError> {
  match name {
    "quick" => Ok(Run::Tests(task::QUICK.to_vec())),
    "e2e" => Ok(Run::Tests(task::E2E.to_vec())),
    "all" => Ok(Run::Tests(Suite::VARIANTS.to_vec())),
    word => single_test(word),
  }
}

fn single_test(word: &str) -> Result<Run, TaskError> {
  let Ok(selected) = Suite::from_word(word);

  match selected {
    Some(suite) => Ok(Run::Tests(vec![suite])),
    None => invalid_test_selection(),
  }
}

fn invalid_test_selection<T>() -> Result<T, TaskError> {
  let choices: Vec<&str> = Suite::VARIANTS
    .iter()
    .map(|suite| {
      let Ok(word) = suite.word();
      word
    })
    .collect();

  Err(TaskError::Test(format!(
    "expected quick, all, e2e, or one of {}",
    choices.join(", ")
  )))
}

fn tree_identity() -> Result<TreeId, TaskError> {
  let now = answer(Program::Git, &["rev-parse", "HEAD^{tree}"])?;
  let revision = answer(Program::Just, &["_ready-key"])?;
  let rules = u64::from_str_radix(revision.trim(), 16)
    .map_err(|_| TaskError::Unread(String::from("the shared lint revision")))?;

  Ok(TreeId {
    git: now.trim().to_string(),
    rules,
  })
}

fn tree_state() -> Result<Checkout, TaskError> {
  let tree_id = tree_identity()?;
  let loose = answer(Program::Git, &["status", "--porcelain"])?;
  let tree = match loose.trim().as_bytes() {
    [] => Tree::Committed,
    [_, ..] => Tree::Loose,
  };

  Ok(Checkout { tree_id, tree })
}

fn passed_at(rules: u64) -> Result<PathBuf, TaskError> {
  let common = answer(Program::Git, &["rev-parse", "--git-common-dir"])?;

  Ok(
    Path::new(common.trim())
      .join(PASSED)
      .with_extension(format!("{rules:016x}")),
  )
}

fn ready(root: &Path, run: &Run) -> Result<(), TaskError> {
  let completed = console_operating_system::Effect::run(
    program_runtime::execute::<Ready, _>("cargo x", run),
    &mut ReadyInterpreter { root },
  )
  .map_err(|fault| TaskError::Ready(fault.to_string()))?;

  match completed.exit {
    Exit::Success => Ok(()),
    Exit::Failure(fault) => Err(TaskError::Ready(fault)),
  }
}

struct ReadyInterpreter<'a> {
  root: &'a Path,
}

impl Interpreter for ReadyInterpreter<'_> {
  type Event = ReadyEvent;
  type Effect = ReadyEffect;
  type Error = Never;

  fn interpret(
    &mut self,
    effect: &ReadyEffect,
    _clock: &Clock,
  ) -> Result<Vec<Event<ReadyEvent>>, Never> {
    let reply = match self.perform(effect) {
      Ok(reply) => reply,
      Err(fault) => ReadyEvent::Failed(fault.to_string()),
    };

    Ok(vec![Event::Custom(reply)])
  }
}

impl ReadyInterpreter<'_> {
  fn perform(&self, effect: &ReadyEffect) -> Result<ReadyEvent, TaskError> {
    match effect {
      ReadyEffect::Inspect => inspect_ready(),
      ReadyEffect::FindScope(since) => {
        reached_since(self.root, since.clone()).map(ReadyEvent::ScopeFound)
      }
      ReadyEffect::Check(step) => Ok(ReadyEvent::Checked {
        step: step.clone(),
        result: ask(self.root, step).map_err(|fault| fault.to_string()),
      }),
      ReadyEffect::RecheckTree => tree_state().map(ReadyEvent::TreeRechecked),
      ReadyEffect::RecordPass { path, tree_id } => LocalFiles::run(
        console_operating_system_atomic_writes::whole(path, format!("{tree_id}\n").as_bytes()),
      )
      .map_err(|why| TaskError::Workspace(WorkspaceError::Unwritten(why.to_string())))
      .map(|()| ReadyEvent::PassRecorded),
    }
  }
}

fn inspect_ready() -> Result<ReadyEvent, TaskError> {
  let checkout = tree_state()?;
  let pass_file = passed_at(checkout.tree_id.rules)?;
  let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(&pass_file));
  let last_pass = match held {
    Stored::Text(said) => Some(said),
    Stored::Absent => None,
    Stored::Failed(why) => {
      return Err(TaskError::Unread(format!("{}: {why}", pass_file.display())));
    }
  };

  Ok(ReadyEvent::Inspected {
    before: Before {
      checkout,
      pass_file,
    },
    last_pass,
  })
}

fn ask(root: &Path, step: &Step) -> Result<(), TaskError> {
  match step {
    Step::RetiredWords => cargo(&[
      "run",
      "--quiet",
      "--release",
      "--manifest-path",
      "tools/rename-words/Cargo.toml",
      "--",
      "check",
    ]),
    Step::Test(suite) => nix_test(root, *suite, None),
    Step::PanelTest(name) => nix_test(root, Suite::Panels, Some(name)),
    Step::Clippy(scope) => cargo_over(
      &["clippy", "--quiet", "--locked"],
      scope,
      &["--all-targets", "--all-features", "--", "-D", "warnings"],
    ),
    Step::Rules(scope) => {
      let Ok(arguments) = ready_rule_arguments(scope);
      let Ok(words) = Program::Just.words(arguments);

      alone(&words, &[])
    }
  }
}

fn ready_rule_arguments(scope: &Scope) -> Result<Vec<String>, Never> {
  let mut arguments = vec![String::from("_ready-rules")];

  match scope {
    Scope::Workspace => {}
    Scope::Packages(packages) => {
      for package in packages {
        arguments.push(String::from("--package"));
        arguments.push(package.clone());
      }
    }
  }

  Ok(arguments)
}

fn nix_test(root: &Path, suite: Suite, panel: Option<&str>) -> Result<(), TaskError> {
  let Ok(name) = suite.word();
  let file = root.join("nix/test-checks.nix");
  let Ok(mut command) =
    console_package_manager::user::build_test(console_package_manager::user::TestBuild {
      file: &file,
      attribute: name,
      panel_filter: panel,
    });

  match suite {
    Suite::Integration => {
      let history = manifest_history(root)?;
      command.args(["--argstr", "manifestHistory"]).arg(history);
    }
    Suite::Unit
    | Suite::Architecture
    | Suite::Vocabulary
    | Suite::Rasterizer
    | Suite::NightLight
    | Suite::KernelGpuChecksums
    | Suite::SystemGpuCompute
    | Suite::Desktop
    | Suite::Panels
    | Suite::Live
    | Suite::Wayland
    | Suite::Media
    | Suite::Chromium
    | Suite::Browser
    | Suite::Servo => {}
  }

  guest::checked(&mut command).map_err(|fault| TaskError::Test(fault.to_string()))
}

fn manifest_history(root: &Path) -> Result<PathBuf, TaskError> {
  let commits = answer(
    Program::Git,
    &[
      "log",
      "--reverse",
      "--format=%H %ct",
      "HEAD",
      "--",
      "desktop.conf",
      "machines.conf",
    ],
  )?;
  let mut stream = String::new();

  for line in commits.lines() {
    append_commit(&mut stream, line)?;
  }

  let fixture = root.join("target/console-test-manifests.import");
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &fixture,
    stream.as_bytes(),
  ))
  .map_err(|fault| TaskError::Test(fault.to_string()))?;

  Ok(fixture)
}

fn append_commit(stream: &mut String, line: &str) -> Result<(), TaskError> {
  let (revision, timestamp) = line
    .split_once(' ')
    .ok_or_else(|| TaskError::Unread(String::from("git log")))?;
  let timestamp_seconds = timestamp
    .parse::<u64>()
    .map_err(|_| TaskError::Unread(String::from("manifest timestamp")))?;
  let paths = answer(
    Program::Git,
    &[
      "ls-tree",
      "--name-only",
      revision,
      "--",
      "desktop.conf",
      "machines.conf",
    ],
  )?;

  stream.push_str(&format!(
      "commit refs/heads/manifests\ncommitter Test <test@example.invalid> {timestamp_seconds} +0000\ndata 0\n\ndeleteall\n"
    ));

  for name in paths.lines() {
    let contents = answer(Program::Git, &["show", &format!("{revision}:{name}")])?;
    stream.push_str(&format!(
      "M 100644 inline {name}\ndata {}\n{contents}\n",
      contents.len()
    ));
  }

  stream.push('\n');
  Ok(())
}

fn toolchain() -> Result<(), TaskError> {
  let Ok(name) = Program::Rustup.name();
  let Ok(found) = LocalPrograms::run(installed(name));

  match found {
    Installed::Yes => Ok(()),
    Installed::No => Err(TaskError::Workspace(WorkspaceError::NoToolchain)),
  }
}

fn rules(flags: &[String]) -> Result<(), TaskError> {
  toolchain()?;

  let metadata = answer(
    Program::Cargo,
    &[
      "metadata",
      "--no-deps",
      "--offline",
      "--locked",
      "--format-version",
      "1",
      "--manifest-path",
      "tools/explicit-rust/Cargo.toml",
    ],
  )?;
  let libraries = console_development_tasks::rules::libraries(&metadata).map_err(|why| {
    TaskError::Workspace(WorkspaceError::Metadata(format!(
      "the lint workspace: {why:?}"
    )))
  })?;
  let Ok(selection) = console_development_tasks::rules::selection(&libraries);

  println!(
    "rules: requiring all {} named lint libraries",
    libraries.len()
  );

  let Ok(words) = Program::Cargo.words(
    ["dylint"]
      .into_iter()
      .map(str::to_string)
      .chain(selection.iter().cloned())
      .chain(
        flags
          .iter()
          .reject(|flag| flag.as_str() != "--no-deps")
          .cloned(),
      )
      .chain(
        ["--", "--locked", "--all-targets", "--all-features"]
          .into_iter()
          .map(str::to_string),
      )
      .chain(
        flags
          .iter()
          .reject(|flag| flag.as_str() == "--no-deps")
          .cloned(),
      )
      .collect(),
  );

  alone(&words, &[])?;

  firmware_rules(flags, selection)
}

fn firmware_rules(flags: &[String], selection: Vec<String>) -> Result<(), TaskError> {
  let firmware = flags
    .iter()
    .find(|flag| matches!(flag.as_str(), "--workspace" | KERNEL | UEFI_KERNEL));

  match firmware {
    Some(_asked) => {
      let words_2: Vec<String> = ["dylint"]
        .into_iter()
        .map(str::to_string)
        .chain(selection)
        .chain(
          flags
            .iter()
            .reject(|flag| flag.as_str() != "--no-deps")
            .cloned(),
        )
        .chain(
          [
            "--",
            "--locked",
            "-p",
            KERNEL,
            "-p",
            UEFI_KERNEL,
            "--target",
            FIRMWARE,
          ]
          .into_iter()
          .map(str::to_string),
        )
        .collect();
      let handed: Vec<&str> = words_2.iter().map(String::as_str).collect();

      cargo(&handed)
    }
    None => Ok(()),
  }
}

fn map(root: &Path) -> Result<(), TaskError> {
  toolchain()?;

  let kept = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(FACTS),
  );

  match kept {
    Ok(_facts) => {}
    Err(_none_kept) => checked_from_nothing()?,
  }

  draw_map(root)
}

fn draw_map(root: &Path) -> Result<(), TaskError> {
  let facts = root.join(FACTS).display().to_string();
  let Ok(dylint) = Program::Cargo.words(
    [
      "dylint",
      "--quiet",
      "--path",
      "tools/explicit-rust",
      "--pattern",
      "architecture_facts",
      "--",
      "--quiet",
      "--locked",
      "--workspace",
      "--lib",
      "--bins",
      "--all-features",
    ]
    .into_iter()
    .map(str::to_string)
    .collect(),
  );

  alone(
    &dylint,
    &[
      ("CARGO_TARGET_DIR", ARCHITECTURE),
      ("CONSOLE_ARCHITECTURE_FACTS", &facts),
    ],
  )?;
  cargo(&[
    "run",
    "--quiet",
    "--locked",
    "--bin",
    "console-architecture",
    "--",
    &facts,
  ])?;

  let drawn = asked(Program::Dot, &["-Tsvg", MAP_SOURCE, "-o", MAP_PICTURE])?;

  match drawn {
    Reply::Yes => Ok(()),
    Reply::No => {
      eprintln!("map: dot would not draw, so {MAP_PICTURE} is as it was");

      Ok(())
    }
  }
}

fn checked_from_nothing() -> Result<(), TaskError> {
  let checked: Vec<PathBuf> = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(CHECKED),
  ) {
    Ok(entries) => entries
      .flatten()
      .flat_map(|entry| {
        let Ok(found) = checked_directory(entry);
        found
      })
      .collect(),
    Err(_absent) => Vec::new(),
  };

  for target in checked {
    let at = target.display().to_string();

    cargo(&["clean", "--quiet", "--workspace", "--target-dir", &at])?;
  }

  Ok(())
}

fn checked_directory(
  entry: console_operating_system_atomic_writes::filesystem::DirectoryEntry,
) -> Result<Option<PathBuf>, Never> {
  Ok(match entry.file_type() {
    Ok(kind) => match DirectoryKind::from(kind.is_dir()) {
      DirectoryKind::Directory => Some(entry.path()),
      DirectoryKind::Other => None,
    },
    Err(_unreadable) => None,
  })
}

fn reached_since(root: &Path, since: Option<String>) -> Result<Scope, TaskError> {
  let revision = match since {
    Some(previous) => previous,
    None => return Ok(Scope::Workspace),
  };
  let held = asked(
    Program::Git,
    &["cat-file", "-e", &format!("{revision}^{{tree}}")],
  )?;

  match held {
    Reply::Yes => scope_for_revision(root, &revision),
    Reply::No => Ok(Scope::Workspace),
  }
}

fn changed_paths(revision: &str) -> Result<Vec<String>, TaskError> {
  let now = answer(Program::Git, &["rev-parse", "HEAD^{tree}"])?;
  let between = answer(Program::Git, &["diff", "--name-only", revision, now.trim()])?;
  let uncommitted = answer(Program::Git, &["diff", "--name-only", "HEAD"])?;
  let untracked = answer(
    Program::Git,
    &["ls-files", "--others", "--exclude-standard"],
  )?;
  let changed: Vec<String> = between
    .lines()
    .chain(uncommitted.lines())
    .chain(untracked.lines())
    .map(str::to_string)
    .collect();
  Ok(changed)
}

fn scope_for_revision(root: &Path, revision: &str) -> Result<Scope, TaskError> {
  let changed = changed_paths(revision)?;
  let packages = metadata(root)?;
  let built_from = affected_by_what_every_crate_is_built_from(revision, &changed, &packages)?;
  let Ok(walking) = walking_out(root, &packages);
  let Ok(readers) = reached::readers(&packages, &walking);
  let Ok(scope) = reached::reached(&changed, &packages, &readers, &built_from);

  Ok(scope)
}

fn changed_file(
  since: &str,
  file: &Path,
  changed: &[String],
  affected: impl FnOnce(Change<&str>) -> Result<Affected, Never>,
) -> Result<Affected, TaskError> {
  let name = match changed.iter().find(|path| Path::new(path) == file) {
    Some(name) => name,
    None => {
      let Ok(none) = Affected::none();
      return Ok(none);
    }
  };

  let before = from_history(&format!("{since}:{name}"))?;
  let after = on_disk(name)?;
  let Ok(result) = affected(Change {
    before: &before,
    after: &after,
  });

  Ok(result)
}

fn affected_by_what_every_crate_is_built_from(
  since: &str,
  changed: &[String],
  packages: &[Package],
) -> Result<Affected, TaskError> {
  let lock = changed_file(since, Path::new(LOCK), changed, reached::affected_by_lock)?;
  let manifest = changed_file(since, Path::new(MANIFEST), changed, |change| {
    reached::affected_by_manifest(change, packages)
  })?;
  let Ok(both) = lock.and(manifest);

  Ok(both)
}

fn from_history(at: &str) -> Result<String, TaskError> {
  let asked = answer(Program::Git, &["show", at]);

  match asked {
    Ok(said) => Ok(said),
    Err(TaskError::Failed(_not_in_that_tree)) => Ok(String::new()),
    Err(fault) => Err(fault),
  }
}

fn on_disk(file: &str) -> Result<String, TaskError> {
  let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(Path::new(file)));

  match held {
    Stored::Text(said) => Ok(said),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(why) => Err(TaskError::Unread(format!("{file}: {why}"))),
  }
}

fn walking_out(root: &Path, packages: &[Package]) -> Result<BTreeSet<String>, Never> {
  Ok(packages
        .iter()
        .reject(|package| package.member != Member::Yes)
        .flat_map(|package| {
            let folder = root.join(&package.directory);
            let Ok(sources) = console_operating_system_directory_listing::LocalDirectories::run(console_operating_system_directory_listing::files(&folder.join("src")));
            let Ok(tests) = console_operating_system_directory_listing::LocalDirectories::run(console_operating_system_directory_listing::files(&folder.join("tests")));

            sources
                .into_iter()
                .chain(tests)
                .chain(std::iter::once(folder.join("build.rs")))
                .map(|file| (package.directory.clone(), file))
                .collect::<Vec<(String, PathBuf)>>()
        })
        .reject(|(_folder, file)| {
            let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(file));

            !match held {
                Stored::Text(said) => said.contains(WALKS_OUT),
                Stored::Absent => false,
                Stored::Failed(_unread) => false,
            }
        })
        .map(|(folder, _file)| folder)
        .collect())
}

fn metadata(root: &Path) -> Result<Vec<Package>, TaskError> {
  let said = answer(
    Program::Cargo,
    &["metadata", "--format-version", "1", "--offline", "--locked"],
  )?;
  let read = console_development_tasks::rules::read_metadata(&said)
    .map_err(|why| TaskError::Workspace(WorkspaceError::Metadata(format!("{why:?}"))))?;
  let members: BTreeSet<_> = read.workspace_members.into_iter().collect();

  Ok(
    read
      .packages
      .into_iter()
      .reject(|entry| entry.source.is_some())
      .flat_map(|entry| {
        let Ok(found) = package(entry, root, &members);

        found
      })
      .collect(),
  )
}

fn package(
  read: cargo_metadata::Package,
  root: &Path,
  members: &BTreeSet<cargo_metadata::PackageId>,
) -> Result<Option<Package>, Never> {
  let folder = match read.manifest_path.as_std_path().parent() {
    Some(folder) => folder,
    None => return Ok(None),
  };
  let Ok(directory) = package_directory(folder, root);
  let member = members.get(&read.id).map_or(Member::No, |_| Member::Yes);

  Ok(directory.map(|under_root| {
    Package {
      name: read.name.to_string(),
      directory: under_root.to_string(),
      member,
      dependencies: read
        .dependencies
        .into_iter()
        .reject(|needed| needed.path.is_none())
        .map(|needed| {
          let kind = match needed.kind {
            DependencyKind::Development => Kind::Development,
            DependencyKind::Normal | DependencyKind::Build | DependencyKind::Unknown => {
              Kind::Normal
            }
          };

          Dependency {
            name: needed.name.to_string(),
            kind,
          }
        })
        .collect(),
    }
  }))
}

enum DirectoryKind {
  Directory,
  Other,
}

fn package_directory<'a>(folder: &'a Path, root: &Path) -> Result<Option<&'a str>, Never> {
  let relative = match folder.strip_prefix(root) {
    Ok(path) => path,
    Err(_outside_checkout) => return Ok(None),
  };
  let mut components = relative.components();

  match components.next() {
    Some(Component::Normal(_)) => Ok(
      components
        .all(|part| matches!(part, Component::Normal(_)))
        .then_some(relative)
        .and_then(Path::to_str),
    ),
    Some(_) | None => Ok(None),
  }
}

impl ::core::convert::From<bool> for DirectoryKind {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Directory,
      false => Self::Other,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn shared_gate_receives_the_reached_packages_as_separate_arguments() {
    let packages = BTreeSet::from(["console-a".to_string(), "console-b".to_string()]);
    let Ok(selected) = ready_rule_arguments(&Scope::Packages(packages));
    let Ok(all) = ready_rule_arguments(&Scope::Workspace);

    assert_eq!(
      selected,
      [
        "_ready-rules",
        "--package",
        "console-a",
        "--package",
        "console-b"
      ]
    );
    assert_eq!(all, ["_ready-rules"]);
  }

  #[test]
  fn only_panel_tests_accept_a_second_argument() {
    let pick = ["e2e-panels", "keyboard"].map(String::from);
    assert!(matches!(test_run(&pick),Ok(Run::PanelTest(name)) if name=="keyboard"));
    let whole = ["e2e-panels", ""].map(String::from);
    assert!(matches!(test_run(&whole),Ok(Run::Tests(tests)) if tests==[Suite::Panels]));
    assert!(matches!(
      test_run(&["unit", "other"].map(String::from)),
      Err(TaskError::Test(_))
    ));
    assert!(matches!(
      test_run(&["unknown"].map(String::from)),
      Err(TaskError::Test(_))
    ));
  }

  #[test]
  fn package_directories_must_be_nested_and_inside_the_checkout() {
    let root = Path::new("/checkout");
    let Ok(path) = package_directory(Path::new("/checkout/crates/example"), root);
    assert_eq!(path, Some("crates/example"));

    for rejected in [
      "/checkout",
      "/checkout/../elsewhere",
      "/checkout/crates/../outside",
      "/other",
    ] {
      let Ok(outside) = package_directory(Path::new(rejected), root);
      assert_eq!(outside, None);
    }
  }
}
