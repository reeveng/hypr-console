//! One approval can start one repository upgrade. The service owns the
//! transaction even if the desktop goes away while pacman is running.
//!
//! Official repositories are the Arch archive thirty days behind the clock.
//! The cache is trimmed to two versions before pacman runs, so the snapshot
//! snap-pac takes is not a copy of every package already replaced. Pacman
//! does not run until that snapshot is already a Limine entry: a transaction
//! that cannot be booted away from does not start. Nothing here reboots. A
//! direct full upgrade is blocked only while a verified rollback is available.
//! Require a completed Console upgrade, its exact menu entry and working
//! integration on this boot. Every upgrade still needs a fresh snapshot.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use console_operating_system_limine_boot_entries::CONFIG;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_core_time::Duration;
use console_operating_system::battery::LocalBattery;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_battery::{Mains, mains};
use console_operating_system_wall_clock::WallClock;
use console_package_manager::system::upgrade::{
  Coverage, Invocation, LAG, LaggedConfiguration, Room, SYSTEM_UPGRADE_GRANTED,
  SYSTEM_UPGRADE_VARIABLE, date_from_unix, earlier, invocation, lagged_configuration,
  official_repositories, room, server,
};
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Ready, Schedule, until};

use super::{
  LocalUpdates, PENDING, Presence, Progress, ProgressNotice, RELEASES, UpdateError, approval,
  checked, optional, output,
};

const PENDING_RELEASE: &str = "Finish the pending Console update first.";

const SHORT: &str = "Free some space on the device before the system software can update.";

const FAILED: &str = "The system software could not be updated.";

const SNAPSHOT: &str = "The system software was not updated. A snapshot could not be taken.";

const WAY_BACK: &str = "The system software was not updated. The boot menu has no way back.";

const MENU_PATIENCE: Duration = Duration::from_secs(120);

const VERIFIED: &str = "system-upgrade-snapshot";

const PACMAN_CONF: &str = "/etc/pacman.conf";

#[derive(Clone, Copy)]
enum Authority {
  Pattern,
  Root,
}

enum State {
  Checking(Authority),
  Verifying(Authority),
  Measuring(Authority),
  Postponing(Authority),
  Asking,
  Pruning,
  Marking,
  Upgrading,
  Finished(Result<Outcome, UpdateError>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
  Updated,
  Already,
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
  CheckRelease,
  VerifyPattern,
  Measure,
  Postpone,
  Transaction(Transaction),
}

#[derive(Debug, PartialEq, Eq)]
enum Transaction {
  Ask,
  Prune,
  Mark,
  Upgrade,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::CheckRelease | Self::Measure => &[Service::FileSystem],
      Self::Postpone => &[Service::FileSystem, Service::Clock],
      Self::VerifyPattern => &[Service::FileSystem, Service::Clock, Service::Process],
      Self::Transaction(transaction) => return transaction.services(),
    })
  }
}

impl EffectDependencies for Transaction {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Prune => &[Service::Process, Service::FileSystem],
      Self::Ask => &[Service::Process, Service::Network, Service::FileSystem],
      Self::Mark => &[Service::Process, Service::FileSystem, Service::Clock],
      Self::Upgrade => &[
        Service::Process,
        Service::Network,
        Service::Notifications,
        Service::FileSystem,
        Service::Power,
        Service::Console,
      ],
    })
  }
}

enum Report {
  Checked(Result<(), UpdateError>),
  Verified(Result<(), UpdateError>),
  Measured(Room),
  Postponed(Result<(), UpdateError>),
  Asked(Result<Pending, UpdateError>),
  Pruned(Result<(), UpdateError>),
  Marked(Result<(), UpdateError>),
  Completed(Result<(), UpdateError>),
}

enum Pending {
  Packages,
  None,
}

struct Upgrade;

#[doc = "Owner = the upgrade owns its authorization and package transaction"]
#[doc = "Lifetime = 1 turn per upgrade report"]
#[doc = "Cost = 1 transaction step per turn"]
#[doc = "Failure = stop on verification failure or insufficient space"]
#[doc = "Recovery = recheck the release on a new attempt"]
#[doc = "Late events = advance only from the matching upgrade phase"]
#[doc = "Authorize Initialize by upgrade driver -> CheckRelease"]
#[doc = "Authorize Asked by package query -> Transaction"]
#[doc = "Authorize Checked by release checker -> VerifyPattern, Measure"]
#[doc = "Authorize Completed by package manager -> none"]
#[doc = "Authorize Marked by package marker -> Transaction"]
#[doc = "Authorize Measured by space inspector -> Postpone"]
#[doc = "Authorize Postponed by restart coordinator -> Transaction"]
#[doc = "Authorize Pruned by package manager -> Transaction"]
#[doc = "Authorize Verified by pattern verifier -> Measure"]
impl SingleEffectMachine for Upgrade {
  type Input = Authority;
  type State = State;
  type Request = Report;
  type Effect = Effect;

  fn initialize(
    authority: &Authority,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Checking(*authority),
      effect: Some(Effect::CheckRelease),
    })
  }

  fn handle(state: State, report: Report) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Checking(authority), Report::Checked(Ok(()))) => {
        let (next, effect) = match authority {
          Authority::Pattern => (State::Verifying(authority), Some(Effect::VerifyPattern)),
          Authority::Root => (State::Measuring(authority), Some(Effect::Measure)),
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Verifying(authority), Report::Verified(Ok(()))) => {
        let (next, effect) = { (State::Measuring(authority), Some(Effect::Measure)) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued(split_rest.0, split_rest.1),
    }
  }
}

impl Upgrade {
  fn handle_continued(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Measuring(authority), Report::Measured(Room::Enough)) => {
        let (next, effect) = { (State::Postponing(authority), Some(Effect::Postpone)) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Postponing(Authority::Pattern), Report::Postponed(Ok(()))) => {
        let (next, effect) = {
          (
            State::Pruning,
            Some(Effect::Transaction(Transaction::Prune)),
          )
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Postponing(Authority::Root), Report::Postponed(Ok(()))) => {
        let (next, effect) = { (State::Asking, Some(Effect::Transaction(Transaction::Ask))) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Asking, Report::Asked(Ok(Pending::Packages))) => {
        let (next, effect) = (
          State::Pruning,
          Some(Effect::Transaction(Transaction::Prune)),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_2(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_2(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Asking, Report::Asked(Ok(Pending::None))) => {
        let (next, effect) = { (State::Finished(Ok(Outcome::Already)), None) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Pruning, Report::Pruned(Ok(()))) => {
        let (next, effect) = (State::Marking, Some(Effect::Transaction(Transaction::Mark)));
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Marking, Report::Marked(Ok(()))) => {
        let (next, effect) = (
          State::Upgrading,
          Some(Effect::Transaction(Transaction::Upgrade)),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Upgrading, Report::Completed(Ok(()))) => {
        let (next, effect) = (State::Finished(Ok(Outcome::Updated)), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_3(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_3(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Checking(_), Report::Checked(Err(fault)))
      | (State::Verifying(_), Report::Verified(Err(fault)))
      | (State::Postponing(_), Report::Postponed(Err(fault)))
      | (State::Asking, Report::Asked(Err(fault)))
      | (State::Pruning, Report::Pruned(Err(fault)))
      | (State::Marking, Report::Marked(Err(fault)))
      | (State::Upgrading, Report::Completed(Err(fault))) => {
        let (next, effect) = (State::Finished(Err(fault)), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Measuring(_), Report::Measured(Room::Short)) => {
        let (next, effect) = { (State::Finished(Err(UpdateError::from(SHORT))), None) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_4(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_4(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (unchanged, _) => {
        let (next, effect) = (unchanged, None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
    }
  }
}

struct Held {
  order: Option<approval::Order>,
  repositories: Option<Repositories>,
  snapshot: Option<u32>,
}

struct Repositories {
  original: String,
  staged: String,
}

pub(super) fn run(releases: &Path, order: approval::Order) -> Result<(), UpdateError> {
  rollback_support()?;

  match drive(releases, Authority::Pattern, Some(order)) {
    Ok(Outcome::Updated | Outcome::Already) => Ok(()),
    Err(fault) => {
      let Ok(fault_2) = owned(fault);

      Err(fault_2)
    }
  }
}

pub(super) fn automatic(releases: &Path) -> Result<(), UpdateError> {
  let Ok(supply) = LocalBattery::run(mains());

  match automatic_power(supply) {
    Ok(AutomaticPower::Postpone) => return Ok(()),
    Ok(AutomaticPower::Proceed) => {}
  }

  match rollback_support() {
    Ok(()) => finished(drive(releases, Authority::Root, None)),
    Err(fault) => {
      console_core_logging::warn!("Leaving system upgrades to the host: {fault}");
      Ok(())
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
enum AutomaticPower {
  Postpone,
  Proceed,
}

fn automatic_power(supply: Mains) -> Result<AutomaticPower, Never> {
  Ok(match supply {
    Mains::Off => AutomaticPower::Postpone,
    Mains::On | Mains::NothingToAsk => AutomaticPower::Proceed,
  })
}

fn finished(result: Result<Outcome, UpdateError>) -> Result<(), UpdateError> {
  match result {
    Ok(Outcome::Updated) => {
      let Ok(()) = tell("The system software was updated.");

      Ok(())
    }
    Ok(Outcome::Already) => Ok(()),
    Err(fault) => pending_release(fault),
  }
}

fn pending_release(fault: UpdateError) -> Result<(), UpdateError> {
  match fault.to_string().as_str() {
    PENDING_RELEASE => Ok(()),
    _ => {
      let Ok(fault_2) = owned(fault);

      Err(fault_2)
    }
  }
}

pub(super) fn guard() -> Result<ExitCode, Never> {
  let Ok(parent) = invocation_of_parent();

  Ok(match parent {
    Invocation::Other => ExitCode::SUCCESS,
    Invocation::SystemUpgrade => {
      let Ok(grant) = granted();

      match grant {
        Granted::Yes => ExitCode::SUCCESS,
        Granted::No => return direct_upgrade(managed(Path::new(RELEASES))),
      }
    }
  })
}

fn direct_upgrade(support: Result<(), UpdateError>) -> Result<ExitCode, Never> {
  Ok(match support {
    Err(_unmanaged) => ExitCode::SUCCESS,
    Ok(()) => {
      eprintln!(
        "Console updates system software on its own. Install or remove a single package from the store."
      );
      ExitCode::FAILURE
    }
  })
}

fn managed(releases: &Path) -> Result<(), UpdateError> {
  let recorded = LocalFiles::run(filesystem::read_text(releases.join(VERIFIED)))?;
  let number = recorded.trim().parse::<u32>()?;
  let text = LocalFiles::run(filesystem::read_text(Path::new(CONFIG)))?;
  verify_menu(&text, number)?;
  active("console-system-packages.timer")?;
  rollback_support()
}

fn verify_menu(text: &str, number: u32) -> Result<(), UpdateError> {
  let Ok(entries) = console_operating_system_limine_boot_entries::entries(text);
  let Ok(found) = console_operating_system_limine_boot_entries::snapshot(&entries, number);
  found.ok_or_else(|| UpdateError::from(WAY_BACK))?;
  Ok(())
}

fn active(unit: &str) -> Result<(), UpdateError> {
  let Ok(mut command) = Program::Systemctl.command_from(Path::new("/usr/bin"));
  command.args(["is-active", "--quiet", unit]);
  LocalUpdates::run(checked(&mut command))
}

fn rollback_support() -> Result<(), UpdateError> {
  let _menu = LocalFiles::run(filesystem::read_text(Path::new(CONFIG)))?;
  let directory = Path::new("/usr/bin");
  active("limine-snapper-sync.service")?;
  let Ok(mut snapper) = Program::Snapper.command_from(directory);
  snapper.args([
    "--csvout",
    "--no-headers",
    "--separator",
    "|",
    "--config",
    "root",
    "get-config",
  ]);
  let settings = LocalUpdates::run(output(&mut snapper))?;
  root_snapshot(&settings)
}

fn root_snapshot(settings: &str) -> Result<(), UpdateError> {
  match Filled::from(settings.lines().any(|line| line == "SUBVOLUME|/")) {
    Filled::Yes => Ok(()),
    Filled::No => Err(UpdateError::from(SNAPSHOT)),
  }
}

fn drive(
  releases: &Path,
  authority: Authority,
  order: Option<approval::Order>,
) -> Result<Outcome, UpdateError> {
  let Ok(first) = Upgrade::initialize(&authority, None);
  let mut held = Held {
    order,
    repositories: None,
    snapshot: None,
  };
  let result = Upgrade::run_effects(first, 7, &mut held, |record, effect| {
    let Ok(report) = perform(releases, authority, record, effect);

    report
  });

  match result {
    Ok(State::Finished(outcome)) => outcome,
    Ok(
      State::Checking(_)
      | State::Verifying(_)
      | State::Measuring(_)
      | State::Postponing(_)
      | State::Asking
      | State::Pruning
      | State::Marking
      | State::Upgrading,
    )
    | Err(_) => Err(UpdateError::from("System upgrade did not finish")),
  }
}

fn perform(
  releases: &Path,
  authority: Authority,
  held: &mut Held,
  effect: Effect,
) -> Result<Report, Never> {
  let report = match effect {
    Effect::CheckRelease => Report::Checked(check_release(releases)),
    Effect::VerifyPattern => Report::Verified(verify(releases, held)),
    Effect::Measure => {
      let Ok(room) = measure();
      Report::Measured(room)
    }
    Effect::Postpone => Report::Postponed(postpone(held)),
    Effect::Transaction(step) => return transaction(releases, authority, held, step),
  };
  Ok(report)
}

fn transaction(
  releases: &Path,
  authority: Authority,
  held: &mut Held,
  step: Transaction,
) -> Result<Report, Never> {
  match step {
    Transaction::Ask => Ok(Report::Asked(ask(held))),
    Transaction::Prune => Ok(Report::Pruned(prune())),
    Transaction::Mark => Ok(Report::Marked(mark(releases, held))),
    Transaction::Upgrade => Ok(Report::Completed(install(releases, held, authority))),
  }
}

fn verify(releases: &Path, held: &mut Held) -> Result<(), UpdateError> {
  match held.order.take() {
    Some(request) => {
      console_core_time::Effect::run(approval::verify(releases, &request), &mut &SystemWallClock)
    }
    None => Err(UpdateError::from("Missing system upgrade approval")),
  }
}

fn check_release(releases: &Path) -> Result<(), UpdateError> {
  let pending = match optional(&releases.join(PENDING)) {
    Ok(pending) => pending,
    Err(fault) => return Err(fault),
  };

  match Presence::from(pending.is_some()) {
    Presence::Present => Err(UpdateError::from(PENDING_RELEASE)),
    Presence::Absent => Ok(()),
  }
}

fn measure() -> Result<Room, Never> {
  Ok(
    match console_operating_system::files::available_bytes(std::path::Path::new("/")) {
      Ok(available) => match available {
        Some(bytes) => {
          let Ok(space) = room(bytes);

          space
        }
        None => Room::Short,
      },
      Err(fault) => {
        console_core_logging::warn!("free space: {fault}");

        Room::Short
      }
    },
  )
}

fn postpone(held: &mut Held) -> Result<(), UpdateError> {
  let Ok(now) = SystemWallClock.now();
  let Ok(today) = date_from_unix(now);
  let Ok(lagged) = earlier(today, LAG);
  let Ok(address) = server(&lagged);
  let path = Path::new(PACMAN_CONF);
  let text = match LocalFiles::run(filesystem::read_text(path)) {
    Ok(text) => text,
    Err(fault) => {
      console_core_logging::warn!("pacman.conf: {fault}");

      return Err(UpdateError::from(
        "Official repositories were not found in pacman.conf.",
      ));
    }
  };

  let Ok(rewritten) = lagged_configuration(LaggedConfiguration {
    configuration: &text,
    server: &address,
  });
  let Ok(coverage) = official_repositories(&rewritten);

  match coverage {
    Coverage::Ready => {}
    Coverage::Missing => {
      return Err(UpdateError::from(
        "Official repositories were not found in pacman.conf.",
      ));
    }
  }

  held.repositories = Some(Repositories {
    original: text,
    staged: rewritten,
  });
  Ok(())
}

fn ask(held: &Held) -> Result<Pending, UpdateError> {
  let repositories = held.repositories.as_ref().ok_or(FAILED)?;
  let Ok(mut paths) = Program::PacmanConf.command_from(Path::new("/usr/bin"));
  let live = LocalUpdates::run(output(paths.arg("DBPath")))?;
  let root = Path::new(&live);

  match Filled::from(root.is_absolute()) {
    Filled::No => return Err(UpdateError::from("Missing pacman database path.")),
    Filled::Yes => {}
  }

  with_preview(root, &repositories.staged, refresh)
}

fn with_preview(
  root: &Path,
  configuration: &str,
  check: impl FnOnce(&Path) -> Result<Pending, UpdateError>,
) -> Result<Pending, UpdateError> {
  let database = LocalTemporaryDirectories::run(private_under(root, "console-check"))?;
  let result = prepare_preview(root, &database, configuration).and_then(|()| check(&database));
  LocalFiles::run(filesystem::remove_folder_tree(&database))?;
  result
}

fn prepare_preview(root: &Path, database: &Path, configuration: &str) -> Result<(), UpdateError> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &database.join("pacman.conf"),
    configuration.as_bytes(),
  ))?;
  LocalFiles::run(filesystem::symbolic_link(
    root.join("local"),
    database.join("local"),
  ))?;
  Ok(())
}

fn refresh(database: &Path) -> Result<Pending, UpdateError> {
  let Ok(mut refresh) = console_package_manager::system::refresh_command(database);

  match LocalUpdates::run(checked(&mut refresh)) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("Package list: {fault}");

      return Err(UpdateError::from(
        "The package list could not be refreshed.",
      ));
    }
  }

  query_pending(database)
}

fn query_text(bytes: &[u8]) -> Result<&str, UpdateError> {
  std::str::from_utf8(bytes)
    .map(str::trim)
    .map_err(|_not_text| UpdateError::from("The package list could not be refreshed."))
}

fn query_pending(database: &Path) -> Result<Pending, UpdateError> {
  let Ok(mut query) = console_package_manager::system::pending_command(database);
  let output = match captured(&mut query) {
    Ok(output) => output,
    Err(fault) => {
      console_core_logging::warn!("Package list: {fault}");

      return Err(UpdateError::from(
        "The package list could not be refreshed.",
      ));
    }
  };
  let stdout = query_text(&output.stdout)?;
  let stderr = query_text(&output.stderr)?;

  let Ok(kind) = listed(ListedOut(stdout), ListedErr(stderr), output.status.code());

  pending_packages(kind)
}

fn pending_packages(kind: List) -> Result<Pending, UpdateError> {
  match kind {
    List::Packages => Ok(Pending::Packages),
    List::None => Ok(Pending::None),
    List::Failed => Err(UpdateError::from(
      "The package list could not be refreshed.",
    )),
  }
}

enum List {
  Packages,
  None,
  Failed,
}

enum Filled {
  Yes,
  No,
}

impl From<bool> for Filled {
  fn from(filled: bool) -> Self {
    match filled {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

struct ListedOut<'a>(&'a str);

struct ListedErr<'a>(&'a str);

fn listed(
  stdout: ListedOut<'_>,
  stderr: ListedErr<'_>,
  code: Option<i32>,
) -> Result<List, Never> {
  let out = Filled::from(!stdout.0.is_empty());
  let err = Filled::from(!stderr.0.is_empty());

  Ok(match (out, err, code) {
    (Filled::Yes, _, Some(0)) => List::Packages,
    (Filled::Yes, _, Some(_) | None) => List::Failed,
    (Filled::No, Filled::No, Some(0 | 1)) => List::None,
    (Filled::No, Filled::No, Some(_) | None) | (Filled::No, Filled::Yes, Some(_) | None) => {
      List::Failed
    }
  })
}

fn install(releases: &Path, held: &Held, authority: Authority) -> Result<(), UpdateError> {
  let repositories = held.repositories.as_ref().ok_or(FAILED)?;
  let number = held.snapshot.ok_or(WAY_BACK)?;
  activate(Path::new(PACMAN_CONF), repositories)?;
  upgrade_system(authority)?;
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &releases.join(VERIFIED),
    number.to_string().as_bytes(),
  ))?;
  Ok(())
}

fn activate(path: &Path, repositories: &Repositories) -> Result<(), UpdateError> {
  let current = LocalFiles::run(filesystem::read_text(path))?;

  match Filled::from(current == repositories.original) {
    Filled::No => return Err(UpdateError::from("pacman.conf changed during the update.")),
    Filled::Yes => {}
  }

  LocalFiles::run(console_operating_system_atomic_writes::whole(
    path,
    repositories.staged.as_bytes(),
  ))?;
  Ok(())
}

enum Listed {
  Yes,
  No,
}

fn mark(releases: &Path, held: &mut Held) -> Result<(), UpdateError> {
  LocalFiles::run(filesystem::remove_file_if_present(releases.join(VERIFIED)))?;
  let number = snap()?;
  let Ok(waited) = wait_for_menu(number);

  match waited {
    console_operating_system_waiting::Outcome::Happened => {
      held.snapshot = Some(number);
      Ok(())
    }
    console_operating_system_waiting::Outcome::RanOut => Err(UpdateError::from(WAY_BACK)),
  }
}

fn wait_for_menu(number: u32) -> Result<console_operating_system_waiting::Outcome, Never> {
  let Ok(patience) = Schedule::asking_every(MENU_PATIENCE, Duration::from_secs(1));
  let Ok(waited) = LiveClock::run(until(patience, || {
    let Ok(menu) = read_menu(number);

    Ok(match menu {
      Listed::Yes => Ready::Yes,
      Listed::No => Ready::NotYet,
    })
  }));

  Ok(waited)
}

fn snap() -> Result<u32, UpdateError> {
  let Ok(mut command) = Program::Snapper.command_from(Path::new("/usr/bin"));
  command.args([
    "--config",
    "root",
    "create",
    "--type",
    "pre",
    "--cleanup-algorithm",
    "number",
    "--print-number",
    "--description",
    "system software",
  ]);
  let output = match captured(&mut command) {
    Ok(output) => output,
    Err(fault) => {
      console_core_logging::warn!("snapshot: {fault}");

      return Err(UpdateError::from(SNAPSHOT));
    }
  };

  snapshot_number(output)
}

fn snapshot_number(output: std::process::Output) -> Result<u32, UpdateError> {
  valid_status(output.status.code())?;
  let text =
    std::str::from_utf8(&output.stdout).map_err(|_not_text| UpdateError::from(SNAPSHOT))?;
  text
    .trim()
    .parse::<u32>()
    .map_err(|_not_a_number| UpdateError::from(SNAPSHOT))
}

fn valid_status(status: Option<i32>) -> Result<(), UpdateError> {
  match status {
    Some(0) => Ok(()),
    Some(code) => {
      console_core_logging::warn!("snapshot: {code}");
      Err(UpdateError::from(SNAPSHOT))
    }
    None => Err(UpdateError::from(SNAPSHOT)),
  }
}

fn read_menu(number: u32) -> Result<Listed, Never> {
  let text = match LocalFiles::run(filesystem::read_text(Path::new(CONFIG))) {
    Ok(text) => text,
    Err(_unreadable) => return Ok(Listed::No),
  };

  Ok(match verify_menu(&text, number) {
    Ok(()) => Listed::Yes,
    Err(_not_listed) => Listed::No,
  })
}

fn prune() -> Result<(), UpdateError> {
  let Ok(mut command) = console_package_manager::system::prune_cache_command();

  match LocalUpdates::run(checked(&mut command)) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("Package cache: {fault}");

      Err(UpdateError::from("The package cache could not be trimmed."))
    }
  }
}

fn upgrade_system(authority: Authority) -> Result<(), UpdateError> {
  let (title, sentence, expire_ms) = match authority {
    Authority::Pattern => (
      "Upgrading system packages",
      "Keep the device plugged in until the upgrade finishes.",
      None,
    ),
    Authority::Root => (
      "System software",
      "System software is being updated.",
      Some(120_000),
    ),
  };
  let Ok(()) = ProgressNotice::default().show(Progress {
    title,
    release: sentence,
    expire_ms,
  });
  let Ok(mut service) = system_upgrade_command();

  match LocalUpdates::run(checked(&mut service)) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("System upgrade: {fault}");

      Err(UpdateError::from(
        "System upgrade failed. Check the console-system-upgrade service log.",
      ))
    }
  }
}

fn system_upgrade_command() -> Result<Command, Never> {
  let directory = Path::new("/usr/bin");
  let Ok(mut service) = Program::SystemdRun.command_from(directory);
  let Ok(inhibit) = Program::SystemdInhibit.command_from(directory);
  let Ok(pacman) = console_package_manager::system::system_upgrade_command();
  let grant = format!("--setenv={SYSTEM_UPGRADE_VARIABLE}={SYSTEM_UPGRADE_GRANTED}");
  service
    .stdin(Stdio::null())
    .args([
      "--unit=console-system-upgrade",
      "--wait",
      "--collect",
      "--quiet",
      "--property=Type=exec",
    ])
    .arg(grant)
    .arg("--")
    .arg(inhibit.get_program())
    .args(["--what=sleep:shutdown", "--why=Upgrading system packages"])
    .arg(pacman.get_program())
    .args(pacman.get_args());

  Ok(service)
}

fn owned(fault: UpdateError) -> Result<UpdateError, Never> {
  match fault.to_string().as_str() {
    PENDING_RELEASE => {}
    SHORT => {
      let Ok(()) = tell(SHORT);
    }
    SNAPSHOT => {
      let Ok(()) = tell(SNAPSHOT);
    }
    WAY_BACK => {
      let Ok(()) = tell(WAY_BACK);
    }
    _ => {
      let Ok(()) = tell(FAILED);
    }
  }

  Ok(fault)
}

fn tell(sentence: &str) -> Result<(), Never> {
  let Ok(()) = ProgressNotice::default().show(Progress {
    title: "System software",
    release: sentence,
    expire_ms: Some(30_000),
  });

  Ok(())
}

enum Granted {
  Yes,
  No,
}

impl From<bool> for Granted {
  fn from(granted: bool) -> Self {
    match granted {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn granted() -> Result<Granted, Never> {
  use console_device_locations::{LocalPlaces, Locations};
  let Ok(grant) = LocalPlaces.variable(SYSTEM_UPGRADE_VARIABLE);
  Ok(match grant {
    Some(value) => Granted::from(value == OsStr::new(SYSTEM_UPGRADE_GRANTED)),
    None => Granted::No,
  })
}

fn invocation_of_parent() -> Result<Invocation, Never> {
  let Ok(number) = console_operating_system::processes::parent_number();
  let parent = match number {
    Some(parent) => parent,
    None => return Ok(Invocation::Other),
  };
  let Ok(arguments) = command_line(parent);
  let arguments_3 = match arguments {
    Some(arguments_2) => arguments_2,
    None => return Ok(Invocation::Other),
  };
  let words: Vec<&str> = arguments_3.iter().map(String::as_str).collect();

  invocation(&words)
}

enum Argument {
  Skip,
  Word(String),
  Unreadable,
}

fn command_argument(piece: &[u8]) -> Result<Argument, Never> {
  Ok(match Filled::from(!piece.is_empty()) {
    Filled::No => Argument::Skip,
    Filled::Yes => match std::str::from_utf8(piece) {
      Ok(text) => Argument::Word(text.to_owned()),
      Err(_not_text) => Argument::Unreadable,
    },
  })
}

fn arguments_of(bytes: &[u8]) -> Result<Option<Vec<String>>, Never> {
  let mut arguments = Vec::new();

  for piece in bytes.split(|byte| *byte == 0) {
    let Ok(argument) = command_argument(piece);

    match argument {
      Argument::Skip => {}
      Argument::Word(text) => arguments.push(text),
      Argument::Unreadable => return Ok(None),
    }
  }

  some_arguments(arguments)
}

fn some_arguments(arguments: Vec<String>) -> Result<Option<Vec<String>>, Never> {
  Ok(match Filled::from(!arguments.is_empty()) {
    Filled::No => None,
    Filled::Yes => Some(arguments),
  })
}

fn command_line(pid: i32) -> Result<Option<Vec<String>>, Never> {
  let path = format!("/proc/{pid}/cmdline");
  let bytes = match LocalFiles::run(filesystem::read(Path::new(&path))) {
    Ok(bytes) => bytes,
    Err(_unreadable) => return Ok(None),
  };

  arguments_of(&bytes)
}

fn captured(command: &mut Command) -> std::io::Result<std::process::Output> {
  console_program_lifetime::Effect::run(console_program_lifetime::capture_output(), command)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn automatic_upgrades_wait_only_for_an_observed_disconnection() {
    assert_eq!(automatic_power(Mains::Off), Ok(AutomaticPower::Postpone));

    for supply in [Mains::On, Mains::NothingToAsk] {
      assert_eq!(automatic_power(supply), Ok(AutomaticPower::Proceed));
    }
  }

  #[test]
  fn only_the_recorded_snapshot_and_the_root_filesystem_count() -> Result<(), UpdateError> {
    let menu = "/OS\n//Snapshots\n///42 │ system software\n////linux\nprotocol: linux\n";
    verify_menu(menu, 42)?;
    assert!(matches!(verify_menu(menu, 41), Err(_invalid)));
    assert!(matches!(verify_menu("", 42), Err(_invalid)));
    root_snapshot("FSTYPE|btrfs\nSUBVOLUME|/\n")?;
    assert!(matches!(root_snapshot("SUBVOLUME|/home"), Err(_invalid)));
    assert!(matches!(root_snapshot(""), Err(_invalid)));
    Ok(())
  }

  #[test]
  fn preview_is_isolated_and_cleaned_even_on_failure() -> Result<(), UpdateError> {
    let root = LocalTemporaryDirectories::run(console_operating_system_temporary_directories::private(
      "console-upgrade-test",
    ))?;
    let result = check_preview(&root);
    LocalFiles::run(filesystem::remove_folder_tree(&root))?;
    result
  }

  fn check_preview(root: &Path) -> Result<(), UpdateError> {
    let live = root.join("pacman.conf");
    super::super::write(&live, "live")?;
    LocalFiles::run(filesystem::create_directory(root.join("local")))?;
    LocalFiles::run(filesystem::create_directory(root.join("sync")))?;
    super::super::write(&root.join("sync/core.db"), "unchanged")?;
    verify_preview(root, &live)
  }

  fn verify_preview(root: &Path, live: &Path) -> Result<(), UpdateError> {
    let Ok(unmanaged) = direct_upgrade(managed(root));
    let Ok(managed) = direct_upgrade(Ok(()));
    assert_eq!(unmanaged, ExitCode::SUCCESS);
    assert_eq!(managed, ExitCode::FAILURE);
    let before = entries_under(root)?;
    let failed = with_preview(root, "preview", |database| interrupt(root, database));
    assert!(matches!(failed,Err(fault) if fault.to_string()=="interrupted"));
    let after = entries_under(root)?;
    assert_eq!(before, after);
    verify_unchanged(root, live)
  }

  fn entries_under(
    root: &Path,
  ) -> Result<std::collections::BTreeSet<std::ffi::OsString>, UpdateError> {
    let entries = LocalFiles::run(filesystem::read_directory(root))?;
    let names = entries
      .map(|entry| entry.map(|item| item.file_name()))
      .collect::<std::io::Result<_>>()?;
    Ok(names)
  }

  fn interrupt(root: &Path, database: &Path) -> Result<Pending, UpdateError> {
    let configuration = database.join("pacman.conf");
    let body = LocalFiles::run(filesystem::read_text(&configuration))?;
    assert_eq!(body, "preview");
    let local = LocalFiles::run(filesystem::read_link(database.join("local")))?;
    assert_eq!(local, root.join("local"));
    let Ok(()) = verify_commands(database, &configuration);
    LocalFiles::run(filesystem::create_directory(database.join("sync")))?;
    super::super::write(&database.join("sync/core.db"), "new")?;
    Err(UpdateError::from("interrupted"))
  }

  fn verify_commands(database: &Path, configuration: &Path) -> Result<(), Never> {
    let Ok(refresh) = console_package_manager::system::refresh_command(database);
    let Ok(query) = console_package_manager::system::pending_command(database);

    for command in [refresh, query] {
      let arguments: Vec<_> = command.get_args().collect();
      assert!(arguments.starts_with(&[
        OsStr::new("--config"),
        configuration.as_os_str(),
        OsStr::new("--dbpath"),
        database.as_os_str(),
      ]));
    }

    Ok(())
  }

  fn verify_unchanged(root: &Path, live: &Path) -> Result<(), UpdateError> {
    let body = LocalFiles::run(filesystem::read_text(root.join("sync/core.db")))?;
    assert_eq!(body, "unchanged");
    let staged = Repositories {
      original: String::from("older"),
      staged: String::from("preview"),
    };
    assert!(matches!(activate(live, &staged), Err(_stale)));
    let active = LocalFiles::run(filesystem::read_text(live))?;
    assert_eq!(active, "live");
    Ok(())
  }

  #[test]
  fn a_pending_release_or_rejected_pattern_cannot_start_an_upgrade() {
    let Ok(start) = Upgrade::initialize(&Authority::Pattern, None);
    assert_eq!(start.effect, Some(Effect::CheckRelease));
    let Ok(early) = Upgrade::handle(start.state, Report::Verified(Ok(())));
    assert!(early.effect.is_none());
    let Ok(blocked) = Upgrade::handle(
      early.state,
      Report::Checked(Err(UpdateError::from("pending"))),
    );
    assert!(
      matches!(blocked.state, State::Finished(Err(fault)) if fault.to_string() == "pending")
    );
    assert!(blocked.effect.is_none());
    let Ok(rejected) = Upgrade::handle(
      State::Verifying(Authority::Pattern),
      Report::Verified(Err(UpdateError::from("denied"))),
    );
    assert!(
      matches!(rejected.state, State::Finished(Err(fault)) if fault.to_string() == "denied")
    );
    assert!(rejected.effect.is_none());
  }

  #[test]
  fn a_verified_pattern_runs_one_fixed_transaction() {
    let Ok(check) = Upgrade::handle(State::Checking(Authority::Pattern), Report::Checked(Ok(())));
    assert_eq!(check.effect, Some(Effect::VerifyPattern));
    let Ok(approved) = Upgrade::handle(check.state, Report::Verified(Ok(())));
    assert_eq!(approved.effect, Some(Effect::Measure));
    let Ok(room) = Upgrade::handle(approved.state, Report::Measured(Room::Enough));
    assert_eq!(room.effect, Some(Effect::Postpone));
    let Ok(postponed) = Upgrade::handle(room.state, Report::Postponed(Ok(())));
    assert_eq!(
      postponed.effect,
      Some(Effect::Transaction(Transaction::Prune))
    );
    let Ok(pruned) = Upgrade::handle(postponed.state, Report::Pruned(Ok(())));
    assert_eq!(pruned.effect, Some(Effect::Transaction(Transaction::Mark)));
    let Ok(marked) = Upgrade::handle(pruned.state, Report::Marked(Ok(())));
    assert_eq!(
      marked.effect,
      Some(Effect::Transaction(Transaction::Upgrade))
    );
    let Ok(duplicate) = Upgrade::handle(marked.state, Report::Verified(Ok(())));
    assert!(duplicate.effect.is_none());
    let Ok(done) = Upgrade::handle(
      duplicate.state,
      Report::Completed(Err(UpdateError::from("failed"))),
    );
    assert!(matches!(done.state, State::Finished(Err(fault)) if fault.to_string() == "failed"));
    assert!(done.effect.is_none());
    let Ok(command) = system_upgrade_command();
    assert_eq!(command.get_program(), "/usr/bin/systemd-run");
    let arguments: Vec<_> = command.get_args().collect();
    assert!(arguments.contains(&OsStr::new("--setenv=CONSOLE_SYSTEM_UPGRADE=1")));
    assert!(arguments.ends_with(&[
      "/usr/bin/pacman".as_ref(),
      "-Syu".as_ref(),
      "--noconfirm".as_ref()
    ]));
  }

  #[test]
  fn packages_do_not_change_without_a_boot_entry() {
    let Ok(stopped) = Upgrade::handle(
      State::Marking,
      Report::Marked(Err(UpdateError::from(WAY_BACK))),
    );
    assert!(
      matches!(stopped.state, State::Finished(Err(fault)) if fault.to_string() == WAY_BACK)
    );
    assert!(stopped.effect.is_none());
    let Ok(unsnapped) = Upgrade::handle(
      State::Pruning,
      Report::Pruned(Err(UpdateError::from(SNAPSHOT))),
    );
    assert!(matches!(
      unsnapped.state,
      State::Finished(Err(fault)) if fault.to_string() == SNAPSHOT
    ));
    assert!(unsnapped.effect.is_none());
  }

  #[test]
  fn an_automatic_upgrade_stops_when_nothing_is_waiting_or_the_disk_is_short() {
    let Ok(start) = Upgrade::initialize(&Authority::Root, None);
    let Ok(checked) = Upgrade::handle(start.state, Report::Checked(Ok(())));
    assert_eq!(checked.effect, Some(Effect::Measure));
    let Ok(short) = Upgrade::handle(
      State::Measuring(Authority::Root),
      Report::Measured(Room::Short),
    );
    assert!(matches!(short.state, State::Finished(Err(fault)) if fault.to_string() == SHORT));
    assert!(short.effect.is_none());
    let Ok(room) = Upgrade::handle(checked.state, Report::Measured(Room::Enough));
    assert_eq!(room.effect, Some(Effect::Postpone));
    let Ok(postponed) = Upgrade::handle(room.state, Report::Postponed(Ok(())));
    assert_eq!(
      postponed.effect,
      Some(Effect::Transaction(Transaction::Ask))
    );
    let Ok(idle) = Upgrade::handle(postponed.state, Report::Asked(Ok(Pending::None)));
    assert!(matches!(idle.state, State::Finished(Ok(Outcome::Already))));
    assert!(idle.effect.is_none());
  }
}
