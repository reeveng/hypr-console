//! The desktop under one name: the machine as desktop.conf says it should be,
//! and every command that already has a console- name of its own.
//!
//!     console list      what the desktop is made of
//!     console check     where the machine has drifted from it
//!     console doctor    whether the host provides the dependencies
//!     console apply     bring the machine back to it
//!     console room      whether there is room on the disk for the next apply
//!     console save      take a file edited in place back into the source
//!     console update    the same as console-update
//!     console brightness get
//!                       the same as console-brightness get
//!
//! The manifest is the source of truth and this is only the engine that reads
//! it. Anything installed or enabled outside it is invisible here, which is the
//! point: a desktop assembled by hand is one no one can put back together.
//! The other words are forwarded: `console` starts the program that already
//! owns them, so a unit and a person at a prompt still name `console-update`.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
mod alone;
mod boots;
mod build;
mod building;
mod buttons;
mod confirmation;
use confirmation::LocalConfirmation;
mod device_command;
mod enough;
mod forward;
mod going;
mod health;
mod install;
mod installing;
mod laying;
mod machine;
mod manager;
mod migrating;
mod migration_files;
mod nix_setup;
mod packages;
mod program_staging;
mod pruning;
mod room;
mod screen;
mod service_startup;
mod snapshot;
mod units;
mod up_to_date;

use console_manifest_records::{generations, machines, manifest, modes, unapplied};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::install::User;
use building::Names;
use buttons::{CapabilitiesReport, RouterFile};
use console_core_arguments::{
  Command, Flag, Operands, Presence, Reason, Subcommand, Takes, ValidationError, read_with, usage,
};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::SingleEffectMachine;
use console_core_words::Words;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program};
use console_device_internal_programs::{InternalProgram, WALLPAPER_CONFIGURED};
use console_manifest_migrations::done::Outstanding;
use console_manifest_migrations::sweeping::Timing;
use console_operating_system::battery::LocalBattery;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::program_runtime::{Cores, for_each};
use console_operating_system_atomic_writes::{LocalFiles, Stored, filesystem};
use console_operating_system_battery::charge;
use console_operating_system_dependency_check::Invocation;
use console_operating_system_workers::{Effect, HostWorkers, Worker, Workers};
use console_package_manager::system::{self, PacmanOutput};
use console_program_terminal_progress::Progress;
use laying::{Deploy, Put};
use machine::Ran;
use manager::{Activity, Change, Enablement, LocalUnits, RestartTiming, UnitManager};
use manifest::{Manifest, Section};
use unapplied::Unapplied;
use up_to_date::UpToDate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserUnits {
  Modified,
  Unchanged,
}

impl UserUnits {
  fn after(changes: &[String]) -> Result<Self, Never> {
    Ok(
      match changes.iter().find_map(|path| path.split_once("/systemd/")) {
        Some(_) => Self::Modified,
        None => Self::Unchanged,
      },
    )
  }
}

fn reload_units(manager: &mut impl UnitManager, changes: &[String]) -> Result<(), Never> {
  let Ok(units) = UserUnits::after(changes);

  match units {
    UserUnits::Modified => {
      let Ok(_) = manager.change(Change::Reload);
    }
    UserUnits::Unchanged => {}
  }

  Ok(())
}

enum ApplyCompletion {
  Pending,
  Reported,
}

const RELEASE_ROOT: &str = console_repository::RELEASE_ROOT;

const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const OFF: &str = "\x1b[0m";

const COLUMN: u32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Action {
  #[words(word = "list", about = "what the desktop is made of")]
  List,
  #[words(
    word = "check",
    about = "where the machine has drifted from it, which is what no word does"
  )]
  Check,
  #[words(
    word = "doctor",
    about = "check host dependencies (see console doctor --help)"
  )]
  Doctor,
  #[words(word = "apply", about = "bring the machine back to it")]
  Apply,
  #[words(
    word = "room",
    about = "whether there is room on the disk for the next apply"
  )]
  Room,
  #[words(
    word = "buttons",
    about = "write the profiles again, with this device's buttons in them"
  )]
  Buttons,
  #[words(word = "health", about = "whether what the desktop runs is running")]
  Health,
  #[words(
    word = "save",
    about = "take the files at PATH, or every one edited in place, back into the source"
  )]
  Save,
  #[words(word = "migrate", about = "run what this machine has not run")]
  Migrate,
  #[words(
    word = "boot-started",
    about = "what a boot says about the newest generation as it starts"
  )]
  BootStarted,
  #[words(
    word = "boot-complete",
    about = "what a boot says about the newest generation once it is up"
  )]
  BootComplete,
  #[words(
    word = "boot-failed",
    about = "what a boot says about the newest generation when it fell over"
  )]
  BootFailed,
  #[words(word = "ordinary-root", about = "succeed when the mounted root is /@")]
  OrdinaryRoot,
  #[words(
    word = "boot-failed-on-ordinary-root",
    about = "record a failed boot when the mounted root is /@"
  )]
  BootFailedOnOrdinaryRoot,
}

impl Subcommand for Action {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Action::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Action::about(self)
  }
}

const TREE: Flag = Flag {
  spelling: "--root",
  takes: Takes::Value("PATH"),
  about: "read the desktop out of PATH rather than this machine's own",
};

const PENDING: Flag = Flag {
  spelling: "--pending",
  takes: Takes::None,
  about: "with migrate, say what has not run and run none of it",
};

const PREBUILT: Flag = Flag {
  spelling: "--prebuilt",
  takes: Takes::None,
  about: "with apply, install the programs already in target/release",
};

const SWITCH_FROM: Flag = Flag {
  spelling: "--switch-from",
  takes: Takes::Value("PATH"),
  about: "with prebuilt apply, exchange PATH and the live checkout after taking snapshots",
};

const COMMAND: Command = Command {
  name: "console",
  about: "the desktop: the machine as desktop.conf says it should be, and the commands that already have a console- name",
  flags: &[TREE, PENDING, PREBUILT, SWITCH_FROM],
  operands: Operands::Any("PATH"),
};

struct Arguments {
  action: Action,
  root: PathBuf,
  pending: Presence,
  programs: build::Programs,
  switch_from: Option<PathBuf>,
  paths: Vec<String>,
}

fn asked(words: &[String]) -> Result<Arguments, ValidationError> {
  let line = read_with::<Action, String>(&COMMAND, words)?;
  let Ok(said) = line.subcommand();
  let Ok(root) = line.value(TREE);
  let Ok(pending) = line.presence(PENDING);
  let Ok(prebuilt) = line.presence(PREBUILT);
  let Ok(switch_from) = line.value(SWITCH_FROM);
  let Ok(paths) = line.operands();
  let (action, programs) = asked_programs(&line, said, prebuilt)?;
  let switch_from_2 = asked_switch_from(&line, root, switch_from, programs)?;

  asked_line(&line, action)?;

  let Ok(selected_root) = asked_selected_root(root);

  Ok(Arguments {
    action,
    root: selected_root,
    pending,
    programs,
    switch_from: switch_from_2,
    paths: paths.to_vec(),
  })
}

fn asked_programs(
  line: &console_core_arguments::CommandLine<Action>,
  said: Option<Action>,
  prebuilt: Presence,
) -> Result<(Action, build::Programs), ValidationError> {
  let action = match said {
    Some(action) => action,
    None => Action::Check,
  };
  let programs = match (prebuilt, action) {
    (Presence::Absent, _) => build::Programs::Compile,
    (Presence::Present, Action::Apply) => build::Programs::Prebuilt,
    (Presence::Present, other) => {
      let Ok(name) = other.spelling();
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: PREBUILT.spelling,
        value: name.to_string(),
      });

      return Err(refusal);
    }
  };
  Ok((action, programs))
}

fn asked_switch_from(
  line: &console_core_arguments::CommandLine<Action>,
  root: Option<&str>,
  switch_from: Option<&str>,
  programs: build::Programs,
) -> Result<Option<PathBuf>, ValidationError> {
  Ok(match (switch_from, programs, root) {
    (None, _, _) => None,
    (Some(at), build::Programs::Prebuilt, None | Some(RELEASE_ROOT)) => Some(PathBuf::from(at)),
    (Some(at), _, _) => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: SWITCH_FROM.spelling,
        value: at.to_string(),
      });

      return Err(refusal);
    }
  })
}

fn asked_line(
  line: &console_core_arguments::CommandLine<Action>,
  action: Action,
) -> Result<(), ValidationError> {
  match action {
    Action::Doctor => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: "a manifest subcommand (run console doctor directly)",
        value: "doctor".to_owned(),
      });
      return Err(refusal);
    }
    Action::Save => {}
    Action::List
    | Action::Check
    | Action::Apply
    | Action::Room
    | Action::Buttons
    | Action::Health
    | Action::Migrate
    | Action::BootStarted
    | Action::BootComplete
    | Action::BootFailed
    | Action::OrdinaryRoot
    | Action::BootFailedOnOrdinaryRoot => {
      let [] = line.exactly([])?;
    }
  }

  Ok(())
}

fn asked_selected_root(root: Option<&str>) -> Result<PathBuf, Never> {
  Ok(match root {
    Some(explicit) => PathBuf::from(explicit),
    None => {
      let Ok(installed) =
        console_repository::LocalFiles::run(console_repository::installed_root());
      installed.to_path_buf()
    }
  })
}

fn main() -> ExitCode {
  let mut arguments = std::env::args_os().skip(1);
  let first = arguments.next();
  let Ok(doctor_name) = Action::Doctor.word();

  match first
    .as_deref()
    .cmp(&Some(std::ffi::OsStr::new(doctor_name)))
  {
    std::cmp::Ordering::Equal => {
      let Ok(status) = doctor(&arguments.collect::<Vec<_>>());
      return status;
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  let read = first
    .into_iter()
    .chain(arguments)
    .map(OsString::into_string)
    .collect::<Result<Vec<_>, _>>();

  let words = match read {
    Ok(utf8) => utf8,
    Err(argument) => {
      eprintln!("console: argument {argument:?} must be UTF-8");
      return ExitCode::from(2);
    }
  };

  match words.as_slice() {
    [help] => match help.as_str() {
      "--help" | "-h" => {
        let Ok(engine) = usage::<Action>(&COMMAND);
        let Ok(commands) = forward::help();

        println!("{engine}\n\n{commands}");

        return ExitCode::SUCCESS;
      }
      _ => {}
    },
    _ => {}
  }

  let Ok(forwarded) = forwarded(&words);

  match forwarded {
    Some(status) => return status,
    None => {}
  }

  let Ok(status) = manifest_command(&words);
  status
}

fn forwarded(words: &[String]) -> Result<Option<ExitCode>, Never> {
  let (word, arguments) = match words.split_first() {
    Some(pair) => pair,
    None => return Ok(None),
  };
  let Ok(found) = forward::program(word);

  match found {
    Some(program) => {
      let Ok(code) = forward::run(program, arguments);

      Ok(Some(code))
    }
    None => Ok(None),
  }
}

#[must_use]
fn doctor(arguments: &[OsString]) -> Result<ExitCode, Never> {
  let result = LocalPrograms::run(console_operating_system_dependency_check::run(
    Invocation::Doctor,
    arguments,
    &mut io::stdout().lock(),
    &mut io::stderr().lock(),
  ));

  Ok(match result {
    Ok(status) => status,
    Err(fault) => {
      eprintln!("console doctor: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn manifest_command(words: &[String]) -> Result<ExitCode, Never> {
  let Ok(direct) = device_command::dispatch(words);

  match direct {
    Some(code) => return Ok(code),
    None => {}
  }

  let asked = match asked(words) {
    Ok(asked) => asked,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };

  let boot = match asked.action {
    Action::BootStarted => Some(boots::Event::Started),
    Action::BootComplete => Some(boots::Event::Complete),
    Action::BootFailed => Some(boots::Event::Failed),
    Action::OrdinaryRoot => {
      let Ok(root) = ordinary_root();
      return Ok(ExitCode::from(root));
    }
    Action::BootFailedOnOrdinaryRoot => {
      let Ok(root) = ordinary_root();

      match root {
        OrdinaryRoot::Mounted => Some(boots::Event::Failed),
        OrdinaryRoot::Other => return Ok(ExitCode::FAILURE),
      }
    }
    Action::List
    | Action::Check
    | Action::Doctor
    | Action::Apply
    | Action::Room
    | Action::Buttons
    | Action::Health
    | Action::Save
    | Action::Migrate => None,
  };

  match boot {
    Some(boot_2) => {
      let Ok(said) = report(recorded(boot_2));

      return Ok(said);
    }
    None => {}
  }

  let root = asked.root;
  let manifest_root = match asked.switch_from.as_deref() {
    Some(candidate) => candidate,
    None => &root,
  };
  let manifest = match read(manifest_root) {
    Ok(manifest) => manifest,
    Err(fault) => {
      eprintln!("{fault}");
      return Ok(ExitCode::FAILURE);
    }
  };

  match asked.action {
    Action::List => {
      let Ok(()) = list(&manifest);
    }
    Action::Check => {
      let Ok(said) = check(&root, &manifest);

      return Ok(said);
    }
    Action::Apply => {
      let Ok(said) = report(apply(Apply {
        root: &root,
        manifest: &manifest,
        programs: asked.programs,
        switch_from: asked.switch_from.as_deref(),
      }));

      return Ok(said);
    }
    Action::Room => {
      let Ok(said) = room(&root);

      return Ok(said);
    }
    Action::Buttons => {
      let Ok(said) = report(rebuttoned(&root, &manifest));

      return Ok(said);
    }
    Action::Health => {
      let Ok(said) = health(&root, &manifest);

      return Ok(said);
    }
    Action::Save => {
      let Ok(said) = report(save(&root, &manifest, &asked.paths));

      return Ok(said);
    }
    Action::Migrate => {
      let Ok(said) = report(migrate(asked.pending));

      return Ok(said);
    }
    Action::Doctor
    | Action::BootStarted
    | Action::BootComplete
    | Action::BootFailed
    | Action::OrdinaryRoot
    | Action::BootFailedOnOrdinaryRoot => {}
  }

  Ok(ExitCode::SUCCESS)
}

enum OrdinaryRoot {
  Mounted,
  Other,
}

impl From<OrdinaryRoot> for ExitCode {
  fn from(root: OrdinaryRoot) -> Self {
    match root {
      OrdinaryRoot::Mounted => Self::SUCCESS,
      OrdinaryRoot::Other => Self::FAILURE,
    }
  }
}

fn ordinary_root() -> Result<OrdinaryRoot, Never> {
  let reading =
    snapshot::mount_table_path().and_then(|path| LocalFiles::run(filesystem::read(path)));
  let mounts = match reading {
    Ok(mounts) => mounts,
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", snapshot::MOUNTS);

      return Ok(OrdinaryRoot::Other);
    }
  };
  let Ok(root) = snapshot::root_in(&mounts);

  Ok(match root {
    Some(b"/@") => OrdinaryRoot::Mounted,
    Some(_) | None => OrdinaryRoot::Other,
  })
}

fn read(root: &Path) -> Result<Manifest, Unapplied> {
  let at = root.join(manifest::MARK);
  let held = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&at),
  )
  .map_err(|fault| Unapplied::Read(at.clone(), fault))?;
  let read = Manifest::read(&held)?;
  let mine = quirks(root)?;

  read.and(manifest::Configuration(machines::AT), &mine)
}

fn quirks(root: &Path) -> Result<String, Unapplied> {
  let at = root.join(machines::AT);
  let Ok(held) = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::read(&at),
  );

  match held {
    Stored::Text(said) => machines::here(&said, Path::new(machines::FIRMWARE)),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(fault) => Err(Unapplied::Unsaid(at.clone(), fault)),
  }
}

fn report(done: Result<(), Unapplied>) -> Result<ExitCode, Never> {
  Ok(match done {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("{RED}{fault}{OFF}");
      ExitCode::FAILURE
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatusLine<'a> {
  state: &'a str,
  about: &'a str,
}

fn line(color: &str, said: StatusLine<'_>) -> Result<(), Never> {
  let StatusLine { state, about } = said;
  let Ok(written) = fitted::<_, u32>(state.chars().count());
  let Ok(short) = console_core_number_conversion::index(COLUMN.within_limits_subtract(written));
  let pad = " ".repeat(short);

  println!("  {color}{state}{OFF}{pad}  {about}");

  Ok(())
}

fn status_color(ok: UpToDate) -> Result<&'static str, Never> {
  Ok(match ok {
    UpToDate::Yes => GREEN,
    UpToDate::No => RED,
  })
}

fn list(manifest: &Manifest) -> Result<(), Never> {
  let Ok(sections) = manifest.sections();

  for (section, entries) in sections {
    let Ok(name) = section.name();

    println!("{YELLOW}[{name}]{OFF}");

    for entry in entries {
      let Ok(written) = manifest.write_policy(entry);

      match written {
        manifest::Written::Once => println!("  {entry} {}", manifest::ONCE),
        manifest::Written::Always => println!("  {entry}"),
      }
    }

    println!();
  }

  Ok(())
}

fn check(root: &Path, manifest: &Manifest) -> Result<ExitCode, Never> {
  let source = root.join("files");
  let Ok(whoever) = machine::whoever();
  let Ok(have) = LocalConfirmation::run(confirmation::to("reading packages", || {
    let Ok(have) = system::LocalPacman::run(system::installed());

    have
  }));
  let Ok(asked_for) = LocalConfirmation::run(confirmation::to("reading wanted", || {
    let Ok(asked_for) = system::LocalPacman::run(system::explicit());

    asked_for
  }));
  let Ok(inventory) = packages::Inventory::read(&have, packages::AskedFor(&asked_for));
  let Ok(named) = manifest.of(Section::Packages);
  let Ok(unlisted) = inventory.missing(named);
  let provided = match system::LocalPacman::run(system::unmet_dependencies(&unlisted)) {
    Ok(unmet) => {
      let mut provided: std::collections::HashSet<&str> = unlisted.into_iter().collect();

      for name in unmet {
        let _unmet = provided.take(name.as_str());
      }

      provided
    }
    Err(fault) => {
      console_core_logging::warn!("console check: checking installed package providers: {fault}");
      std::collections::HashSet::new()
    }
  };
  let Ok(built) = manifest.builds();
  let Ok(files) = manifest.of(Section::Files);
  let Ok(services) = manifest.of(Section::Services);
  let Ok(masked) = manifest.of(Section::Masked);

  let drift = [
    LocalConfirmation::run(confirmation::to("packages", || {
      let Ok(drift) = under("packages", named, |package| {
        let held = match provided.get(package.as_str()) {
          Some(_) => packages::PackageState::Ok,
          None => {
            let Ok(state) = inventory.state(package);
            state
          }
        };
        let Ok(settled) = held.up_to_date();
        let Ok(name) = held.name();

        (settled, String::from(name), package.clone())
      });

      drift
    })),
    LocalConfirmation::run(confirmation::to("built", || {
      let Ok(drift) = under("built", built, |name| {
        let Ok(state) =
          console_operating_system_atomic_writes::LocalFiles::run(build::state(root, name));
        let Ok(settled) = state.up_to_date();
        let Ok(said) = state.name();
        let Ok(live) = build::live(name);

        (settled, String::from(said), live)
      });

      drift
    })),
    LocalConfirmation::run(confirmation::to("files", || {
      let Ok(drift) = under("files", files, |path| {
        let Ok(written) = manifest.write_policy(path);
        let Ok(state) = install::state(&source, path, User(whoever), written);
        let Ok(settled) = state.up_to_date();
        let Ok(said) = state.name();

        (settled, String::from(said), path.clone())
      });

      drift
    })),
    units_drift(services),
    masked_drift(masked),
    LocalConfirmation::run(confirmation::to("left", || {
      let Ok(drift) = left_drift(root, manifest, whoever);

      drift
    })),
  ]
  .into_iter()
  .map(|drift| {
    let Ok(drift_2) = drift;

    drift_2
  })
  .fold(0_u32, u32::within_limits_add);

  let Ok(home) = home();
  let Ok(standing) = buttons::check_buttons(root, &home);
  let Ok(()) = front(&standing);

  check_drift(drift)
}

fn check_drift(drift: u32) -> Result<ExitCode, Never> {
  Ok(match drift {
    0 => {
      println!("{GREEN}The machine matches the manifest.{OFF}");
      ExitCode::SUCCESS
    }
    drift_3 => {
      println!(
        "{RED}{drift} differences.{OFF} `console apply` settles them.",
        drift = drift_3
      );
      ExitCode::FAILURE
    }
  })
}

fn units_drift(services: &[String]) -> Result<u32, Never> {
  LocalConfirmation::run(confirmation::to("services", || {
    let Ok(drift) = under("services", services, |unit| {
      let Ok((enabled, active)) = machine::unit_state(unit);
      let ok = match (enabled.as_str(), active.as_str()) {
        ("enabled", "active") => UpToDate::Yes,
        _ => UpToDate::No,
      };

      (ok, format!("{enabled}, {active}"), unit.clone())
    });

    drift
  }))
}

fn left_drift(root: &Path, manifest: &Manifest, whoever: &str) -> Result<u32, Never> {
  let pending = match pruning::pending(root, manifest, User(whoever)) {
    Ok(pending) => pending,
    Err(fault) => {
      println!("{YELLOW}left{OFF}");
      println!("  {RED}{fault}{OFF}\n");

      return Ok(1);
    }
  };

  let showing: Vec<&(pruning::Left, pruning::Standing)> = pending
    .left
    .iter()
    .flat_map(|row| match row.1 {
      pruning::Standing::Gone => None,
      pruning::Standing::Left
      | pruning::Standing::Edited
      | pruning::Standing::WrittenOnce
      | pruning::Standing::Packaged
      | pruning::Standing::Invalid
      | pruning::Standing::OwnerUnknown => Some(row),
    })
    .collect();

  match (showing.as_slice(), pending.unread.as_slice()) {
    ([], []) => return Ok(0),
    _ => {}
  }

  println!("{YELLOW}left{OFF}");

  for unread in &pending.unread {
    println!("  {YELLOW}{unread}{OFF}");
  }

  left_drift_with_showing(showing)
}

fn left_drift_with_showing(
  showing: Vec<&(crate::pruning::Left, crate::pruning::Standing)>,
) -> Result<u32, Never> {
  let mut drift = 0_u32;

  for (placed, stands) in showing {
    let Ok(said) = stands.name();
    let Ok(about) = placed.about();

    let color = match stands {
      pruning::Standing::Left => {
        drift = drift.within_limits_add(1);

        RED
      }
      pruning::Standing::Gone
      | pruning::Standing::Edited
      | pruning::Standing::WrittenOnce
      | pruning::Standing::Packaged
      | pruning::Standing::Invalid
      | pruning::Standing::OwnerUnknown => YELLOW,
    };

    let Ok(()) = line(color, StatusLine { state: said, about });
  }

  println!();

  Ok(drift)
}

fn pruned(root: &Path, manifest: &Manifest, whoever: &str) -> Result<(), Unapplied> {
  let pending = pruning::pending(root, manifest, User(whoever))?;

  for unread in &pending.unread {
    println!("{YELLOW}{unread}{OFF}");
  }

  let mut attic: Option<PathBuf> = None;
  let mut taken: Vec<String> = Vec::new();

  for (placed, stands) in &pending.left {
    let Ok(about) = placed.about();

    match (placed, stands) {
      (pruning::Left::Enabled(unit), pruning::Standing::Left) => {
        let Ok(()) = line(
          YELLOW,
          StatusLine {
            state: "disabling",
            about,
          },
        );
        let Ok(_) = LocalUnits.change(Change::DisableNow(unit));
      }
      (pruning::Left::Masked(unit), pruning::Standing::Left) => {
        let Ok(()) = line(
          YELLOW,
          StatusLine {
            state: "unmasking",
            about,
          },
        );
        let Ok(_) = LocalUnits.change(Change::Unmask(unit));
      }
      (pruning::Left::Program(_) | pruning::Left::File { .. }, _)
      | (
        pruning::Left::Enabled(_) | pruning::Left::Masked(_),
        pruning::Standing::Gone
        | pruning::Standing::Edited
        | pruning::Standing::WrittenOnce
        | pruning::Standing::Packaged
        | pruning::Standing::Invalid
        | pruning::Standing::OwnerUnknown,
      ) => {}
    }
  }

  for (placed, stands) in &pending.left {
    let Ok(about) = placed.about();

    let on = match placed {
      pruning::Left::Program(live) => live.clone(),
      pruning::Left::File { declared, .. } => {
        let Ok(on) = install::on_machine(declared, User(whoever));

        on
      }
      pruning::Left::Enabled(_) | pruning::Left::Masked(_) => continue,
    };

    match stands {
      pruning::Standing::Left => {}
      pruning::Standing::Gone => continue,
      pruning::Standing::Edited
      | pruning::Standing::WrittenOnce
      | pruning::Standing::Packaged
      | pruning::Standing::Invalid
      | pruning::Standing::OwnerUnknown => {
        let Ok(said) = stands.name();
        let Ok(()) = line(YELLOW, StatusLine { state: said, about });

        continue;
      }
    }

    let into = match &attic {
      Some(into) => into.clone(),
      None => {
        let into = migrating::attic()?;

        attic = Some(into.clone());

        into
      }
    };

    let under = pruning::take(Path::new(&on), &into)?;

    println!("  {on} -> {}", under.display());

    taken.push(on);
  }

  let Ok(()) = reload_units(&mut LocalUnits, &taken);
  Ok(())
}

fn masked_drift(masked: &[String]) -> Result<u32, Never> {
  LocalConfirmation::run(confirmation::to("masked", || {
    let Ok(drift) = under("masked", masked, |unit| {
      let Ok((enabled, _)) = machine::unit_state(unit);
      let ok = match enabled.as_str() {
        "masked" => UpToDate::Yes,
        _ => UpToDate::No,
      };
      let said = match enabled.len() {
        0 => "not masked".to_string(),
        1.. => enabled,
      };

      (ok, said, unit.clone())
    });

    drift
  }))
}

fn front(standing: &buttons::Standing) -> Result<(), Never> {
  println!("{YELLOW}buttons{OFF}");

  let Ok(settled) = standing.up_to_date();

  match (standing.capabilities, settled) {
    (CapabilitiesReport::Unavailable, _) => {
      let Ok(()) = line(
        YELLOW,
        StatusLine {
          state: "not asked",
          about: "InputPlumber did not say what this device sends",
        },
      );
    }
    (CapabilitiesReport::Response, UpToDate::Yes) => {
      let Ok(()) = line(
        GREEN,
        StatusLine {
          state: "all here",
          about: "every button this desktop binds",
        },
      );
    }
    (CapabilitiesReport::Response, UpToDate::No) => {
      for lost in &standing.missing {
        let Ok(()) = line(
          RED,
          StatusLine {
            state: "not here",
            about: lost,
          },
        );
      }
    }
  }

  front_continued(standing)
}

fn front_continued(standing: &buttons::Standing) -> Result<(), Never> {
  match standing.moved {
    1.. => {
      let many = standing.moved;
      let Ok(()) = line(
        GREEN,
        StatusLine {
          state: "moved",
          about: &format!("{many} of them are elsewhere on this device"),
        },
      );
    }
    0 => {}
  }

  match standing.touchscreen {
    Some(console_input_gamepad::devices::Has::No) => {
      let Ok(()) = line(
        YELLOW,
        StatusLine {
          state: "no touchscreen",
          about: "nothing here can be driven by a finger",
        },
      );
    }
    Some(console_input_gamepad::devices::Has::Yes) | None => {}
  }

  println!();

  Ok(())
}

fn under<T>(
  name: &str,
  entries: impl IntoIterator<Item = T>,
  state: impl Fn(T) -> (UpToDate, String, String),
) -> Result<u32, Never> {
  println!("{YELLOW}{name}{OFF}");

  let mut drift = 0_u32;

  for (ok, said, about) in entries.into_iter().map(state) {
    let Ok(color) = status_color(ok);
    let Ok(()) = line(
      color,
      StatusLine {
        state: &said,
        about: &about,
      },
    );

    match ok {
      UpToDate::No => drift = drift.within_limits_add(1),
      UpToDate::Yes => {}
    }
  }

  println!();

  Ok(drift)
}

struct Updating {
  completion: ApplyCompletion,
}

impl Updating {
  fn started() -> Result<Self, Never> {
    let Ok(()) = machine::in_the_session(&["console-updating", "start"]);

    Ok(Updating {
      completion: ApplyCompletion::Pending,
    })
  }

  fn finish(mut self) -> Result<(), Never> {
    self.completion = ApplyCompletion::Reported;

    let Ok(()) = machine::in_the_session(&["console-updating", "done"]);

    Ok(())
  }
}

impl Drop for Updating {
  fn drop(&mut self) {
    match self.completion {
      ApplyCompletion::Pending => {
        let Ok(()) = machine::in_the_session(&["console-updating", "failed"]);
      }
      ApplyCompletion::Reported => {}
    }
  }
}

fn the_battery() -> Result<console_core_battery::Charge, Never> {
  LocalBattery::run(charge())
}

fn the_room(at: &Path) -> Result<room::Left, Never> {
  let Ok(said) = machine::disk_free(at);

  room::free_in(&said.out)
}

fn where_it_went() -> Result<Vec<room::Place>, Never> {
  let Ok(whoever) = machine::whoever();
  let Ok(home) = machine::home_path(User(whoever));
  let Ok(share) = console_device_locations::Base::Share.under(&home);

  let roots = vec![home.display().to_string(), share.display().to_string()];
  let asked: Vec<&str> = roots.iter().map(String::as_str).collect();
  let Ok(said) = machine::sizes_under(&asked);

  room::places_in(&said.out, &roots)
}

fn the_levels() -> Result<console_core_battery::Levels, Never> {
  let Ok(whoever) = machine::whoever();
  let Ok(home) = machine::home_path(User(whoever));
  let Ok(at) = console_device_preferences::under(&home);

  console_device_preferences::LocalDefaults::run(console_device_battery_alert_settings::levels_at(&at))
}

fn leftover_paths(claimed: &[String], user: &str) -> Result<Vec<String>, Never> {
  let mut leftovers = Vec::new();

  for live in claimed {
    let Ok(on) = install::on_machine(live, User(user));
    let at = Path::new(&on);
    let Ok(staged) = laying::staged(at);
    let Ok(kept_2) = laying::backup_path(at);

    'copies: for beside in [staged, kept_2].into_iter().flatten() {
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::link_metadata(beside),
      ) {
        Ok(_leftover) => {
          leftovers.push(live.clone());
          break 'copies;
        }
        Err(_no_accessible_leftover) => continue 'copies,
      }
    }
  }

  Ok(leftovers)
}

fn health_check(root: &Path, manifest: &Manifest) -> Result<health::Standing, Unapplied> {
  let source = root.join("files");
  let Ok(user) = machine::whoever();
  let mut standing = health::Standing::default();

  let kept = generations::read(Path::new(generations::KEPT))?;

  let Ok(unfinished) = generations::unfinished(&kept);

  standing.unfinished = unfinished.and_then(|generation| {
    let Ok(named) = generation.label();

    Some(named)
  });

  let Ok(plan) = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::read(Path::new(machine::PLAN)),
  );

  match plan {
    console_operating_system_atomic_writes::Stored::Absent => {}
    console_operating_system_atomic_writes::Stored::Text(said) => {
      standing.midway = said
        .lines()
        .flat_map(|line| line.split_once(' '))
        .map(|(_, at)| at.to_string())
        .collect();
    }
    console_operating_system_atomic_writes::Stored::Failed(fault) => {
      standing.midway = vec![format!("{} ({fault})", machine::PLAN)];
    }
  }

  let Ok(files) = manifest.of(Section::Files);
  let Ok(built) = manifest.builds();
  let Ok(services) = manifest.of(Section::Services);
  let claimed: Vec<String> = files
    .iter()
    .cloned()
    .chain(built.clone().map(|name| {
      let Ok(live) = build::live(name);

      live
    }))
    .collect();

  let Ok(leftovers) = leftover_paths(&claimed, user);
  standing.leftovers = leftovers;

  for live in files {
    let Ok(written) = manifest.write_policy(live);
    let Ok(state) = install::state(&source, live, User(user), written);

    match state {
      install::State::Differs | install::State::NotFound | install::State::Unsourced => {
        standing.adrift.push(live.clone())
      }
      install::State::Ok | install::State::WrittenOnce | install::State::ParseError => {}
    }
  }

  for name in built {
    let Ok(state) =
      console_operating_system_atomic_writes::LocalFiles::run(build::state(root, name));
    let Ok(settled) = state.up_to_date();

    match settled {
      UpToDate::No => {
        let Ok(live) = build::live(name);

        standing.adrift.push(live);
      }
      UpToDate::Yes => {}
    }
  }

  for unit in services {
    let described = |unit_2: &str| {
      let Ok(said) = machine::mine(&["show", "-p", "Description", "--value", unit_2]);

      health::Piece::new(unit_2, health::Called(&said.out))
    };
    let Ok(active) = machine::mine(&["is-active", unit]);

    match active.out.as_str() {
      "active" => {}
      state => {
        let Ok(properties) = machine::mine(&[
          "show",
          "--property=LoadState,Result,ConditionResult,ConditionTimestampMonotonic",
          unit,
        ]);
        let Ok(inactive) = health::UnitProperties(&properties.out).inactive(state);

        match inactive {
          health::InactiveUnit::Skipped => continue,
          health::InactiveUnit::Unhealthy => {}
        }

        let Ok(piece) = described(unit);

        standing.failing.push(piece);
        continue;
      }
    }

    match unit.strip_suffix(".service") {
      None => continue,
      Some(_) => {}
    }

    let Ok(restarts) = machine::mine(&["show", "-p", "NRestarts", "--value", unit]);

    match restarts.out.parse::<u32>() {
      Ok(0) => {}
      Ok(times) => {
        let Ok(piece) = described(unit);

        standing.restarted.push((piece, times));
      }
      Err(_not_a_number) => {
        eprintln!("console health: {unit} would not say how often it has restarted")
      }
    }
  }

  let Ok(left) = the_room(root);

  match left {
    room::Left::Reported(free) => {
      let Ok(went) = match free.cmp(&room::A_BUILD) {
        std::cmp::Ordering::Less => where_it_went(),
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Vec::new()),
      };
      let Ok(asking) = room::on_a_machine_standing(free, &went);

      match asking {
        room::Room::No(said) => standing.cramped = Some(said),
        room::Room::Enough => {}
      }
    }
    room::Left::Unknown(said) => {
      eprintln!("console health: the disk would not say how much room is left ({said})");
    }
  }

  Ok(standing)
}

fn room(root: &Path) -> Result<ExitCode, Never> {
  let Ok(left) = the_room(root);

  let free = match left {
    room::Left::Reported(free) => free,
    room::Left::Unknown(said) => {
      eprintln!("{RED}the disk would not say how much room is left ({said}){OFF}");

      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(went) = match free.cmp(&room::STANDING) {
    std::cmp::Ordering::Less => where_it_went(),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Vec::new()),
  };
  room_with_went(free, &went)
}

fn room_with_went(free: u64, went: &[crate::room::Place]) -> Result<ExitCode, Never> {
  let Ok(asking) = room::before_an_apply(free, went);

  match asking {
    room::Room::No(said) => {
      eprintln!("{RED}room{OFF} {said}");

      return Ok(ExitCode::FAILURE);
    }
    room::Room::Enough => {}
  }

  let Ok(standing) = room::on_a_machine_standing(free, went);
  let Ok(size) = room::words(free);
  let Ok(wanted) = room::words(room::A_BUILD);

  Ok(match standing {
    room::Room::Enough => {
      println!("{GREEN}room{OFF} {size} left, and an apply wants {wanted} of it");

      ExitCode::SUCCESS
    }
    room::Room::No(said) => {
      println!("{YELLOW}room{OFF} {said}");

      ExitCode::SUCCESS
    }
  })
}

fn health(root: &Path, manifest: &Manifest) -> Result<ExitCode, Never> {
  let standing = match health_check(root, manifest) {
    Ok(standing) => standing,
    Err(fault) => {
      eprintln!("{RED}{fault}{OFF}");

      return Ok(ExitCode::FAILURE);
    }
  };

  report_health(standing)
}

fn report_health(standing: health::Standing) -> Result<ExitCode, Never> {
  let kind = "health";

  let Ok(card) = console_device_locations::LocalPlaces::run(
    console_notifications_client::saying::StatePath::new(kind),
  );

  let Ok(said) = standing.problem();

  let (summary, body) = match said {
    Some((summary, body)) => (summary, body),
    None => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::saying::withdraw(&card),
      );
      let Ok(counting) = console_device_locations::LocalPlaces::run(
        console_notifications_client::saying::StatePath::counting(kind),
      );
      let Ok(()) = console_operating_system_atomic_writes::LocalFiles::run(counting.forget());

      println!(
        "{GREEN}health{OFF} this machine is what the manifest says, and every piece of it is up"
      );

      return Ok(ExitCode::SUCCESS);
    }
  };

  println!("{RED}{summary}{OFF}\n{body}");

  let Ok(said_2) = console_notifications_client::saying::for_the_journal(
    kind,
    console_notifications_client::saying::Content {
      summary: &summary,
      body: &body,
    },
  );
  let Ok(()) = console_notifications_client::LocalNotifications::run(
    console_notifications_client::saying::journal(&said_2),
  );
  let Ok(counting) = console_device_locations::LocalPlaces::run(
    console_notifications_client::saying::StatePath::counting(kind),
  );
  let Ok(again) = console_operating_system_atomic_writes::LocalFiles::run(counting.again());
  let Ok(once) = console_notifications_client::saying::once(
    console_notifications_client::saying::Content {
      summary: &summary,
      body: &body,
    },
    again,
  );

  match once {
    Some(notification) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::saying::raise_kept(notification, &card),
      );
    }
    None => {}
  }

  Ok(ExitCode::FAILURE)
}

fn migrate(pending: Presence) -> Result<(), Unapplied> {
  match pending {
    Presence::Present => list_migrations(),
    Presence::Absent => apply_migrations(),
  }
}

fn list_migrations() -> Result<(), Unapplied> {
  let pending = migrating::outstanding()?;

  match pending {
    Outstanding::Run(migrations) => {
      for migration in migrations {
        println!("{} {}", migration.moment, migration.says);
      }
    }
    Outstanding::Remember(_every_one_of_them) => {
      println!(
        "this machine has never applied. The first apply skips historical sweeps and \
                     runs initial setup after installation"
      );
    }
  }

  Ok(())
}

fn apply_migrations() -> Result<(), Unapplied> {
  let Ok(root_is) = nix_is_root();

  match root_is {
    Root::No => return Err(Unapplied::AsRoot("migrate")),
    Root::Yes => {}
  }

  let Ok(whoever) = machine::whoever();

  migrating::run(User(whoever), Timing::BeforeDeployment)
}

struct Laying {
  deploy: Deploy,
  onto: machine::Here,
}

struct Fetching<'a, 'b> {
  moving: &'a mut going::Moving<'b>,
  done: u32,
}

#[derive(Clone, Copy)]
struct Apply<'a> {
  root: &'a Path,
  manifest: &'a Manifest,
  programs: build::Programs,
  switch_from: Option<&'a Path>,
}

fn apply(asked: Apply<'_>) -> Result<(), Unapplied> {
  let Apply {
    root,
    manifest,
    programs,
    switch_from,
  } = asked;
  let Ok(root_is) = nix_is_root();

  match root_is {
    Root::No => return Err(Unapplied::AsRoot("apply")),
    Root::Yes => {}
  }

  let _alone = alone::LocalSocket::run(alone::taking())?;

  let manifest_root = match switch_from {
    Some(candidate) => candidate,
    None => root,
  };
  enough_to_apply(manifest_root)?;

  match programs {
    build::Programs::Compile => {}
    build::Programs::Prebuilt => {
      let Ok(names) = manifest.builds();
      console_operating_system_atomic_writes::LocalFiles::run(build::verify_prebuilt(
        manifest_root,
        names,
      ))?;
    }
  }

  let Ok(inhibited) = console_operating_system_sleep_inhibition::LocalInhibitor::run(console_operating_system_sleep_inhibition::inhibit(
    console_operating_system_sleep_inhibition::InhibitReason::FromStopping,
  ));
  let _staying = match inhibited {
    console_operating_system_sleep_inhibition::InhibitResult::Acquired(held) => Some(held),
    console_operating_system_sleep_inhibition::InhibitResult::Failed(said) => {
      println!("{YELLOW}{said}{OFF}");
      None
    }
  };
  let (was, running) = start_generation(manifest_root)?;

  match switch_from {
    Some(candidate) => switch_checkout(root, candidate, Path::new(RELEASE_ROOT))?,
    None => {}
  }

  let Ok(whoever) = machine::whoever();

  migrating::run(User(whoever), Timing::BeforeDeployment)?;
  pruned(root, manifest, whoever)?;

  let Ok(saying) = Updating::started();
  let Ok(applying) = LocalConfirmation::run(confirmation::started());
  let Ok(mut going) = going::Going::starting();

  install_generation(asked, &mut going)?;
  let cleanup = migrating::run(User(whoever), Timing::AfterDeployment);

  let Ok(uncommitted) = machine::uncommitted(root);

  for open in uncommitted {
    println!("{YELLOW}not committed{OFF} {open}");
  }

  let Ok(after) = marked(root);
  let Ok(snapshots) = snapshot::after(&was, &after);

  for post in snapshots {
    match post {
      snapshot::Snapshot::Made { .. } => {}
      snapshot::Snapshot::Not { configuration, why } => {
        eprintln!(
          "console apply: could not take the {configuration} snapshot after apply: {why}"
        );
      }
    }
  }

  let Ok(done) = running.finished();

  generations::remember(Path::new(generations::KEPT), &done)?;

  let Ok(()) = timed(going, applying, whoever);
  let Ok(()) = saying.finish();
  let Ok(()) = told_the_front(root);
  cleanup?;

  println!("\n{GREEN}Done.{OFF}");

  Ok(())
}

fn install_generation(asked: Apply<'_>, going: &mut going::Going) -> Result<(), Unapplied> {
  let Apply {
    root,
    manifest,
    programs,
    ..
  } = asked;
  packages_held(going, manifest, programs)?;

  let Ok(()) = going.through(going::SWEEPING, || {
    let Ok(()) = swept(manifest);
  });

  let mut laying = Laying {
    deploy: Deploy::default(),
    onto: machine::Here,
  };
  let source = root.join("files");
  let written = staged_files(asked, &source, going, &mut laying)?;
  let Ok(swapped) = going.through_handed(going::SWAPPING, &mut laying, |laying_4| {
    laying_4.deploy.swap(&mut laying_4.onto)
  });

  swapped?;

  let Ok(()) = told_the_rest(going, manifest, root);

  let Ok(services) = manifest.of(Section::Services);
  let started = Started {
    source: &source,
    written: &written,
  };
  started_services(&mut LocalUnits, going, &mut laying, services, &started)?;

  let Ok(()) = going.through_handed(going::RELEASE, &mut laying, |laying_5| {
    let Ok(()) = laying_5.deploy.settle(&mut laying_5.onto);
  });
  let Ok(()) = mask_units(manifest);

  Ok(())
}

fn switch_checkout(root: &Path, candidate: &Path, managed: &Path) -> Result<(), Unapplied> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(root),
  ) {
    Ok(_) => {}
    Err(fault) => match (root == managed, fault.kind()) {
      (true, std::io::ErrorKind::NotFound) => {
        return console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::rename_without_overwriting(candidate, root),
        )
        .map_err(Unapplied::CheckoutSwitch);
      }
      _ => return Err(Unapplied::CheckoutSwitch(fault)),
    },
  }

  exchange_checkouts(root, candidate)
}

fn exchange_checkouts(root: &Path, candidate: &Path) -> Result<(), Unapplied> {
  let Ok(mut exchange) = Program::Mv.command();
  let exchanged = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    exchange
      .args(["--exchange", "--no-copy", "-T", "--"])
      .arg(candidate)
      .arg(root),
  )
  .map_err(Unapplied::CheckoutSwitch)?;

  match Ran::from(exchanged) {
    Ran::Fine => Ok(()),
    Ran::Badly => Err(Unapplied::CheckoutSwitch(std::io::Error::other(format!(
      "mv exited with {exchanged}"
    )))),
  }
}

fn start_generation(
  root: &Path,
) -> Result<(Vec<snapshot::Snapshot>, generations::Generation), Unapplied> {
  let Ok(what) = marked(root);
  let Ok(was) = snapshot::before(&what);
  let Ok(()) = told_what_there_is_to_come_back_to(&was);
  let Ok(commit) = commit(root);
  let kept = generations::read(Path::new(generations::KEPT))?;
  let Ok(before) = snapshot::root(&was);
  let running = generations::next(&kept, generations::Commit(&commit), before)?;

  generations::remember(Path::new(generations::KEPT), &running)?;

  let Ok(about) = running.label();
  let Ok(()) = line(
    YELLOW,
    StatusLine {
      state: "generation",
      about: &about,
    },
  );

  Ok((was, running))
}

fn staged_files(
  asked: Apply<'_>,
  source: &Path,
  going: &mut going::Going,
  laying: &mut Laying,
) -> Result<Vec<String>, Unapplied> {
  let manifest = asked.manifest;
  let Ok(built) = going.during_handed(going::BUILDING, laying, |laying_2, moving| {
    stage_programs(asked, laying_2, moving)
  });

  let staged = match built {
    Ok(built_2) => {
      let Ok(files) = going.during_handed(going::FILES, laying, |laying_3, moving| {
        write(
          source,
          manifest,
          &mut laying_3.deploy,
          &mut laying_3.onto,
          moving,
        )
      });

      match files {
        Ok(written) => Ok((built_2, written)),
        Err(fault) => Err(fault),
      }
    }
    Err(fault) => Err(fault),
  };

  staged_files_laying(laying, staged)
}

fn staged_files_laying(
  laying: &mut Laying,
  staged: Result<(Vec<String>, Vec<String>), Unapplied>,
) -> Result<Vec<String>, Unapplied> {
  match staged {
    Ok((built_3, files)) => Ok(built_3.into_iter().chain(files).collect()),
    Err(fault) => {
      let Ok(()) = laying.deploy.abandon(&mut laying.onto);

      Err(fault)
    }
  }
}

fn recorded(event: boots::Event) -> Result<(), Unapplied> {
  on_the_ordinary_root()?;
  let at = Path::new(generations::KEPT);
  let kept = generations::read(at)?;
  let config = Path::new(console_operating_system_limine_boot_entries::CONFIG);

  boots::record(
    &boots::Recording { event, kept },
    |generation| remember_boot(at, generation),
    |selection| select_boot(config, selection),
  )
}

fn remember_boot(at: &Path, generation: &generations::Generation) -> Result<(), Unapplied> {
  generations::remember(at, generation)?;
  let Ok(named) = generation.label();

  println!(
    "generation {named}: tried {} of {}, {:?}",
    generation.tries,
    boots::TRIES,
    generation.boot
  );

  Ok(())
}

fn select_boot(config: &Path, selection: boots::Selection) -> Result<(), Unapplied> {
  match selection {
    boots::Selection::Clear => one_shot(None),
    boots::Selection::Snapshot(generations::SnapshotNumber(number)) => {
      let Ok(held) = console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::read(config),
      );
      let said = match held {
        Stored::Text(said) => said,
        Stored::Absent => return Err(Unapplied::NoBootEntry(number)),
        Stored::Failed(fault) => return Err(Unapplied::Unsaid(config.to_path_buf(), fault)),
      };
      let Ok(entries) = console_operating_system_limine_boot_entries::entries(&said);
      select_boot_for_snapshot(number, &entries)
    }
  }
}

fn select_boot_for_snapshot(
  number: u32,
  entries: &[console_operating_system_limine_boot_entries::Entry],
) -> Result<(), Unapplied> {
  let Ok(found) = console_operating_system_limine_boot_entries::snapshot(entries, number);
  let entry = match found {
    Some(entry) => entry,
    None => return Err(Unapplied::NoBootEntry(number)),
  };

  println!(
    "the next boot goes back to snapshot {number}, {}",
    entry.identifier
  );

  one_shot(Some(&entry.identifier))
}

fn one_shot(identifier: Option<&str>) -> Result<(), Unapplied> {
  let Ok(command) = console_operating_system_limine_boot_entries::one_shot(identifier);
  let Ok(program) = command.program.name();
  let Ok(mut starting) = console_device_external_programs::command_for(program);
  let Ok(answered) =
    machine::LocalCommands::run(machine::capture(starting.args(&command.arguments)));

  match answered.ran {
    Ran::Fine => Ok(()),
    Ran::Badly => Err(Unapplied::OneShotRefused(answered.said.trim().to_string())),
  }
}

fn timed(
  going: going::Going,
  applying: console_operating_system_waiting::clock::Instant,
  whoever: &str,
) -> Result<(), Never> {
  let Ok(stages) = going.finish();
  let Ok(took) = LocalConfirmation::run(confirmation::ended("apply", applying));

  let Ok(home) = machine::home_path(User(whoever));

  LocalConfirmation::run(confirmation::record_timings(&home, &stages, took))
}

fn on_the_ordinary_root() -> Result<(), Unapplied> {
  let reading =
    snapshot::mount_table_path().and_then(|path| LocalFiles::run(filesystem::read_text(path)));
  let said = match reading {
    Ok(said) => said,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Unapplied::Read(PathBuf::from(snapshot::MOUNTS), fault));
      }
    },
  };
  let Ok(running) = snapshot::running(&said);

  on_the_ordinary_root_with_running(running)
}

fn on_the_ordinary_root_with_running(running: crate::snapshot::Running) -> Result<(), Unapplied> {
  match running {
    snapshot::Running::Ordinary => Ok(()),
    snapshot::Running::Snapshot(generations::SnapshotNumber(number)) => {
      Err(Unapplied::OnASnapshot(number))
    }
  }
}

fn enough_to_apply(root: &Path) -> Result<(), Unapplied> {
  on_the_ordinary_root()?;

  enough_to_apply_continued(root)
}

fn enough_to_apply_continued(root: &Path) -> Result<(), Unapplied> {
  let Ok(charge) = the_battery();
  let Ok(levels) = the_levels();
  let Ok(enough) = enough::enough(charge, levels);

  match enough {
    enough::Enough::No(said) => return Err(Unapplied::NotEnough(said)),
    enough::Enough::Yes => {}
  }

  check_apply_space(root)
}

fn check_apply_space(root: &Path) -> Result<(), Unapplied> {
  let Ok(left) = the_room(root);
  let Ok(room) = match left {
    room::Left::Reported(free) => check_build_space(free),
    room::Left::Unknown(said) => {
      println!(
        "{YELLOW}the disk would not say how much room is left ({said}), so this apply is \
                 going ahead without knowing whether what it writes will fit{OFF}"
      );

      Ok(room::Room::Enough)
    }
  };

  match room {
    room::Room::No(said) => return Err(Unapplied::NoRoom(said)),
    room::Room::Enough => {}
  }

  Ok(())
}

fn check_build_space(free: u64) -> Result<room::Room, Never> {
  let Ok(went) = match free.cmp(&room::A_BUILD) {
    std::cmp::Ordering::Less => where_it_went(),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Vec::new()),
  };

  room::before_an_apply(free, &went)
}

fn packages_held(
  going: &mut going::Going,
  manifest: &Manifest,
  programs: build::Programs,
) -> Result<(), Unapplied> {
  let Ok(named) = manifest.of(Section::Packages);
  let Ok(wanted) = packages::for_install(named, programs);
  let Ok(have) = going.through(going::READING, || {
    let Ok(have) = system::LocalPacman::run(system::installed());

    have
  });
  let Ok(asked_for) = going.through(going::WANTED, || {
    let Ok(asked_for) = system::LocalPacman::run(system::explicit());

    asked_for
  });
  let Ok(inventory) = packages::Inventory::read(&have, packages::AskedFor(&asked_for));
  let Ok(unlisted) = inventory.missing(&wanted);
  let missing = system::LocalPacman::run(system::unmet_dependencies(&unlisted))
    .map_err(Unapplied::PackageCheck)?;
  let Ok(installed) = going.during(going::PACKAGES, |moving| {
    match missing.len() {
      0 => return Ok(()),
      1.. => {}
    }

    let Ok(many) = fitted::<_, u32>(missing.len());
    let Ok(()) = moving.say(&format!("{YELLOW}installing{OFF} {}", missing.join(" ")));

    let mut fetching = Fetching { moving, done: 0 };
    let installed = system::LocalPacman::run(system::install_with(
      missing.iter().map(String::as_str),
      &mut fetching,
      |progress, line, said| {
        let Ok(()) = progress.moving.say(line);

        match said {
          PacmanOutput::Downloading(name) => {
            progress.done = progress.done.within_limits_add(1);

            let Ok(far) = installing::fetched(Progress {
              done: progress.done,
              many,
            });
            let Ok(()) = progress
              .moving
              .far(going::StageFraction(far), &format!("fetching {name}"));
          }

          PacmanOutput::Installing {
            done,
            many: many_2,
            name,
          } => {
            let Ok(far) = installing::overall_fraction(Progress { done, many: many_2 });
            let Ok(counted) =
              console_program_terminal_progress::format_count(Progress { done, many: many_2 });
            let Ok(()) = progress
              .moving
              .far(going::StageFraction(far), &format!("{counted} {name}"));
          }

          PacmanOutput::Other => {}
        }

        Ok(())
      },
    ));

    match installed.map(Ran::from) {
      Ok(Ran::Fine) => Ok(()),
      Ok(Ran::Badly) | Err(_) => Err(Unapplied::PacmanRefused),
    }
  });

  installed?;

  let Ok(borrowed) = inventory.borrowed(&wanted);
  let Ok(kept) = packages_held_kept(going, borrowed);

  kept
}

fn packages_held_kept(
  going: &mut going::Going,
  borrowed: Vec<&str>,
) -> Result<Result<(), Unapplied>, Never> {
  going.through(going::KEEPING, || {
    match borrowed.len() {
      0 => return Ok(()),
      1.. => {}
    }

    println!("{YELLOW}keeping{OFF} {}", borrowed.join(" "));

    match system::LocalPacman::run(system::mark_explicit(borrowed)).map(Ran::from) {
      Ok(Ran::Fine) => Ok(()),
      Ok(Ran::Badly) | Err(_) => Err(Unapplied::PacmanUntold),
    }
  })
}

fn told_the_rest(
  going: &mut going::Going,
  manifest: &Manifest,
  root: &Path,
) -> Result<(), Never> {
  let Ok(()) = going.through(going::ADD_ON, || {
    let Ok(()) = worn_theme();
    let Ok(()) = packed_the_add_on();
  });
  let Ok(()) = going.through(going::BROWSERS, || {
    let Ok(()) = told_the_browsers();
  });
  let Ok(()) = going.through(going::PROFILES, || {
    let Ok(wrote) = buttons::wrote_router();

    match wrote {
      Some(live) => println!("{YELLOW}writing{OFF} {live}"),
      None => {}
    }
  });
  told_the_rest_continued(going, manifest, root)
}

fn told_the_rest_continued(
  going: &mut going::Going,
  manifest: &Manifest,
  root: &Path,
) -> Result<(), Never> {
  let Ok(()) = going.through(going::SCREEN, || {
    let Ok(files) = manifest.of(Section::Files);

    match files.iter().find_map(|path| match path.as_str() {
      screen::BACKLIGHT_RULE => Some(path),
      _other => None,
    }) {
      Some(_) => {
        let Ok(()) = screen::refresh_backlight();
      }
      None => {}
    }

    let Ok(home) = home();
    let Ok(wrote) = screen::wrote(Path::new(&home));

    match wrote {
      Some(live) => println!("{YELLOW}writing{OFF} {live}"),
      None => {}
    }
  });
  let Ok(()) = going.through(going::WALLPAPERS, || {
    let Ok(()) = pressed_the_wallpapers(root);
  });

  Ok(())
}

struct Started<'a> {
  source: &'a Path,
  written: &'a [String],
}

fn started_services(
  manager: &mut (impl UnitManager + Sync),
  going: &mut going::Going,
  laying: &mut Laying,
  services: &[String],
  started: &Started<'_>,
) -> Result<(), Unapplied> {
  use service_startup::{Checked, Effect, Report, Startup, State};

  const MAX_EFFECTS_WITH_RESTORE: u32 = 4;
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let Ok(first) = Startup::initialize(&(), None);
  let outcome = Startup::run_effects(
    first,
    MAX_EFFECTS_WITH_RESTORE,
    &mut (going, laying, manager),
    |(going_2, laying_2, host), effect| match effect {
      Effect::Reload => {
        let Ok(_) = host.change(Change::Reload);

        Report::ReloadAttempted
      }
      Effect::Start => {
        let Ok(()) = buttons::wear_again();
        let Ok(attempted) = services_running(*host, going_2, services, started);

        Report::Started(attempted)
      }
      Effect::Check(attempted) => {
        let Ok(failed) = fallen(*host, cores, &attempted);

        Report::Checked(Checked { attempted, failed })
      }
      Effect::Restore(Checked { attempted, failed }) => {
        let Ok(()) = undone(*host, laying_2, started.written, &attempted, &failed);

        Report::Restored(failed)
      }
    },
  );

  match outcome {
    Ok(State::Finished(result)) => result,
    Ok(State::Reloading | State::Starting | State::Checking | State::Restoring) | Err(_) => {
      Err(Unapplied::ServiceStartupStopped)
    }
  }
}

fn services_running<'a>(
  manager: &mut impl UnitManager,
  going: &mut going::Going,
  services: &'a [String],
  started: &Started<'_>,
) -> Result<Vec<&'a String>, Never> {
  let Started { source, written } = started;
  let paths_written: BTreeSet<&str> = written.iter().map(String::as_str).collect();
  let mut asked_to_run: Vec<&String> = Vec::new();
  let Ok(()) = going.during_handed(
    going::SERVICES,
    &mut (&mut asked_to_run, manager),
    |(asked_to_run_2, host), moving| {
      let Ok(many) = fitted::<_, u32>(services.len());

      for (done, unit) in services.iter().enumerate() {
        let Ok(done_2) = fitted::<_, u32>(done);
        let Ok(()) = moving.at(Progress { done: done_2, many }, unit);
        let Ok(enabled) = host.enablement(unit);
        let Ok(active) = host.activity(unit);

        match enabled {
          Enablement::Enabled => {}
          Enablement::Masked | Enablement::Other => {
            let Ok(()) = moving.say(&format!("{YELLOW}enabling{OFF} {unit}"));
            let Ok(_) = host.change(Change::Enable(unit));
          }
        }

        let Ok(restart) = restarted_by(source, unit, &paths_written);

        match (active, restart) {
          (Activity::Active, Restart::Wanted) => {
            let Ok(attempted) = restart_unit(*host, unit, Some(moving));
            asked_to_run_2.extend(attempted);
          }
          (Activity::Active, Restart::No) => {}
          (Activity::Other | Activity::Failed, Restart::Wanted | Restart::No) => {
            let Ok(()) = moving.say(&format!("{YELLOW}starting{OFF} {unit}"));
            let Ok(_) = host.change(Change::Start(unit));

            asked_to_run_2.push(unit);
          }
        }
      }
    },
  );

  Ok(asked_to_run)
}

fn undone(
  manager: &mut impl UnitManager,
  laying: &mut Laying,
  written: &[String],
  asked_to_run: &[&String],
  fell: &[String],
) -> Result<(), Never> {
  println!("\n{RED}did not come up{OFF} {}", fell.join(" "));

  let Ok(undone) = laying.deploy.undo(&mut laying.onto);

  for one in undone {
    match one.put {
      Put::Back => println!("{YELLOW}put back{OFF} {}", one.at),
      Put::NotBack(fault) => println!("{RED}{fault}{OFF}"),
    }
  }

  restart_after_undo(manager, written, asked_to_run)
}

fn restart_after_undo(
  manager: &mut impl UnitManager,
  written: &[String],
  asked_to_run: &[&String],
) -> Result<(), Never> {
  let Ok(()) = reload_units(manager, written);

  for unit in asked_to_run {
    let Ok(_attempted) = restart_unit(manager, unit, None);
  }

  Ok(())
}

fn restart_unit<'a>(
  manager: &mut impl UnitManager,
  unit: &'a String,
  moving: Option<&mut going::Moving<'_>>,
) -> Result<Option<&'a String>, Never> {
  let Ok(timing) = manager.restart_timing(unit);

  match timing {
    RestartTiming::NextLogin => {
      let line = format!("leaving {unit} running to protect open windows until next login");
      let Ok(()) = report_restart(moving, &line);

      Ok(None)
    }
    RestartTiming::Now => {
      let Ok(()) = report_restart(moving, &format!("{YELLOW}restarting{OFF} {unit}"));
      let Ok(_) = manager.change(Change::Restart(unit));

      Ok(Some(unit))
    }
  }
}

fn report_restart(moving: Option<&mut going::Moving<'_>>, line: &str) -> Result<(), Never> {
  match moving {
    Some(progress) => progress.say(line),
    None => {
      println!("{line}");

      Ok(())
    }
  }
}

fn mask_units(manifest: &Manifest) -> Result<(), Never> {
  let Ok(masked) = manifest.of(Section::Masked);

  for unit in masked {
    let Ok(enabled) = LocalUnits.enablement(unit);

    match enabled {
      Enablement::Masked => {}
      Enablement::Enabled | Enablement::Other => {
        println!("{YELLOW}masking{OFF} {unit}");

        let Ok(_) = LocalUnits.change(Change::Mask(unit));
      }
    }
  }

  Ok(())
}

fn commit(root: &Path) -> Result<String, Never> {
  let Ok(git) = Program::Git.name();
  let Ok(asked) = machine::LocalCommands::run(machine::run(&[
    git,
    "-C",
    &root.display().to_string(),
    "rev-parse",
    "--short",
    "HEAD",
  ]));

  Ok(asked.out)
}

fn marked(root: &Path) -> Result<String, Never> {
  let Ok(said) = commit(root);

  Ok(match said.len() {
    0 => console_operating_system_limine_boot_entries::APPLY.to_string(),
    1.. => format!("{} {said}", console_operating_system_limine_boot_entries::APPLY),
  })
}

fn told_what_there_is_to_come_back_to(was: &[snapshot::Snapshot]) -> Result<(), Never> {
  println!("{YELLOW}before{OFF}");

  for held in was {
    let Ok(said) = held.describe();

    match held {
      snapshot::Snapshot::Made { .. } => {
        let Ok(()) = line(
          GREEN,
          StatusLine {
            state: "kept",
            about: &said,
          },
        );
      }
      snapshot::Snapshot::Not { .. } => {
        let Ok(()) = line(
          YELLOW,
          StatusLine {
            state: "no snapshot",
            about: &said,
          },
        );
      }
    }
  }

  Ok(())
}

fn worn_theme() -> Result<(), Never> {
  let Ok(home) = home();

  match console_operating_system_palette::wear::onto(Path::new(&home), Path::new("/")) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("wearing the current theme: {fault}");
    }
  }

  Ok(())
}

fn packed_the_add_on() -> Result<(), Never> {
  println!("{YELLOW}packing{OFF} the browser's own add-on");

  let Ok(whom) = machine::whoever();
  let home = format!("HOME=/home/{whom}");
  let Ok(runuser) = Program::Runuser.name();
  let Ok(env) = Program::Env.name();
  let Ok(_) = machine::LocalCommands::run(machine::run_seen(&[
    runuser,
    "-u",
    whom,
    "--",
    env,
    &home,
    "console-web",
  ]));

  Ok(())
}

fn pressed_the_wallpapers(root: &Path) -> Result<(), Never> {
  println!("{YELLOW}checking{OFF} the configured wallpaper");

  let Ok(user_home) = home();
  let configuration = console_device_locations::Base::Configuration;
  let Ok(variable) = configuration.called();
  let Ok(folder) = configuration.under(Path::new(&user_home));
  let Ok(renderer) = InternalProgram::WallpaperRender.path();
  let Ok(mut command) = console_device_external_programs::command_for(renderer);
  let Ok(_) = machine::LocalCommands::run(machine::see(
    command
      .arg(WALLPAPER_CONFIGURED.spelling)
      .env(variable, folder)
      .current_dir(root),
  ));

  Ok(())
}

fn told_the_browsers() -> Result<(), Never> {
  println!("{YELLOW}telling{OFF} the browsers");

  let Ok(whoever) = machine::whoever();
  let home = format!("HOME=/home/{whoever}");
  let Ok(env) = Program::Env.name();
  let Ok(_) = machine::LocalCommands::run(machine::run_seen(&[env, &home, "console-engine"]));

  Ok(())
}

fn told_the_front(root: &Path) -> Result<(), Never> {
  let Ok(home) = home();
  let Ok(standing) = buttons::check_buttons(root, &home);
  let Ok(settled) = standing.up_to_date();

  match (standing.capabilities, settled) {
    (CapabilitiesReport::Unavailable, _) | (CapabilitiesReport::Response, UpToDate::Yes) => {
      return Ok(());
    }
    (CapabilitiesReport::Response, UpToDate::No) => {}
  }

  let Ok(summary) = standing.summary();
  let Ok(body) = standing.body();

  println!("{YELLOW}saying{OFF} {summary}");

  let Ok(()) = machine::in_the_session(&["console-say", "buttons", &summary, &body]);

  match standing.router {
    RouterFile::Absent => {
      println!("{YELLOW}asking{OFF} which buttons this device has");

      let Ok(()) = machine::in_the_session(&["mapping-panel", "--first"]);
    }
    RouterFile::Present => {}
  }

  Ok(())
}

fn home() -> Result<String, Never> {
  let Ok(whoever) = machine::whoever();

  Ok(format!("/home/{whoever}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restart {
  Wanted,
  No,
}

fn restarted_by(source: &Path, unit: &str, written: &BTreeSet<&str>) -> Result<Restart, Never> {
  let its_own = format!("/etc/systemd/user/{unit}");

  match written.get(its_own.as_str()) {
    Some(_) => return Ok(Restart::Wanted),
    None => {}
  }

  let from = match install::source_of(source, &its_own) {
    Ok(from) => from,
    Err(_invalid_unit_path) => return Ok(Restart::Wanted),
  };

  restart_for_program(written, &from)
}

fn restart_for_program(written: &BTreeSet<&str>, from: &Path) -> Result<Restart, Never> {
  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::read_text(from),
  ) {
    Ok(said) => said,
    Err(_unreadable) => return Ok(Restart::Wanted),
  };
  let Ok(named) = units::named_by(&held);
  Ok(
    match named
      .iter()
      .find_map(|program| written.get(program.as_str()))
    {
      Some(_) => Restart::Wanted,
      None => Restart::No,
    },
  )
}

fn fallen(
  manager: &(impl UnitManager + Sync),
  cores: Cores,
  units: &[&String],
) -> Result<Vec<String>, Never> {
  let check = |unit: &&String| {
    let Ok(active) = manager.activity(unit);

    Ok::<_, Never>(match active {
      Activity::Failed => Some(unit.to_string()),
      Activity::Active | Activity::Other => None,
    })
  };
  let checked = match cores.run(for_each(units, check)) {
    Ok(checked) => checked,
    Err(fault) => {
      eprintln!("console: checking services sequentially after a worker failed: {fault}");

      units.iter().map(check).collect()
    }
  };

  Ok(checked.into_iter().flat_map(|Ok(failed)| failed).collect())
}

fn swept(manifest: &Manifest) -> Result<(), Never> {
  let Ok(files) = manifest.of(Section::Files);
  let Ok(built) = manifest.builds();
  let claimed = files.iter().cloned().chain(built.map(|name| {
    let Ok(live) = build::live(name);

    live
  }));

  for live in claimed {
    let Ok(()) = machine::drop_staged(&live);
    let Ok(()) = machine::drop_kept(&live);
  }

  Ok(())
}

fn stage_programs(
  Apply {
    root,
    manifest,
    programs,
    ..
  }: Apply<'_>,
  laying: &mut Laying,
  moving: &mut going::Moving,
) -> Result<Vec<String>, Unapplied> {
  use console_core_state_machine::SingleEffectMachine;
  use program_staging::{Effect, Input, ProgramStaging, Report, State};

  const PREPARE_AND_STAGE: u32 = 2;
  let Ok(names) = manifest.builds();
  let programs_to_stage = names.collect::<Vec<_>>();
  let Ok(first) = ProgramStaging::initialize(
    &Input {
      programs,
      names: &programs_to_stage,
    },
    None,
  );
  let ended = ProgramStaging::run_effects(
    first,
    PREPARE_AND_STAGE,
    &mut (laying, moving),
    |(target, moving_2), effect| match effect {
      Effect::Build(requested) => Report::Prepared(
        compile(root, requested.iter().copied(), moving_2).map(|()| {
          let Ok(artifacts) = changed_artifacts(root, requested);

          artifacts
        }),
      ),
      Effect::UsePrebuilt(requested) => {
        let Ok(()) = moving_2.say("Using the programs supplied with this release.");
        let Ok(artifacts) = changed_artifacts(root, requested);

        Report::Prepared(Ok(artifacts))
      }
      Effect::Stage(artifacts) => Report::Staged(stage_artifacts(
        artifacts,
        &mut target.deploy,
        &mut target.onto,
        moving_2,
      )),
    },
  );

  match ended {
    Ok(State::Finished(result)) => result,
    Ok(State::Preparing | State::Staging) | Err(_) => Err(Unapplied::ProgramStagingStopped),
  }
}

fn changed_artifacts(
  root: &Path,
  names: &[manifest::BuildName<'_>],
) -> Result<Vec<program_staging::Artifact>, Never> {
  Ok(
    names
      .iter()
      .copied()
      .flat_map(|name| {
        let Ok(state) =
          console_operating_system_atomic_writes::LocalFiles::run(build::state(root, name));
        let Ok(settled) = state.up_to_date();

        match settled {
          UpToDate::No => Some(name),
          UpToDate::Yes => None,
        }
      })
      .map(|name| {
        let Ok(live) = build::live(name);
        let Ok(built) = build::built_path(root, name);

        program_staging::Artifact { built, live }
      })
      .collect(),
  )
}

fn stage_artifacts(
  artifacts: Vec<program_staging::Artifact>,
  deploy: &mut Deploy,
  here: &mut machine::Here,
  moving: &mut going::Moving,
) -> Result<Vec<String>, Unapplied> {
  let Ok(many) = fitted::<_, u32>(artifacts.len());

  let mut staged: Vec<String> = Vec::new();

  for (done, program_staging::Artifact { built, live }) in artifacts.into_iter().enumerate() {
    let Ok(()) = moving.say(&format!("{YELLOW}staging{OFF} {live}"));
    let Ok(done_2) = fitted::<_, u32>(done);
    let Ok(()) = moving.at(Progress { done: done_2, many }, &live);

    deploy.stage(here, &built, &live)?;

    staged.push(live);
  }

  Ok(staged)
}

fn compile<'a>(
  root: &Path,
  names: impl Iterator<Item = manifest::BuildName<'a>> + Clone,
  moving: &mut going::Moving,
) -> Result<(), Unapplied> {
  let announced = names
    .clone()
    .map(|name| {
      let Ok(text) = name.as_str();

      text
    })
    .collect::<Vec<_>>();
  let Ok(()) = moving.say(&format!("{YELLOW}building{OFF} {}", announced.join(" ")));
  let Ok(how) = build::how(names);
  let Ok(cargo_name) = Program::Cargo.name();
  let arguments: Vec<&str> = [cargo_name]
    .into_iter()
    .chain(how.iter().map(String::as_str))
    .collect();
  let built = cargo(root, &arguments, moving).run(&mut LocalCargo::default())?;

  match Ran::from(built) {
    Ran::Fine => Ok(()),
    Ran::Badly => Err(Unapplied::CargoRefused),
  }
}

enum CargoColor {
  Always,
  Automatic,
}

trait CargoServices: Workers<StartError = io::Error> {
  fn color(&mut self) -> Result<CargoColor, Never>;

  fn launch(&mut self, command: &mut std::process::Command) -> io::Result<BoundToParent>;
}

#[derive(Default)]
struct LocalCargo(HostWorkers);

impl Workers for LocalCargo {
  type StartError = io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    self.0.parallelism()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
    self.0.start(name, work)
  }
}

impl CargoServices for LocalCargo {
  fn color(&mut self) -> Result<CargoColor, Never> {
    use std::io::IsTerminal;

    Ok(
      match io::stderr().is_terminal().then_some(CargoColor::Always) {
        Some(color) => color,
        None => CargoColor::Automatic,
      },
    )
  }

  fn launch(&mut self, command: &mut std::process::Command) -> io::Result<BoundToParent> {
    alongside().run(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn cargo<'build, Dependency: CargoServices>(
  root: &'build Path,
  arguments: &'build [&'build str],
  moving: &'build mut going::Moving,
) -> impl Effect<std::process::ExitStatus, Unapplied, Dependency> {
  move |services: &mut Dependency| cargo_with(root, arguments, moving, services)
}

fn cargo_with(
  root: &Path,
  arguments: &[&str],
  moving: &mut going::Moving,
  services: &mut impl CargoServices,
) -> Result<std::process::ExitStatus, Unapplied> {
  use std::io::BufReader;

  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(Unapplied::NoProgram),
  };

  let Ok(mut starting) = console_device_external_programs::command_for(program);
  starting
    .args(rest)
    .current_dir(root)
    .stderr(std::process::Stdio::piped());

  let Ok(color) = services.color();

  match color {
    CargoColor::Always => {
      starting.args(["--color", "always"]);
    }
    CargoColor::Automatic => {}
  }

  let mut child = services
    .launch(&mut starting)
    .map_err(Unapplied::CargoUnrun)?;

  let Ok(erring) = child.take_stderr();

  match erring {
    Some(said) => {
      let (say, heard) = std::sync::mpsc::sync_channel(64);
      let output = console_operating_system_processes::pipe::TimedReader::new(
        std::os::fd::OwnedFd::from(said),
        console_core_time::Duration::from_secs(1_800),
      )
      .map_err(Unapplied::CargoProgress)?;
      let reading = services
        .start("cargo progress".to_owned(), move || {
          let Ok(lines) =
            console_core_bounded_reads::text_lines(BufReader::new(output), 1_048_576);

          for line in lines.map_while(Result::ok) {
            match say.send(line) {
              Ok(()) => {}
              Err(_closed) => break,
            }
          }
        })
        .map_err(Unapplied::CargoProgress)?;
      let Ok(()) = cargo_with_disconnected(moving, &heard);

      match services.join(reading) {
        Ok(()) => {}
        Err(_reader_panicked) => eprintln!("console: the cargo progress reader panicked"),
      }
    }
    None => {}
  }

  console_operating_system_waiting::clock::LiveClock::run(child.wait()).map_err(Unapplied::CargoUnwaited)
}

fn cargo_with_disconnected(
  moving: &mut going::Moving,
  heard: &std::sync::mpsc::Receiver<String>,
) -> Result<(), Never> {
  let _disconnected = console_core_iteration::iterate(
    (&mut *moving, 0.0, String::new()),
    |(moving_2, steps, crate_name)| {
      let (step, crate_name_2) = match heard.recv_timeout(building::TICK) {
        Ok(line) => {
          let Ok(names) = building::names_a_crate(&line);
          let Ok(()) = moving_2.say(&line);

          match names {
            Names::ACrate(name) => (1.0, name),
            Names::SomethingElse => (0.0, crate_name),
          }
        }

        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (building::A_TICK, crate_name),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(Step::Halt(())),
      };
      let steps_2 = steps + step;

      let Ok(far) = building::far(building::CrateSteps(steps_2));
      let Ok(()) = moving_2.far(far, &crate_name_2);

      Ok(Step::Again((moving_2, steps_2, crate_name_2)))
    },
  );
  Ok(())
}

fn write(
  source: &Path,
  manifest: &Manifest,
  deploy: &mut Deploy,
  here: &mut machine::Here,
  moving: &mut going::Moving,
) -> Result<Vec<String>, Unapplied> {
  let mut staged = Vec::new();
  let Ok(whoever) = machine::whoever();
  let Ok(files) = manifest.of(Section::Files);
  let Ok(many) = fitted::<_, u32>(files.len());

  for (done, path) in files.iter().enumerate() {
    let Ok(done_2) = fitted::<_, u32>(done);
    let Ok(()) = moving.at(Progress { done: done_2, many }, path);

    let Ok(written) = manifest.write_policy(path);
    let Ok(state) = install::state(source, path, User(whoever), written);

    match state {
      install::State::Ok | install::State::WrittenOnce => {}
      install::State::Unsourced => {
        let Ok(()) = moving.say(&format!("{RED}no source for{OFF} {path}"));
      }
      install::State::Differs | install::State::NotFound | install::State::ParseError => {
        let Ok(()) = moving.say(&format!("{YELLOW}staging{OFF} {path}"));

        write_path(source, deploy, here, path)?;
        staged.push(path.clone());
      }
    }
  }

  Ok(staged)
}

fn write_path(
  source: &Path,
  deploy: &mut Deploy,
  here: &mut machine::Here,
  path: &str,
) -> Result<(), Unapplied> {
  let from = install::source_of(source, path)?;

  deploy.stage(here, &from, path)?;
  Ok(())
}

fn rebuttoned(_root: &Path, _manifest: &Manifest) -> Result<(), Unapplied> {
  let Ok(root_is) = nix_is_root();

  match root_is {
    Root::No => return Err(Unapplied::AsRoot("buttons")),
    Root::Yes => {}
  }

  let Ok(wrote) = buttons::wrote_router();

  match wrote {
    Some(live) => {
      println!("{YELLOW}writing{OFF} {live}");

      let Ok(()) = buttons::wear_again();
    }
    None => println!("This machine would not say what buttons it has."),
  }

  Ok(())
}

fn save(root: &Path, manifest: &Manifest, asked: &[String]) -> Result<(), Unapplied> {
  let _alone = alone::LocalSocket::run(alone::taking())?;
  let source = root.join("files");
  let Ok(whoever) = machine::whoever();
  let Ok(wanted) = save_wanted(manifest, asked, &source, whoever);

  match wanted.len() {
    0 => {
      println!("Nothing differs from the source.");
      return Ok(());
    }
    1.. => {}
  }

  let mut taken: Vec<PathBuf> = Vec::new();

  for path in &wanted {
    let stored = save_path(&source, path, User(whoever))?;
    taken.extend(stored);
  }

  let Ok(()) = machine::commit(root, "save", &taken);

  Ok(())
}

fn save_wanted(
  manifest: &Manifest,
  asked: &[String],
  source: &PathBuf,
  whoever: &str,
) -> Result<Vec<String>, Never> {
  let Ok(files) = manifest.of(Section::Files);
  let wanted: Vec<String> = match asked {
    [] => files
      .iter()
      .flat_map(|path| {
        let Ok(written) = manifest.write_policy(path);
        let Ok(state) = install::state(source, path, User(whoever), written);

        match state {
          install::State::Differs => Some(path),
          install::State::Ok
          | install::State::WrittenOnce
          | install::State::NotFound
          | install::State::ParseError
          | install::State::Unsourced => None,
        }
      })
      .cloned()
      .collect(),
    asked_2 => asked_2.to_vec(),
  };
  Ok(wanted)
}

fn save_path(
  source: &Path,
  path: &str,
  User(whoever): User<'_>,
) -> Result<Option<PathBuf>, Unapplied> {
  let Ok(declared) = install::as_declared(path, User(whoever));
  let Ok(on) = install::on_machine(&declared, User(whoever));
  let into = install::source_of(source, &declared)?;

  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::read_bytes(Path::new(&on)),
  ) {
    Ok(held) => held,
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {
        println!("{RED}not on the machine{OFF} {path}");
        return Ok(None);
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Unapplied::At(path.to_owned(), fault));
      }
    },
  };
  save_content(into, path, &held, User(whoever))
}

fn save_content(
  into: PathBuf,
  path: &str,
  held: &[u8],
  User(whoever): User<'_>,
) -> Result<Option<PathBuf>, Unapplied> {
  let Ok(content) = install::content_as_declared(held, User(whoever));

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::whole_with_folders(&into, &content),
  )
  .map_err(|fault| Unapplied::Saving(path.to_owned(), fault))?;
  println!("{YELLOW}saved{OFF} {path}");
  Ok(Some(into))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
  Yes,
  No,
}

fn nix_is_root() -> Result<Root, Never> {
  let Ok(id) = Program::Id.name();
  let Ok(said) = machine::LocalCommands::run(machine::run(&[id, "-u"]));

  Ok(match said.out.as_str() {
    "0" => Root::Yes,
    _ => Root::No,
  })
}

#[cfg(test)]
mod tests {
  use super::{
    RELEASE_ROOT, Reason, Unapplied, ValidationError, asked, build, on_the_ordinary_root,
    switch_checkout,
  };
  use std::path::Path;

  #[test]
  fn switching_checkouts_requires_prebuilt_apply_and_the_live_root() -> Result<(), ValidationError>
  {
    let words = |args: &[&str]| args.iter().map(|word| word.to_string()).collect::<Vec<_>>();

    let available = asked(&words(&[
      "apply",
      "--prebuilt",
      "--switch-from",
      "/candidate",
    ]))?;

    assert_eq!(available.programs, build::Programs::Prebuilt);
    assert_eq!(
      available.switch_from.as_deref(),
      Some(Path::new("/candidate"))
    );
    let managed = asked(&words(&[
      "apply",
      "--prebuilt",
      "--switch-from",
      "/candidate",
      "--root",
      RELEASE_ROOT,
    ]))?;
    assert_eq!(managed.root, Path::new(RELEASE_ROOT));
    assert_eq!(
      managed.switch_from.as_deref(),
      Some(Path::new("/candidate"))
    );
    assert!(matches!(
      asked(&words(&["apply", "--switch-from", "/candidate"])),
      Err(ValidationError {
        reason: Reason::InvalidValue {
          of: "--switch-from",
          ..
        },
        ..
      })
    ));
    assert!(matches!(
      asked(&words(&["check", "--prebuilt"])),
      Err(ValidationError {
        reason: Reason::InvalidValue {
          of: "--prebuilt",
          ..
        },
        ..
      })
    ));
    assert!(matches!(
      asked(&words(&[
        "apply",
        "--prebuilt",
        "--switch-from",
        "/candidate",
        "--root",
        "/other"
      ])),
      Err(ValidationError {
        reason: Reason::InvalidValue {
          of: "--switch-from",
          ..
        },
        ..
      })
    ));

    Ok(())
  }

  #[test]
  fn a_first_release_adds_its_checkout_alongside_existing_configuration()
  -> Result<(), Box<dyn std::error::Error>> {
    let area = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("console-first-checkout"),
    )?;
    let configuration = area.join("console");
    let live = configuration.join(".release");
    let candidate = area.join("candidate");
    let settings = configuration.join("settings.conf");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&configuration),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&settings, b"existing settings"),
    )?;
    let retired = prepare_retired(&live, &candidate, &settings)?;
    assert!(matches!(retired, Err(fault) if fault.kind() == std::io::ErrorKind::NotFound));
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(area),
    )?;
    Ok(())
  }

  #[cfg(test)]
  fn prepare_retired(
    live: &Path,
    candidate: &Path,
    settings: &Path,
  ) -> Result<Result<std::fs::Metadata, std::io::Error>, Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(candidate),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &candidate.join("desktop.conf"),
        b"release manifest",
      ),
    )?;

    switch_checkout(live, candidate, live)?;

    let preserved = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(settings),
    )?;
    let installed = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(live.join("desktop.conf")),
    )?;
    assert_eq!(preserved, "existing settings");
    assert_eq!(installed, "release manifest");
    Ok(console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::link_metadata(candidate),
    ))
  }

  #[test]
  fn the_snapshot_check_can_read_this_process_mounts() {
    let result = on_the_ordinary_root();

    assert!(
      matches!(result, Ok(()) | Err(Unapplied::OnASnapshot(_))),
      "{result:?}"
    );
  }
}
