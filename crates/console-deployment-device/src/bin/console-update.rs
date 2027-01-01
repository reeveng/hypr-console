//! Fetch a published Console release and apply its tag as one generation.
//!
//! While GitHub lists the migration release as latest, fetch its canonical counterpart.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_device_locations::LocalPlaces;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Effect;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::{
  InternalProgram, SYSTEM_UPGRADE_ARGUMENT, SYSTEM_UPGRADE_HELPER, UpdateAuthentication,
};
use console_deployment_device::update_menu::{
  self, Hex, LocalUpdates, PreviousRelease, ReleaseSlot, UndoFault, UpdateError, checked, hex,
  output, undo_target,
};
use console_operating_system::program_lifetime::forked;
use console_operating_system::program_runtime::commands::finished;
use console_operating_system::program_runtime::for_each;
use console_operating_system::unix_stream::{LocalSocket, bind_address};
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_processes::pipe::LocalPipes;
use console_operating_system_wall_clock::{UnixTime, WallClock, wall_time};
use console_program_contract::ExitStatus;
use console_operating_system_waiting::clock::SystemMonotonicClock;

#[path = "console-update/approval.rs"]
mod approval;
#[path = "console-update/installation.rs"]
mod installation;
#[path = "console-update/notices.rs"]
mod notices;
#[path = "console-update/release_metadata.rs"]
mod release_metadata;
#[path = "console-update/release_switch.rs"]
mod release_switch;
#[path = "console-update/system_upgrade.rs"]
mod system_upgrade;

use notices::Delivery;
use release_switch::{
  Direction, Finalize, LiveRevision, ReleaseSwitch, Report, State, SwitchEffect,
};

use console_repository::distribution::{LINUX, RELEASE_API, REPOSITORY, TAG_PREFIX};
const LEGACY_TAG_PREFIX: &str = "legion-go-v";
const CONSOLE_BUNDLE: &str = LINUX.archive;
const STAGED_BUNDLE: &str = "bundle.tar.gz";
const MAX_BUNDLE_MEMBERS: u32 = 4096;
const MAX_BUNDLE_NAME_BYTES: u32 = 128;
const MAX_EXPANDED_BUNDLE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const RELEASE_ROOT: &str = console_repository::RELEASE_ROOT;
const RELEASES: &str = "/etc/.console-releases";
const MARK: &str = console_repository::RELEASE_MARKER;
const PENDING: &str = "pending";
const PREVIOUS: &str = "previous";
const HELD: &str = "held-tag";
const NOTICED: &str = "noticed-tag";
const CURL_COULD_NOT_RESOLVE_HOST: i32 = 6;
const CURL_HTTP_ERROR: i32 = 22;
const PREPARATION_NOTICE_MS: u32 = 1_800_000;
const USAGE: &str = "Usage: console-update [console-vX.Y.Z | --check | --prompt | --rollback | --enroll-pattern | --forget-pattern | --allow-update-method METHOD | --disallow-update-method METHOD]";

enum Request {
  Help,
  Prompt,
  AvailableUpdate,
  Root(RootRequest),
}

enum RootRequest {
  DesktopApproval(approval::Input),
  VerifyApproval(approval::Input),
  Status(StatusReport),
  Locked(Operation),
}

enum StatusReport {
  Approval,
  Pattern,
}

enum Operation {
  Enrollment(EnrollmentChange),
  ConfigureApproval(approval::Configuration),
  SystemPackages,
  Inspect(Inspection),
  Switch(ReleaseRequest),
}

enum EnrollmentChange {
  Enroll,
  Forget,
}

enum Inspection {
  Check,
  RollbackStatus,
}

enum ReleaseRequest {
  Latest,
  Tag(String),
  Rollback,
  Undo(String),
}

impl From<ReleaseRequest> for Request {
  fn from(request: ReleaseRequest) -> Self {
    Self::from(Operation::Switch(request))
  }
}

impl From<Operation> for Request {
  fn from(operation: Operation) -> Self {
    Self::Root(RootRequest::Locked(operation))
  }
}

enum Validation {
  Accepted,
  Rejected,
}

impl From<bool> for Validation {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Accepted,
      false => Self::Rejected,
    }
  }
}

enum Presence {
  Present,
  Absent,
}

impl From<bool> for Presence {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

struct Release {
  tag: String,
  digest: String,
  bytes: u64,
}

struct Switch {
  slot: String,
  before: Option<String>,
  after: String,
  direction: Direction,
}

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();

  match arguments.first().and_then(|argument| argument.to_str()) {
    Some("--guard-system-upgrade") => {
      let Ok(code) = system_upgrade::guard();

      return code;
    }
    Some(_) | None => {}
  }

  let Ok(caller) = LocalPlaces::run(console_device_locations::sudo_invoker());

  match run(caller.as_deref(), &arguments) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-update: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn parse_request(arguments: &[OsString]) -> Result<Request, UpdateError> {
  match arguments {
    [] => Ok(Request::from(ReleaseRequest::Latest)),
    [word] => parse_option(word),
    [flag, operand] => parse_with_operand(flag, operand),
    [_, _, _, ..] => Err(UpdateError::from(USAGE)),
  }
}

fn parse_option(word: &OsStr) -> Result<Request, UpdateError> {
  use RootRequest::{DesktopApproval, VerifyApproval};
  use approval::Input;

  let option = word.to_str().ok_or(USAGE)?;
  let flags = [
    ("--help", Request::Help),
    (
      "--check",
      Request::from(Operation::Inspect(Inspection::Check)),
    ),
    (update_menu::PROMPT_ARGUMENT, Request::Prompt),
    (update_menu::AVAILABLE_UPDATE, Request::AvailableUpdate),
    ("--rollback", Request::from(ReleaseRequest::Rollback)),
    (
      "--rollback-status",
      Request::from(Operation::Inspect(Inspection::RollbackStatus)),
    ),
    (
      "--enroll-pattern",
      Request::from(Operation::Enrollment(EnrollmentChange::Enroll)),
    ),
    (
      "--forget-pattern",
      Request::from(Operation::Enrollment(EnrollmentChange::Forget)),
    ),
    (
      "--pattern-status",
      Request::Root(RootRequest::Status(StatusReport::Pattern)),
    ),
    (
      "--approval-status",
      Request::Root(RootRequest::Status(StatusReport::Approval)),
    ),
    (
      "--install-with-pattern",
      Request::Root(DesktopApproval(Input::Pattern)),
    ),
    (
      "--install-with-approval",
      Request::Root(DesktopApproval(Input::Selected)),
    ),
    (
      SYSTEM_UPGRADE_ARGUMENT,
      Request::Root(DesktopApproval(Input::SystemUpgrade)),
    ),
    (
      "--verify-system-upgrade",
      Request::Root(VerifyApproval(Input::SystemUpgrade)),
    ),
    (
      "--system-packages",
      Request::from(Operation::SystemPackages),
    ),
    (
      "--verify-pattern-request",
      Request::Root(VerifyApproval(Input::Pattern)),
    ),
    (
      "--verify-approval-request",
      Request::Root(VerifyApproval(Input::Selected)),
    ),
  ];

  match flags.into_iter().find(|(flag, _)| *flag == option) {
    Some((_flag, request)) => Ok(request),
    None => {
      let _version = version(option).map_err(|InvalidVersion| UpdateError::from(USAGE))?;
      Ok(Request::from(ReleaseRequest::Tag(option.to_owned())))
    }
  }
}

fn parse_with_operand(flag: &OsStr, operand: &OsStr) -> Result<Request, UpdateError> {
  match (flag.to_str(), operand.to_str()) {
    (Some("--allow-update-method"), Some(key)) => {
      configure_method(key, approval::Configuration::Allow)
    }
    (Some("--disallow-update-method"), Some(key)) => {
      configure_method(key, approval::Configuration::Disallow)
    }
    (Some("--undo"), Some(target)) => {
      let _slot = undo_target(target)?;
      Ok(Request::from(ReleaseRequest::Undo(target.to_owned())))
    }
    _ => Err(UpdateError::from(USAGE)),
  }
}

fn configure_method(
  key: &str,
  change: fn(UpdateAuthentication) -> approval::Configuration,
) -> Result<Request, UpdateError> {
  let Ok(found) = UpdateAuthentication::from_key(key);
  let method = found.ok_or(USAGE)?;

  Ok(Request::from(Operation::ConfigureApproval(change(method))))
}

fn run(caller: Option<&OsStr>, arguments: &[OsString]) -> Result<(), UpdateError> {
  let request = parse_request(arguments)?;
  let Ok(live) = console_repository::LocalFiles::run(console_repository::release_root());

  match request {
    Request::Help => {
      println!("{USAGE}");
      Ok(())
    }
    Request::Prompt => LocalUpdates::run(update_menu::open()),
    Request::AvailableUpdate => print_available(live),
    Request::Root(root) => {
      let grant = require_root(root)?;

      run_as_root(caller, grant, live)
    }
  }
}

struct UpdateGrant(RootRequest);

fn run_as_root(
  caller: Option<&OsStr>,
  grant: UpdateGrant,
  live: &Path,
) -> Result<(), UpdateError> {
  let releases = Path::new(RELEASES);

  match grant.0 {
    RootRequest::DesktopApproval(input) => from_desktop(caller, input),
    RootRequest::VerifyApproval(format) => verify_submission(live, releases, format),
    RootRequest::Status(status) => report_status(releases, status),
    RootRequest::Locked(operation) => run_locked(live, releases, operation),
  }
}

fn report_status(releases: &Path, request: StatusReport) -> Result<(), UpdateError> {
  prepare_release_directory(releases)?;

  match request {
    StatusReport::Approval => approval::report_approval(releases),
    StatusReport::Pattern => report_pattern(releases),
  }
}

fn report_pattern(releases: &Path) -> Result<(), UpdateError> {
  let enrolled = approval::enrolled(releases)?;
  let status = match enrolled {
    approval::Enrollment::Present => "enrolled",
    approval::Enrollment::Absent => "absent",
  };
  println!("{status}");
  Ok(())
}

fn update_lock(releases: &Path) -> Result<std::os::unix::net::UnixListener, UpdateError> {
  prepare_release_directory(releases)?;
  let address = SocketAddr::from_abstract_name(b"console/update")?;
  LocalSocket::run(bind_address(&address)).map_err(UpdateError::from)
}

fn run_locked(live: &Path, releases: &Path, operation: Operation) -> Result<(), UpdateError> {
  let _lock = update_lock(releases)?;
  dispatch_locked(live, releases, operation)
}

fn dispatch_locked(
  live: &Path,
  releases: &Path,
  operation: Operation,
) -> Result<(), UpdateError> {
  match operation {
    Operation::Enrollment(change) => change_pattern(releases, change),
    Operation::ConfigureApproval(change) => approval::configure(releases, change),
    Operation::SystemPackages => system_upgrade::automatic(releases),
    Operation::Inspect(report) => inspect(live, releases, report),
    Operation::Switch(request) => switch_release(live, releases, request, None),
  }
}

fn change_pattern(releases: &Path, change: EnrollmentChange) -> Result<(), UpdateError> {
  match change {
    EnrollmentChange::Enroll => approval::enroll(releases),
    EnrollmentChange::Forget => approval::forget(releases),
  }
}

fn inspect(live: &Path, releases: &Path, report: Inspection) -> Result<(), UpdateError> {
  let pending = optional(&releases.join(PENDING))?;

  match report {
    Inspection::Check => check(live, releases, pending.as_deref()),
    Inspection::RollbackStatus => report_previous(live, releases, pending.as_deref()),
  }
}

fn verify_submission(
  live: &Path,
  releases: &Path,
  format: approval::Input,
) -> Result<(), UpdateError> {
  let input = std::io::stdin().as_fd().try_clone_to_owned()?;
  let order = LocalPipes::run(approval::Order::read(format, input, &SystemMonotonicClock))?;
  let _lock = update_lock(releases)?;
  apply_submission(live, releases, order)
}

fn apply_submission(
  live: &Path,
  releases: &Path,
  order: approval::Order,
) -> Result<(), UpdateError> {
  let request = match &order.action {
    approval::Action::SystemUpgrade => return system_upgrade::run(releases, order),
    approval::Action::Install(_) => ReleaseRequest::Latest,
    approval::Action::Undo(target) => ReleaseRequest::Undo(target.clone()),
  };

  approval::verify(releases, &order).run(&mut &SystemWallClock)?;
  switch_release(live, releases, request, Some(order))
}

enum SwitchPlan {
  Start(ReleaseRequest),
  Resume(String),
}

fn plan_switch(
  pending: Option<String>,
  request: ReleaseRequest,
) -> Result<SwitchPlan, UndoFault> {
  match (pending, request) {
    (None, change) => Ok(SwitchPlan::Start(change)),
    (Some(_pending), ReleaseRequest::Undo(_)) => Err(UndoFault::Pending),
    (Some(saved), ReleaseRequest::Latest | ReleaseRequest::Rollback | ReleaseRequest::Tag(_)) => {
      Ok(SwitchPlan::Resume(saved))
    }
  }
}

fn switch_release(
  live: &Path,
  releases: &Path,
  request: ReleaseRequest,
  order: Option<approval::Order>,
) -> Result<(), UpdateError> {
  let pending = optional(&releases.join(PENDING))?;
  let plan = plan_switch(pending, request)?;

  match plan {
    SwitchPlan::Start(change) => request_release(live, releases, change, order),
    SwitchPlan::Resume(saved) => resume_switch(live, releases, &saved, order.as_ref()),
  }
}

fn resume_switch(
  live: &Path,
  releases: &Path,
  saved: &str,
  order: Option<&approval::Order>,
) -> Result<(), UpdateError> {
  let change = Switch::read(saved)?;

  match order {
    Some(requested) => authenticate_resume(live, releases, &change, requested)?,
    None => {}
  }

  settle(live, releases, change)
}

fn require_root(request: RootRequest) -> Result<UpdateGrant, UpdateError> {
  use console_operating_system::files::{Privilege, effective_privilege};
  let Ok(privilege) = effective_privilege();

  match privilege {
    Privilege::Root => Ok(UpdateGrant(request)),
    Privilege::Ordinary => Err(UpdateError::from("run console-update as root")),
  }
}

fn from_desktop(caller: Option<&OsStr>, input: approval::Input) -> Result<(), UpdateError> {
  let denied = || UpdateError::from("only the desktop account can submit update approval");

  match caller.and_then(OsStr::to_str) {
    Some("1000") => {}
    Some(_) | None => return Err(denied()),
  }

  send_approval(input)
}

fn send_approval(input: approval::Input) -> Result<(), UpdateError> {
  let updater = match input {
    approval::Input::SystemUpgrade => SYSTEM_UPGRADE_HELPER,
    approval::Input::Pattern | approval::Input::Selected => {
      let Ok(path) = InternalProgram::Update.path();
      path
    }
  };
  let Ok(mut command) = console_device_external_programs::command_for(updater);
  command
    .arg(match input {
      approval::Input::Pattern => "--verify-pattern-request",
      approval::Input::Selected => "--verify-approval-request",
      approval::Input::SystemUpgrade => "--verify-system-upgrade",
    })
    .env_clear()
    .env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin")
    .current_dir("/");
  let Ok(()) = console_device_locations::set_home(&mut command, Path::new("/root"));

  let Err(fault) = console_device_external_programs::Effect::run(
    console_device_external_programs::replace_process(),
    &mut command,
  );
  Err(UpdateError::from(fault))
}

fn prepare_release_directory(releases: &Path) -> Result<(), UpdateError> {
  match LocalFiles::run(filesystem::create_private_directory(releases)) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&ErrorKind::AlreadyExists) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(UpdateError::from(fault));
      }
    },
  }

  prepare_release_directory_continued(releases)
}

fn prepare_release_directory_continued(releases: &Path) -> Result<(), UpdateError> {
  let metadata = LocalFiles::run(filesystem::link_metadata(releases))?;
  let private = matches!(
    (metadata.is_dir(), metadata.uid(), metadata.mode() & 0o077),
    (true, 0, 0)
  );

  match Validation::from(private) {
    Validation::Accepted => Ok(()),
    Validation::Rejected => Err(UpdateError::from(
      "the release state directory is not private to root",
    )),
  }
}

fn resumable_tag(
  live: &Path,
  releases: &Path,
  change: &Switch,
) -> Result<Option<String>, UpdateError> {
  match change.direction {
    Direction::Restore => return Ok(None),
    Direction::Apply => {}
  }

  resumable_tag_continued(live, releases, change)
}

fn resumable_tag_continued(
  live: &Path,
  releases: &Path,
  change: &Switch,
) -> Result<Option<String>, UpdateError> {
  let head = checkout_revision(live)?;
  let target = match Equality::from(head.as_deref() == Some(change.after.as_str())) {
    Equality::Equal => live.to_owned(),
    Equality::Unequal => slot_path(releases, &change.slot)?,
  };
  let release = marker(&target)?;
  Ok(
    release
      .reject(|(_, revision)| *revision != change.after)
      .map(|(tag, _)| tag),
  )
}

fn authenticate_resume(
  live: &Path,
  releases: &Path,
  change: &Switch,
  order: &approval::Order,
) -> Result<(), UpdateError> {
  let state = resumable_tag(live, releases, change)?;
  let matches_order = match (&order.action, state) {
    (approval::Action::Install(requested), Some(tag)) => *requested == tag,
    (approval::Action::Install(_), None)
    | (approval::Action::Undo(_) | approval::Action::SystemUpgrade, _) => false,
  };

  match Validation::from(matches_order) {
    Validation::Accepted => Ok(()),
    Validation::Rejected => Err(UpdateError::from(
      "an administrator must resume the pending release",
    )),
  }
}

fn request_release(
  live: &Path,
  releases: &Path,
  request: ReleaseRequest,
  order: Option<approval::Order>,
) -> Result<(), UpdateError> {
  check_checkout(live)?;

  match request {
    ReleaseRequest::Rollback => restore_previous(live, releases),
    ReleaseRequest::Undo(target) => undo(live, releases, &target),
    ReleaseRequest::Tag(tag) => install_requested(live, releases, Some(&tag), order),
    ReleaseRequest::Latest => install_requested(live, releases, None, order),
  }
}

fn restore_previous(live: &Path, releases: &Path) -> Result<(), UpdateError> {
  let previous = optional(&releases.join(PREVIOUS))?;
  let saved = previous.ok_or(UndoFault::Absent)?;
  restore_release(live, releases, saved.trim())
}

fn install_requested(
  live: &Path,
  releases: &Path,
  tag: Option<&str>,
  order: Option<approval::Order>,
) -> Result<(), UpdateError> {
  let selected = release(tag, fetch_release)?;
  let installed = marker(live)?;
  check_release_layout(live, &selected, installed.as_ref())?;
  verify_order(live, &selected, order)?;
  install_if_changed(live, releases, &selected, installed)
}

fn verify_order(
  live: &Path,
  release: &Release,
  order: Option<approval::Order>,
) -> Result<(), UpdateError> {
  match order {
    Some(requested) => validate_order(live, release, &requested),
    None => Ok(()),
  }
}

fn install_if_changed(
  live: &Path,
  releases: &Path,
  release: &Release,
  installed: Option<(String, String)>,
) -> Result<(), UpdateError> {
  match installed {
    Some((tag, commit)) => {
      let current = installed_version(live, (&tag, &commit))?;

      match Equality::from(version(&release.tag) == Ok(current)) {
        Equality::Equal => {
          println!("Console is on {tag}.");
          return Ok(());
        }
        Equality::Unequal => {}
      }
    }
    None => {}
  }

  install_in_new_slot(live, releases, release)
}

fn installed_version(live: &Path, (tag, commit): (&str, &str)) -> Result<Version, UpdateError> {
  let head = git(live, &["rev-parse", "HEAD"])?;

  match Equality::from(head == commit) {
    Equality::Equal => {
      recorded_version(tag).map_err(|_| UpdateError::from("invalid installed release record"))
    }
    Equality::Unequal => Err(UpdateError::from(
      "the current checkout has diverged from its installed release",
    )),
  }
}

fn install_in_new_slot(
  live: &Path,
  releases: &Path,
  release: &Release,
) -> Result<(), UpdateError> {
  use console_operating_system::identifiers::{SystemRandomness, reserve_identifier};

  let process = std::process::id();
  let id = reserve_identifier::<ReleaseSlot<'static>>(&mut SystemRandomness, |candidate| {
    let Ok(bits) = candidate.bits();
    claim_release_slot(releases, &format!("release-{process}-{bits}"))
  })?;
  let Ok(bits) = id.bits();
  let slot = format!("release-{process}-{bits}");
  install_release(live, releases, &slot, release)
}

fn claim_release_slot(
  releases: &Path,
  name: &str,
) -> std::io::Result<console_operating_system::identifiers::Claim> {
  use console_operating_system::identifiers::Claim;
  let slot = ReleaseSlot::parse(name).map_err(|_| ErrorKind::InvalidInput)?;

  match LocalFiles::run(filesystem::create_directory(releases.join(slot))) {
    Ok(()) => Ok(Claim::Reserved),
    Err(fault) => match Equality::from(fault.kind() == ErrorKind::AlreadyExists) {
      Equality::Equal => Ok(Claim::Occupied),
      Equality::Unequal => Err(fault),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
fn release_time<'clock, Dependency: WallClock>()
-> impl Effect<Duration, UpdateError, &'clock Dependency> {
  |clock: &mut &'clock Dependency| {
    let Ok(reading) = wall_time().run(clock);

    match reading {
      UnixTime::SinceEpoch(duration) => Ok(duration),
      UnixTime::BeforeEpoch(_) => Err(UpdateError::from(
        "the system clock is before the Unix epoch",
      )),
    }
  }
}

fn check_checkout(live: &Path) -> Result<(), UpdateError> {
  let current = checkout_revision(live)?;

  match Presence::from(current.is_some()) {
    Presence::Absent => Ok(()),
    Presence::Present => check_git(live),
  }
}

fn check_git(live: &Path) -> Result<(), UpdateError> {
  let status = git(live, &["status", "--porcelain"])?;

  match status.as_str() {
    "" => Ok(()),
    _ => Err(UpdateError::from(
      "the current checkout has uncommitted changes",
    )),
  }
}

fn validate_order(
  live: &Path,
  release: &Release,
  order: &approval::Order,
) -> Result<(), UpdateError> {
  const CHANGED: &str = "the selected release changed. Open Console Updates again";

  let matches_order = match &order.action {
    approval::Action::Install(tag) => *tag == release.tag,
    approval::Action::Undo(_) | approval::Action::SystemUpgrade => false,
  };

  match Validation::from(matches_order) {
    Validation::Accepted => {}
    Validation::Rejected => return Err(UpdateError::from(CHANGED)),
  }

  let age = newer(live, &release.tag)?;

  match age {
    ReleaseAge::Available => Ok(()),
    ReleaseAge::Current => Err(UpdateError::from(CHANGED)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
  major: u32,
  minor: u32,
  patch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InvalidVersion;

const FIRST_SHARED_RELEASE: Version = Version {
  major: 0,
  minor: 1,
  patch: 13,
};

fn check_release_layout(
  live: &Path,
  release: &Release,
  installed: Option<&(String, String)>,
) -> Result<(), UpdateError> {
  match Validation::from(cfg!(target_arch = "x86_64")) {
    Validation::Accepted => {}
    Validation::Rejected => {
      return Err(UpdateError::from(
        "the published Console bundle requires x86-64 Linux",
      ));
    }
  }

  check_release_layout_continued(live, release, installed)
}

fn check_release_layout_continued(
  live: &Path,
  release: &Release,
  installed: Option<&(String, String)>,
) -> Result<(), UpdateError> {
  let offered = version(&release.tag).map_err(|_| "invalid offered release tag")?;
  let compatible = match offered.cmp(&FIRST_SHARED_RELEASE) {
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => true,
    std::cmp::Ordering::Less => matches!(
      (
        live == Path::new(console_repository::DEVICE_ROOT),
        installed
      ),
      (true, Some(_))
    ),
  };

  match Validation::from(compatible) {
    Validation::Accepted => Ok(()),
    Validation::Rejected => Err(UpdateError::from(format!(
      "{} predates shared Console updates. This installation requires console-v0.1.13 or later.",
      release.tag
    ))),
  }
}

fn version(tag: &str) -> Result<Version, InvalidVersion> {
  let numbers = tag.strip_prefix(TAG_PREFIX).ok_or(InvalidVersion)?;
  parse_version(numbers)
}

fn recorded_version(tag: &str) -> Result<Version, InvalidVersion> {
  let numbers = tag
    .strip_prefix(TAG_PREFIX)
    .or_else(|| tag.strip_prefix(LEGACY_TAG_PREFIX))
    .ok_or(InvalidVersion)?;
  parse_version(numbers)
}

fn parse_version(numbers: &str) -> Result<Version, InvalidVersion> {
  let mut parts = numbers.split('.');
  let parse = |part: Option<&str>| {
    let digits = part.ok_or(InvalidVersion)?;
    digits.parse::<u32>().map_err(|_| InvalidVersion)
  };
  let major = parse(parts.next())?;
  let minor = parse(parts.next())?;
  let patch = parse(parts.next())?;

  let is_none_validation = match Validation::from(parts.next().is_none()) {
    Validation::Accepted => Validation::from(numbers == format!("{major}.{minor}.{patch}")),
    Validation::Rejected => Validation::Rejected,
  };

  match is_none_validation {
    Validation::Accepted => Ok(Version {
      major,
      minor,
      patch,
    }),
    Validation::Rejected => Err(InvalidVersion),
  }
}

fn check(live: &Path, releases: &Path, pending: Option<&str>) -> Result<(), UpdateError> {
  match Presence::from(pending.is_some()) {
    Presence::Present => {
      println!("A release is pending. Run console-update as root to resume it.");
      return Ok(());
    }
    Presence::Absent => {}
  }

  let latest = latest_update(live)?;

  match latest {
    Some(release) => offer_update(releases, &release.tag, notify_update),
    None => {
      println!("Console is up to date.");
      Ok(())
    }
  }
}

fn offer_update(
  releases: &Path,
  tag: &str,
  notify: impl Fn(&str) -> Result<Delivery, UpdateError>,
) -> Result<(), UpdateError> {
  use notices::{Effect, Notice, Report, State};

  let Ok(first) = Notice::initialize(&(), None);
  let outcome = Notice::run_effects(first, 3, &mut (), |(), effect| match effect {
    Effect::Inspect => Report::Inspected(notice_eligibility(releases, tag)),
    Effect::Post => Report::Posted(notify(tag)),
    Effect::Remember => Report::Remembered(write(&releases.join(NOTICED), tag)),
  });

  match outcome {
    Ok(State::Finished(result)) => result,
    Ok(State::Inspecting | State::Posting | State::Remembering) | Err(_) => {
      Err(UpdateError::from("update notification did not finish"))
    }
  }
}

fn notice_eligibility(releases: &Path, tag: &str) -> Result<notices::Eligibility, UpdateError> {
  use notices::Eligibility;

  let held = optional(&releases.join(HELD))?;
  let available = version(tag).map_err(|_| "invalid offered release tag")?;
  let held_back = match held {
    Some(saved_tag) => match recorded_version(saved_tag.trim()) {
      Ok(held_version) => held_version >= available,
      Err(InvalidVersion) => false,
    },
    None => false,
  };

  match Eligibility::from(held_back) {
    Eligibility::Suppressed => return Ok(Eligibility::Suppressed),
    Eligibility::Offer => {}
  }

  let seen = optional(&releases.join(NOTICED))?;
  Ok(Eligibility::from(seen.as_deref().is_some_and(|seen_tag| {
    recorded_version(seen_tag.trim()) == Ok(available)
  })))
}

fn notify_update(tag: &str) -> Result<Delivery, UpdateError> {
  let Ok(systemctl) = Program::Systemctl.name();
  let daemon = notify_update_daemon(systemctl)?;

  match daemon.status.code() {
    Some(0) => {}
    Some(_) | None => return Ok(Delivery::Deferred),
  }

  let body = format!("{tag} is available. Open Console Updates to choose when to install it.");
  let options = console_notifications_client::delivery::Options {
    app_name: Some("Console Updates"),
    expire_ms: Some(0),
    ..Default::default()
  };
  let Ok(arguments) = options.invocation("Console update available", Some(&body));
  let mut notify = desktop_command()?;
  LocalUpdates::run(checked(notify.args(arguments)))?;
  Ok(Delivery::Posted)
}

fn notify_update_daemon(systemctl: &str) -> Result<std::process::Output, UpdateError> {
  let mut desktop = desktop_command()?;
  desktop.args([
    systemctl,
    "--user",
    "is-active",
    "--quiet",
    "console-notify.service",
  ]);
  let daemon = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut desktop,
  )?;
  Ok(daemon)
}

enum ReleaseAge {
  Available,
  Current,
}

impl From<bool> for ReleaseAge {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Available,
      false => Self::Current,
    }
  }
}

fn newer(live: &Path, tag: &str) -> Result<ReleaseAge, UpdateError> {
  let installed = marker(live)?;
  let available = version(tag).map_err(|_| "invalid offered release tag")?;
  let offered = match installed {
    Some((current, _)) => {
      let installed_version =
        recorded_version(&current).map_err(|_| "invalid installed release record")?;
      available > installed_version
    }
    None => true,
  };

  Ok(ReleaseAge::from(offered))
}

fn latest_update(live: &Path) -> Result<Option<Release>, UpdateError> {
  let latest = release(None, fetch_release)?;
  let age = latest_update_age(live, &latest)?;

  Ok(match age {
    ReleaseAge::Available => Some(latest),
    ReleaseAge::Current => None,
  })
}

fn latest_update_age(live: &Path, latest: &Release) -> Result<ReleaseAge, UpdateError> {
  let installed = marker(live)?;
  check_release_layout(live, latest, installed.as_ref())?;
  let age = newer(live, &latest.tag)?;
  Ok(age)
}

fn print_available(live: &Path) -> Result<(), UpdateError> {
  let available = latest_update(live)?;

  match available {
    Some(release) => println!("{}", release.tag),
    None => {}
  }

  Ok(())
}

fn release(
  tag: Option<&str>,
  fetch: impl Fn(Option<&str>) -> Result<release_metadata::GitHubRelease, UpdateError>,
) -> Result<Release, UpdateError> {
  use release_metadata::Publication;

  let published = fetch(tag)?;

  match (tag, &published.publication, published.tag_name.as_str()) {
    (None, Publication::ImmutableRelease, "legion-go-v0.1.7") => {
      let canonical = Some("console-v0.1.7");
      let canonical_release = fetch(canonical)?;
      parse_release(canonical_release, canonical)
    }
    _ => parse_release(published, tag),
  }
}

fn fetch_release(tag: Option<&str>) -> Result<release_metadata::GitHubRelease, UpdateError> {
  let url = match tag {
    Some(tag_2) => format!("{RELEASE_API}/tags/{tag}", tag = tag_2),
    None => format!("{RELEASE_API}/latest"),
  };
  let Ok(mut metadata) = curl(&url);
  let maximum = release_metadata::MAX_METADATA.to_string();
  metadata
    .args([
      "--max-filesize",
      &maximum,
      "--retry",
      "0",
      "--write-out",
      release_metadata::CURL_REPLY,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  let request = console_operating_system::Effect::run(forked(), &mut metadata)?;
  fetch_release_response(request)
}

fn fetch_release_response(
  request: console_operating_system::program_lifetime::Forked,
) -> Result<release_metadata::GitHubRelease, UpdateError> {
  let response = finished(request, None)?;

  match response.status {
    ExitStatus::Success => release_metadata::decode(response.output.as_bytes()),
    ExitStatus::Failure(Some(CURL_COULD_NOT_RESOLVE_HOST)) => Err(UpdateError::from(
      "Could not resolve api.github.com. Check your connection and try again.",
    )),
    ExitStatus::Failure(Some(CURL_HTTP_ERROR)) => {
      let Ok(reading) = wall_time().run(&mut &SystemWallClock);
      let Ok(now) = reading.since_epoch_or_zero();
      let Ok(fault) = release_metadata::http_fault(&response.error_output, now.as_secs());

      Err(fault)
    }
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      let Ok(detail) = release_metadata::curl_diagnostic(&response.error_output);

      Err(UpdateError::from(format!(
        "GitHub release metadata: {detail}"
      )))
    }
  }
}

fn parse_release(
  published: release_metadata::GitHubRelease,
  requested: Option<&str>,
) -> Result<Release, UpdateError> {
  use release_metadata::Publication;

  let unsuitable = "GitHub did not report an immutable release with a Console bundle";

  match published.publication {
    Publication::ImmutableRelease => {}
    Publication::Ineligible => return Err(UpdateError::from(unsuitable)),
  }

  let _tag_version = version(&published.tag_name)
    .map_err(|_| "GitHub returned invalid Console release metadata")?;
  let mut uploaded = published.assets.into_iter().reject(|asset| {
    !matches!(
      (asset.name.as_str(), asset.state.as_str()),
      (CONSOLE_BUNDLE, "uploaded")
    )
  });
  let asset = uploaded.next().ok_or(unsuitable)?;

  match Presence::from(uploaded.next().is_some()) {
    Presence::Present => {
      return Err(UpdateError::from(
        "GitHub did not report exactly one release bundle",
      ));
    }
    Presence::Absent => {}
  }

  let digest = asset
    .digest
    .as_deref()
    .and_then(|digest| digest.strip_prefix("sha256:"))
    .ok_or("the release has no SHA-256 digest")?;
  let bytes = asset.size.ok_or("the release has no asset size")?;

  let valid = match (requested.is_none_or(|tag| tag == published.tag_name), bytes) {
    (true, 1..2_147_483_648) => matches!(hex::<64>(digest), Ok(Hex::Valid)),
    _ => false,
  };

  match Validation::from(valid) {
    Validation::Rejected => {
      return Err(UpdateError::from(
        "GitHub returned invalid Console release metadata",
      ));
    }
    Validation::Accepted => {}
  }

  Ok(Release {
    tag: published.tag_name,
    digest: digest.to_owned(),
    bytes,
  })
}

#[must_use]
fn curl(url: &str) -> Result<Command, Never> {
  let Ok(mut curl) = Program::Curl.command();
  curl.args([
    "--fail",
    "--silent",
    "--show-error",
    "--location",
    "--proto",
    "=https",
    "--proto-redir",
    "=https",
    "--connect-timeout",
    "15",
    "--max-time",
    "600",
    "--retry",
    "2",
    url,
  ]);
  Ok(curl)
}

fn install_release(
  live: &Path,
  releases: &Path,
  slot: &str,
  release: &Release,
) -> Result<(), UpdateError> {
  use installation::{Effect, Installation, State};

  let storage = ReleaseSlot::parse(slot)?;
  let stage = releases.join(storage);
  let Ok(first) = Installation::initialize(&(), None);
  let mut progress = ProgressNotice::default();
  let outcome = Installation::run_effects(first, 3, &mut progress, |notice, effect| {
    let (title, expiry) = match effect {
      Effect::Download => ("Downloading Console update", Some(PREPARATION_NOTICE_MS)),
      Effect::Verify => ("Verifying Console update", Some(PREPARATION_NOTICE_MS)),
      Effect::Install => ("Installing Console update", None),
    };
    println!("{title} {}.", release.tag);
    let Ok(()) = notice.show(Progress {
      title,
      release: &release.tag,
      expire_ms: expiry,
    });

    let result = match effect {
      Effect::Download => download_release(&stage, release),
      Effect::Verify => verify_bundle(&stage, release),
      Effect::Install => begin(live, releases, slot),
    };

    match result {
      Err(fault) => {
        let failure_title = match effect {
          Effect::Download | Effect::Verify => "Could not prepare Console update",
          Effect::Install => "Could not install Console update",
        };
        let Ok(()) = notice.show(Progress {
          title: failure_title,
          release: &release.tag,
          expire_ms: None,
        });

        match discard_failed_stage(releases, &stage, slot) {
          Ok(()) => {}
          Err(cleanup) => {
            eprintln!("console-update: could not clean up the failed release: {cleanup}")
          }
        }

        Err(fault)
      }
      Ok(()) => Ok(()),
    }
  });

  match outcome {
    Ok(State::Finished(result)) => result,
    Ok(State::Downloading | State::Verifying | State::Installing) | Err(_) => {
      Err(UpdateError::from("the release installation did not finish"))
    }
  }
}

fn discard_failed_stage(releases: &Path, stage: &Path, slot: &str) -> Result<(), UpdateError> {
  let pending = optional(&releases.join(PENDING))?;
  let previous = optional(&releases.join(PREVIOUS))?;
  let in_use = [
    pending.as_deref().and_then(|record| record.lines().next()),
    previous.as_deref().map(str::trim),
  ]
  .contains(&Some(slot));

  match Presence::from(in_use) {
    Presence::Present => Ok(()),
    Presence::Absent => remove_release_slot(stage),
  }
}

fn remove_release_slot(stage: &Path) -> Result<(), UpdateError> {
  match LocalFiles::run(filesystem::remove_folder_tree(stage)) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(UpdateError::from(fault))
      }
    },
  }
}

#[derive(Default)]
struct ProgressNotice {
  id: Option<u32>,
}

struct Progress<'a> {
  title: &'a str,
  release: &'a str,
  expire_ms: Option<u32>,
}

impl ProgressNotice {
  fn show(
    &mut self,
    Progress {
      title,
      release,
      expire_ms,
    }: Progress<'_>,
  ) -> Result<(), Never> {
    let options = console_notifications_client::delivery::Options {
      app_name: Some("Console Updates"),
      expire_ms,
      id_output: console_notifications_client::delivery::IdOutput::Requested,
      replace_id: self.id,
      ..Default::default()
    };
    let Ok(arguments) = options.invocation(title, Some(release));

    match desktop_command()
      .and_then(|mut desktop| LocalUpdates::run(output(desktop.args(arguments))))
    {
      Ok(reply) => {
        self.id = match reply.parse() {
          Ok(id) => Some(id),
          Err(fault) => {
            eprintln!("console-update: could not read the progress notification ID: {fault}");
            None
          }
        };
      }
      Err(fault) => eprintln!("console-update: could not show update progress: {fault}"),
    }

    Ok(())
  }
}

fn download(stage: &Path, release: &Release) -> Result<(), UpdateError> {
  let archive = stage.join(STAGED_BUNDLE);
  let tag = &release.tag;
  let url = format!("{REPOSITORY}/releases/download/{tag}/{CONSOLE_BUNDLE}");
  let Ok(mut download) = curl(&url);
  LocalUpdates::run(checked(
    download
      .args(["--max-filesize", &release.bytes.to_string(), "--output"])
      .arg(&archive),
  ))
}

enum ReleaseDownload {
  Bundle,
  Checkout,
}

fn download_release(stage: &Path, release: &Release) -> Result<(), UpdateError> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let transfers = [ReleaseDownload::Bundle, ReleaseDownload::Checkout];
  let completed = cores.run(for_each(&transfers, |transfer| {
    let result = match transfer {
      ReleaseDownload::Bundle => download(stage, release),
      ReleaseDownload::Checkout => fetch_checkout(&stage.join("tree"), &release.tag),
    };
    result.map_err(|fault| fault.to_string())
  }))?;

  for result in completed {
    result?;
  }

  Ok(())
}

fn fetch_checkout(checkout: &Path, tag: &str) -> Result<(), UpdateError> {
  LocalFiles::run(filesystem::create_directory(checkout))?;
  let Ok(mut initialize) = Program::Git.command();
  LocalUpdates::run(checked(
    initialize.arg("-C").arg(checkout).args(["init", "--quiet"]),
  ))?;
  let tag_ref = format!("refs/tags/{tag}");
  git(
    checkout,
    &[
      "-c",
      "http.lowSpeedLimit=100",
      "-c",
      "http.lowSpeedTime=30",
      "fetch",
      "--quiet",
      "--no-tags",
      REPOSITORY,
      &tag_ref,
    ],
  )?;
  git(checkout, &["checkout", "--quiet", "--detach", "FETCH_HEAD"])?;

  Ok(())
}

fn verify_bundle(stage: &Path, release: &Release) -> Result<(), UpdateError> {
  let archive = stage.join(STAGED_BUNDLE);
  let Ok(mut checksum) = Program::Sha256sum.command();
  let digest = LocalUpdates::run(output(checksum.arg(&archive)))?;
  let unpacked = verify_bundle_unpacked(stage, release, &archive, &digest)?;
  let checkout = stage.join("tree");
  let commit = verify_bundle_commit(&unpacked, &checkout)?;
  LocalFiles::run(filesystem::rename(
    unpacked.join("bin"),
    checkout.join("target/release"),
  ))?;
  write(
    &checkout.join(MARK),
    &format!("{}\n{commit}\n", release.tag),
  )?;
  verify_bundle_with_unpacked(archive, unpacked)
}

fn verify_bundle_unpacked(
  stage: &Path,
  release: &Release,
  archive: &PathBuf,
  digest: &String,
) -> Result<PathBuf, UpdateError> {
  let file = LocalFiles::run(filesystem::metadata(archive))?;
  let same = (file.len(), digest.split_whitespace().next())
    == (release.bytes, Some(release.digest.as_str()));

  match Equality::from(same) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(UpdateError::from(
        "the download does not match GitHub's published asset digest",
      ));
    }
  }

  let unpacked = unpack_bundle(stage)?;
  Ok(unpacked)
}

fn verify_bundle_commit(unpacked: &PathBuf, checkout: &PathBuf) -> Result<String, UpdateError> {
  let commit = git(checkout, &["rev-parse", "HEAD"])?;
  let unpacked_revision = LocalFiles::run(filesystem::read_text(unpacked.join("revision")))?;

  match Equality::from(unpacked_revision.trim() == commit) {
    Equality::Unequal => {
      return Err(UpdateError::from(
        "the bundle was built from a different commit than the published tag",
      ));
    }
    Equality::Equal => {}
  }

  LocalFiles::run(filesystem::create_directory(checkout.join("target")))?;
  Ok(commit)
}

fn verify_bundle_with_unpacked(archive: PathBuf, unpacked: PathBuf) -> Result<(), UpdateError> {
  LocalFiles::run(filesystem::remove_file(archive))?;
  LocalFiles::run(filesystem::remove_folder_tree(unpacked))?;
  Ok(())
}

fn unpack_bundle(stage: &Path) -> Result<PathBuf, UpdateError> {
  let archive = stage.join(STAGED_BUNDLE);
  let Ok(mut list) = Program::Tar.command();
  list
    .env("LC_ALL", "C")
    .env_remove("TAR_OPTIONS")
    .args(["--numeric-owner", "--quoting-style=escape", "-tvzf"])
    .arg(&archive);
  let listing = LocalUpdates::run(output(&mut list))?;
  let members = unpack_bundle_members(&listing)?;

  let unpacked = stage.join("unpacked");
  LocalFiles::run(filesystem::create_directory(&unpacked))?;
  LocalFiles::run(filesystem::create_directory(unpacked.join("bin")))?;
  extract_bundle_members(&archive, &unpacked, &members)?;

  Ok(unpacked)
}

fn unpack_bundle_members(listing: &str) -> Result<BTreeMap<BundleMember<'_>, u64>, UpdateError> {
  let members = bundle_members(listing)?;

  let Ok(console) = InternalProgram::Console.name();
  let Ok(updater) = InternalProgram::Update.name();
  let required = match Validation::from(members.contains_key(&BundleMember("revision"))) {
    Validation::Rejected => false,
    Validation::Accepted => [console, updater]
      .into_iter()
      .all(|program| members.contains_key(&BundleMember(&format!("bin/{program}")))),
  };

  match Validation::from(required) {
    Validation::Accepted => {}
    Validation::Rejected => {
      return Err(UpdateError::from(
        "the bundle is missing its revision or one of its installers",
      ));
    }
  }

  Ok(members)
}

fn bundle_members(listing: &str) -> Result<BTreeMap<BundleMember<'_>, u64>, UpdateError> {
  let mut members = BTreeMap::new();
  let mut total = 0_u64;

  for line in listing.lines() {
    let (member, size) = bundle_entry(line)?;
    let count = u32::try_from(members.len())?;
    total = total.within_limits_add(size);

    match (
      count.cmp(&MAX_BUNDLE_MEMBERS),
      total.cmp(&MAX_EXPANDED_BUNDLE_BYTES),
    ) {
      (std::cmp::Ordering::Less, std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {}
      (_, _) => {
        return Err(UpdateError::from(
          "the released bundle exceeds its extraction budget",
        ));
      }
    }

    match members.entry(member) {
      Entry::Vacant(slot) => {
        let _listed = slot.insert(size);
      }
      Entry::Occupied(_) => {
        return Err(UpdateError::from(format!(
          "duplicate released bundle member {:?}",
          member.0,
        )));
      }
    }
  }

  Ok(members)
}

fn bundle_entry(line: &str) -> Result<(BundleMember<'_>, u64), UpdateError> {
  let mut fields = line.split_ascii_whitespace();
  let header = [
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
    fields.next(),
  ];
  let (path, size) = match header {
    [
      Some(mode),
      Some(_owner),
      Some(size),
      Some(_date),
      Some(_time),
      Some(path),
      None,
    ] => {
      match mode.as_bytes() {
        [b'-', ..] => {}
        _non_regular => {
          return Err(UpdateError::from(format!(
            "bundle member {path:?} is not a regular file"
          )));
        }
      }

      let bytes = size
        .parse::<u64>()
        .map_err(|fault| format!("invalid size for bundle member {path:?}: {fault}"))?;

      (path, bytes)
    }
    _invalid => {
      return Err(UpdateError::from(
        "the bundle directory contains an invalid entry",
      ));
    }
  };
  bundle_entry_with_size(path, size)
}

fn bundle_entry_with_size(path: &str, size: u64) -> Result<(BundleMember<'_>, u64), UpdateError> {
  let member = BundleMember::parse(path)?;
  let length = u32::try_from(path.len())?;

  match length.cmp(&MAX_BUNDLE_NAME_BYTES) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Ok((member, size)),
    std::cmp::Ordering::Greater => Err(UpdateError::from(
      "a bundle member name exceeds its length limit",
    )),
  }
}

fn extract_bundle_members(
  archive: &Path,
  unpacked: &Path,
  members: &BTreeMap<BundleMember<'_>, u64>,
) -> Result<(), UpdateError> {
  let Ok(mut tar) = Program::Tar.command();
  LocalUpdates::run(checked(
    tar
      .env_remove("TAR_OPTIONS")
      .args([
        "--no-same-owner",
        "--no-same-permissions",
        "--keep-old-files",
        "-xzf",
      ])
      .arg(archive)
      .arg("-C")
      .arg(unpacked)
      .arg("--")
      .args(members.keys().map(|member| member.0)),
  ))?;

  for (entry, expected) in members {
    let file = LocalFiles::run(filesystem::link_metadata(unpacked.join(entry)))?;

    match (file.is_file().then_some(()), file.len().cmp(expected)) {
      (Some(()), std::cmp::Ordering::Equal) => {}
      (_, _) => {
        return Err(UpdateError::from(format!(
          "bundle member {:?} differs from its listing",
          entry.0
        )));
      }
    }
  }

  Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BundleMember<'a>(&'a str);

impl<'a> BundleMember<'a> {
  fn parse(path: &'a str) -> Result<Self, UpdateError> {
    let program = path.strip_prefix("bin/").is_some_and(|name| {
      name.as_bytes().first().is_some_and(|_| {
        name
          .bytes()
          .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
      })
    });

    match (
      Validation::from(path == "revision"),
      Validation::from(program),
    ) {
      (Validation::Accepted, _) | (_, Validation::Accepted) => Ok(Self(path)),
      (Validation::Rejected, Validation::Rejected) => Err(UpdateError::from(format!(
        "unexpected bundle member {path:?}"
      ))),
    }
  }
}

impl AsRef<Path> for BundleMember<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

fn slot_path(releases: &Path, slot: &str) -> Result<PathBuf, UpdateError> {
  let storage = ReleaseSlot::parse(slot)?;

  Ok(releases.join(storage).join("tree"))
}

fn checkout_revision(root: &Path) -> Result<Option<String>, UpdateError> {
  match LocalFiles::run(filesystem::link_metadata(root)) {
    Ok(metadata) => match DirectoryKind::from(metadata.is_dir()) {
      DirectoryKind::Directory => {
        let _repository = LocalFiles::run(filesystem::metadata(root.join(".git")))
          .map_err(|fault| format!("{} is not a Console checkout: {fault}", root.display()))?;
        git(root, &["rev-parse", "--verify", "HEAD"]).map(Some)
      }
      DirectoryKind::Other => Err(UpdateError::from(format!(
        "{} is not a Console checkout",
        root.display()
      ))),
    },
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(None),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(UpdateError::from(fault))
      }
    },
  }
}

fn previous_release(
  live: &Path,
  releases: &Path,
) -> Result<Option<PreviousRelease>, UpdateError> {
  let previous = optional(&releases.join(PREVIOUS))?;
  let slot = match previous.as_deref() {
    Some(slot) => slot.trim(),
    None => return Ok(None),
  };
  let checkout = slot_path(releases, slot)?;
  let revision = git(&checkout, &["rev-parse", "HEAD"])?;
  let current = git(live, &["rev-parse", "HEAD"])?;

  match Equality::from(current == revision) {
    Equality::Equal => return Ok(None),
    Equality::Unequal => {}
  }

  previous_release_with_revision(slot, &checkout, revision)
}

fn previous_release_with_revision(
  slot: &str,
  checkout: &Path,
  revision: String,
) -> Result<Option<PreviousRelease>, UpdateError> {
  let installed = marker(checkout)?;
  let label = match installed {
    Some((tag, _)) => tag,
    None => "Previous installation".to_owned(),
  };
  Ok(Some(PreviousRelease {
    target: format!("undo:{slot}:{revision}"),
    label,
  }))
}

fn report_previous(
  live: &Path,
  releases: &Path,
  pending: Option<&str>,
) -> Result<(), UpdateError> {
  match pending {
    Some(record) => {
      report_previous_for_record(live, releases, record)?;
    }
    None => {
      report_previous_previous_release(live, releases)?;
    }
  }

  Ok(())
}

fn report_previous_for_record(
  live: &Path,
  releases: &Path,
  record: &str,
) -> Result<(), UpdateError> {
  let change = Switch::read(record)?;
  let resumable = resumable_tag(live, releases, &change)?;

  match resumable {
    Some(tag) => println!("resume\n{tag}"),
    None => println!("pending"),
  }

  Ok(())
}

fn report_previous_previous_release(live: &Path, releases: &Path) -> Result<(), UpdateError> {
  let previous = previous_release(live, releases)?;

  match previous {
    Some(previous_release) => {
      println!("{}\n{}", previous_release.target, previous_release.label)
    }
    None => println!("none"),
  }

  Ok(())
}

fn undo(live: &Path, releases: &Path, expected: &str) -> Result<(), UpdateError> {
  let previous = previous_release(live, releases)?;
  let saved = previous.ok_or(UndoFault::Absent)?;

  match Equality::from(expected == saved.target) {
    Equality::Unequal => return Err(UpdateError::from(UndoFault::Modified)),
    Equality::Equal => {}
  }

  let slot = undo_target(&saved.target)?;
  restore_release(live, releases, slot)
}

fn restore_release(live: &Path, releases: &Path, slot: &str) -> Result<(), UpdateError> {
  remember_held(live, releases)?;
  println!("Restoring the previous Console release.");
  begin(live, releases, slot)
}

impl Switch {
  fn read(text: &str) -> Result<Self, UpdateError> {
    let [slot, saved_before, after, action]: [&str; 4] = text
      .lines()
      .collect::<Vec<_>>()
      .try_into()
      .map_err(|_| "invalid pending release record")?;

    let before = Self::read_saved_before(saved_before)?;

    let Ok(validation) = Self::read_validation(after, before);

    match validation {
      Validation::Rejected => {
        return Err(UpdateError::from("invalid pending release record"));
      }
      Validation::Accepted => {}
    }

    let direction = Self::read_direction(action, before)?;

    Ok(Self {
      slot: slot.to_owned(),
      before: before.map(str::to_owned),
      after: after.to_owned(),
      direction,
    })
  }

  fn read_validation(
    after: &str,
    before: Option<&str>,
  ) -> core::result::Result<Validation, Never> {
    Ok(
      match Validation::from(matches!(hex::<40>(after), Ok(Hex::Valid))) {
        Validation::Accepted => Validation::from(before != Some(after)),
        Validation::Rejected => Validation::Rejected,
      },
    )
  }

  fn read_saved_before(saved_before: &str) -> Result<Option<&str>, UpdateError> {
    Ok(match saved_before {
      "-" => None,
      commit => match hex::<40>(commit) {
        Ok(Hex::Valid) => Some(commit),
        Ok(Hex::Invalid) => return Err(UpdateError::from("invalid pending release record")),
      },
    })
  }

  fn read_direction(action: &str, before: Option<&str>) -> Result<Direction, UpdateError> {
    Ok(match (action, before) {
      ("apply", _) => Direction::Apply,
      ("restore", Some(_)) => Direction::Restore,
      _ => return Err(UpdateError::from("invalid pending release record")),
    })
  }

  fn record(&self, releases: &Path) -> Result<(), UpdateError> {
    let action = match self.direction {
      Direction::Apply => "apply",
      Direction::Restore => "restore",
    };
    let before = match self.before.as_deref() {
      Some(revision) => revision,
      None => "-",
    };
    let record = format!("{}\n{before}\n{}\n{action}\n", self.slot, self.after);
    write(&releases.join(PENDING), &record)
  }
}

fn begin(live: &Path, releases: &Path, slot: &str) -> Result<(), UpdateError> {
  let other = slot_path(releases, slot)?;
  let before = checkout_revision(live)?;
  let after = git(&other, &["rev-parse", "HEAD"])?;

  match Equality::from(before.as_deref() == Some(after.as_str())) {
    Equality::Equal => {
      println!("The checkout already has this release's revision.");
      return Ok(());
    }
    Equality::Unequal => {}
  }

  begin_change(live, releases, slot, before, after)
}

fn begin_change(
  live: &Path,
  releases: &Path,
  slot: &str,
  before: Option<String>,
  after: String,
) -> Result<(), UpdateError> {
  match (&before, live == Path::new(RELEASE_ROOT)) {
    (None, true) => prepare_configuration_directory(Path::new(console_repository::DEVICE_ROOT))?,
    (None, false) => return Err(UpdateError::from("the current Console checkout is missing")),
    (Some(_), _) => {}
  }

  let change = Switch {
    slot: slot.to_owned(),
    before,
    after,
    direction: Direction::Apply,
  };
  change.record(releases)?;
  settle(live, releases, change)
}

fn prepare_configuration_directory(path: &Path) -> Result<(), UpdateError> {
  match LocalFiles::run(filesystem::create_directory(path)) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&ErrorKind::AlreadyExists) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(UpdateError::from(fault));
      }
    },
  }

  prepare_configuration_directory_continued(path)
}

fn prepare_configuration_directory_continued(path: &Path) -> Result<(), UpdateError> {
  let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
  let writable_by_root = matches!(
    (metadata.is_dir(), metadata.uid(), metadata.mode() & 0o022),
    (true, 0, 0)
  );

  match Validation::from(writable_by_root) {
    Validation::Accepted => Ok(()),
    Validation::Rejected => Err(UpdateError::from(
      "the Console configuration directory must be controlled by root",
    )),
  }
}

fn settle(live: &Path, releases: &Path, mut change: Switch) -> Result<(), UpdateError> {
  const MAX_EFFECTS_WITH_RESTORE: u32 = 7;
  let other = slot_path(releases, &change.slot)?;
  let Ok(first) = ReleaseSwitch::initialize(&change.direction, None);
  let outcome = ReleaseSwitch::run_effects(
    first,
    MAX_EFFECTS_WITH_RESTORE,
    &mut change,
    |pending, effect| match switch_effect(live, releases, &other, pending, effect) {
      Ok(report) => report,
      Err(fault) => Report::Failed(fault),
    },
  );

  match outcome {
    Ok(State::Finished(result)) => result,
    Ok(
      State::Activating
      | State::Verifying(_)
      | State::CheckingFailure(_)
      | State::RecordingRestore(_)
      | State::Restoring(_)
      | State::Finalizing(_),
    )
    | Err(_) => Err(UpdateError::from("the release switch did not finish")),
  }
}

fn switch_effect(
  live: &Path,
  releases: &Path,
  other: &Path,
  change: &mut Switch,
  effect: SwitchEffect,
) -> Result<Report, UpdateError> {
  match effect {
    SwitchEffect::Activate => Ok(Report::Activated(activate(
      live,
      other,
      Revisions {
        wanted: &change.after,
        previous: change.before.as_deref(),
      },
    ))),
    SwitchEffect::Verify => {
      let Ok(console) = InternalProgram::Console.path();
      Ok(Report::Verified(desktop_command().and_then(
        |mut command| check_desktop_health(command.args([console, "health"])),
      )))
    }
    SwitchEffect::ReadLiveRevision => observe_revision(live, change),
    SwitchEffect::RecordRestore => record_restore(live, releases, change),
    SwitchEffect::Restore => restore_checkout(live, other, change),
    SwitchEffect::Finalize(outcome) => {
      switch_effect_for_finalize(releases, other, change, outcome)
    }
  }
}

fn switch_effect_for_finalize(
  releases: &Path,
  other: &Path,
  change: &mut Switch,
  outcome: Finalize,
) -> Result<Report, UpdateError> {
  finalize_switch(releases, other, change, outcome)?;

  Ok(Report::Finalized)
}

fn observe_revision(live: &Path, change: &Switch) -> Result<Report, UpdateError> {
  let current = checkout_revision(live)?;
  let observed = match (
    current.as_deref() == Some(change.after.as_str()),
    &change.before,
  ) {
    (true, Some(_)) => LiveRevision::Requested,
    (true, None) => LiveRevision::FirstRelease,
    (false, _) => LiveRevision::Other,
  };

  Ok(Report::Observed(observed))
}

fn record_restore(
  live: &Path,
  releases: &Path,
  change: &mut Switch,
) -> Result<Report, UpdateError> {
  eprintln!("The release did not pass verification. Restoring the previous release.");
  remember_held(live, releases)?;
  change.direction = Direction::Restore;
  change.record(releases)?;

  Ok(Report::RestoreRecorded)
}

fn restore_checkout(live: &Path, other: &Path, change: &Switch) -> Result<Report, UpdateError> {
  let before = change
    .before
    .as_deref()
    .ok_or("the first release has no previous checkout")?;
  activate(
    live,
    other,
    Revisions {
      wanted: before,
      previous: Some(&change.after),
    },
  )?;

  Ok(Report::Restored)
}

fn check_desktop_health(command: &mut Command) -> Result<(), UpdateError> {
  command
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  let child = console_operating_system::Effect::run(forked(), command)?;
  let health = finished(child, None)?;

  match health.status {
    ExitStatus::Success => {
      print!("{}", health.output);
      eprint!("{}", health.error_output);

      Ok(())
    }
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      let output = health.output.replace("\x1b[31m", "").replace("\x1b[0m", "");
      let detail = match (output.trim(), health.error_output.trim()) {
        ("", "") => "The desktop health check gave no details.".to_owned(),
        ("", error) => error.to_owned(),
        (report, "") => report.to_owned(),
        (report, error) => format!("{report}\n{error}"),
      };

      Err(UpdateError::from(format!(
        "The desktop health check failed.\n{detail}"
      )))
    }
  }
}

fn finalize_switch(
  releases: &Path,
  other: &Path,
  change: &Switch,
  outcome: Finalize,
) -> Result<(), UpdateError> {
  match outcome {
    Finalize::Activated => {
      let retire = match Presence::from(change.before.is_some()) {
        Presence::Present => {
          let previous = optional(&releases.join(PREVIOUS))?;
          write(&releases.join(PREVIOUS), &change.slot)?;
          previous
        }
        Presence::Absent => {
          let stage = other.parent().ok_or("invalid release path")?;
          remove_release_slot(stage)?;
          None
        }
      };
      LocalFiles::run(filesystem::remove_file(releases.join(PENDING)))?;

      match retire.reject(|saved| saved.trim() == change.slot) {
        Some(saved) => {
          retire_release(releases, saved.trim())?;
        }
        None => {}
      }

      println!("Console release {} is active.", change.after);
    }
    Finalize::Restored => LocalFiles::run(filesystem::remove_file(releases.join(PENDING)))?,
    Finalize::FailedActivation => {
      LocalFiles::run(filesystem::remove_file(releases.join(PENDING)))?;
      let previous = optional(&releases.join(PREVIOUS))?;

      match Equality::from(
        previous
          .as_deref()
          .is_some_and(|slot| slot.trim() == change.slot),
      ) {
        Equality::Unequal => {
          let tree = other.parent().ok_or("invalid release path")?;
          LocalFiles::run(filesystem::remove_folder_tree(tree))?;
        }
        Equality::Equal => {}
      }
    }
  }

  Ok(())
}

fn retire_release(releases: &Path, slot: &str) -> Result<(), UpdateError> {
  let retired = slot_path(releases, slot)?;
  let known = marker(&retired)?;

  match Presence::from(known.is_some()) {
    Presence::Present => {
      retire_release_tree(&retired)?;
    }
    Presence::Absent => {}
  }

  Ok(())
}

fn retire_release_tree(retired: &PathBuf) -> Result<(), UpdateError> {
  let tree = retired.parent().ok_or("invalid retired release path")?;
  LocalFiles::run(filesystem::remove_folder_tree(tree))?;
  Ok(())
}

fn remember_held(live: &Path, releases: &Path) -> Result<(), UpdateError> {
  {
    let match_value = { marker(live)? };

    match match_value {
      Some((tag, _)) => {
        write(&releases.join(HELD), &tag)?;
      }
      ::core::option::Option::None => {}
    }
  }

  Ok(())
}

struct Revisions<'a> {
  wanted: &'a str,
  previous: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
enum Activation {
  Switch,
  Resume,
}

impl Revisions<'_> {
  fn activation(
    &self,
    live: Option<&str>,
    staged: Option<&str>,
  ) -> Result<Activation, UpdateError> {
    let wanted = Some(self.wanted);

    match (
      (live, staged) == (self.previous, wanted),
      (live, staged) == (wanted, self.previous),
    ) {
      (true, _) => Ok(Activation::Switch),
      (false, true) => Ok(Activation::Resume),
      _ => Err(UpdateError::from(
        "the checkout revisions changed while a release was pending",
      )),
    }
  }
}

fn activate(live: &Path, other: &Path, revisions: Revisions<'_>) -> Result<(), UpdateError> {
  let current = checkout_revision(live)?;
  let saved = checkout_revision(other)?;
  let activation = revisions.activation(current.as_deref(), saved.as_deref())?;

  let (target, old) = match activation {
    Activation::Switch => (other, live),
    Activation::Resume => (live, other),
  };
  let record = marker(target)?;
  let checkout = match Presence::from(record.is_some()) {
    Presence::Present => target,
    Presence::Absent => old,
  };
  const CONSOLE: &str = {
    let Ok(name) = InternalProgram::Console.name();
    name
  };
  let engine = checkout.join("target/release").join(CONSOLE);
  let Ok(mut apply) = activate_apply(live, engine);

  match activation {
    Activation::Switch => {
      apply.arg("--switch-from").arg(other);
    }
    Activation::Resume => {}
  }

  LocalUpdates::run(checked(&mut apply))?;
  activate_live(live, revisions)
}

fn activate_apply(live: &Path, engine: PathBuf) -> core::result::Result<Command, Never> {
  let Ok(mut apply) = console_device_external_programs::command_for(engine);
  apply.args(["apply", "--prebuilt"]);

  match Equality::from(live == Path::new(RELEASE_ROOT)) {
    Equality::Equal => {
      apply.arg("--root").arg(live);
    }
    Equality::Unequal => {}
  }

  Ok(apply)
}

fn activate_live(live: &Path, revisions: Revisions<'_>) -> Result<(), UpdateError> {
  let activated = git(live, &["rev-parse", "HEAD"])?;

  match Equality::from(activated == revisions.wanted) {
    Equality::Unequal => {
      return Err(UpdateError::from(
        "the manifest engine did not activate the requested checkout",
      ));
    }
    Equality::Equal => {}
  }

  Ok(())
}

fn desktop_command() -> Result<Command, UpdateError> {
  let account = desktop_account()?;
  let user = account
    .split(':')
    .next()
    .reject(|user| user.is_empty())
    .ok_or("the desktop account was not found")?;
  let Ok(mut command) = Program::Runuser.command();
  let Ok(env) = Program::Env.name();
  command.args([
    "-u",
    user,
    "--",
    env,
    "XDG_RUNTIME_DIR=/run/user/1000",
    "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus",
  ]);
  Ok(command)
}

fn desktop_account() -> Result<String, UpdateError> {
  let Ok(mut getent) = Program::Getent.command();
  LocalUpdates::run(output(getent.args(["passwd", "1000"])))
}

fn marker(root: &Path) -> Result<Option<(String, String)>, UpdateError> {
  let record = optional(&root.join(MARK))?;
  record
    .map(|text| {
      let [tag, commit]: [&str; 2] = text
        .lines()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "invalid installed release record")?;
      let _tag_version = recorded_version(tag).map_err(|_| "invalid installed release record")?;

      match hex::<40>(commit) {
        Ok(Hex::Invalid) => {
          return Err(UpdateError::from("invalid installed release record"));
        }
        Ok(Hex::Valid) => {}
      }

      Ok((tag.to_owned(), commit.to_owned()))
    })
    .transpose()
}

fn optional(path: &Path) -> Result<Option<String>, UpdateError> {
  match LocalFiles::run(filesystem::read_text(path)) {
    Ok(text) => Ok(Some(text)),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(None),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(UpdateError::from(fault))
      }
    },
  }
}

fn write(path: &Path, text: &str) -> Result<(), UpdateError> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    path,
    text.as_bytes(),
  ))
  .map_err(Into::into)
}

fn git(root: &Path, arguments: &[&str]) -> Result<String, UpdateError> {
  let Ok(mut command) = Program::Git.command();
  LocalUpdates::run(output(
    command
      .env("GIT_TERMINAL_PROMPT", "0")
      .arg("-C")
      .arg(root)
      .args(arguments),
  ))
}

enum DirectoryKind {
  Directory,
  Other,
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
  use console_core_arithmetic::WithinLimitsAdd;

  const TAG: &str = "console-v0.2.0";
  const DIGEST: &str = "aaaaaaaabbbbbbbbccccccccddddddddeeeeeeeeffffffff0000000011111111";

  #[test]
  fn update_requests_require_the_right_number_of_arguments() {
    assert!(matches!(
      parse_request(&[]),
      Ok(Request::Root(RootRequest::Locked(Operation::Switch(
        ReleaseRequest::Latest
      ))))
    ));
    assert!(matches!(
      parse_request(&[OsString::from("--system-packages")]),
      Ok(Request::Root(RootRequest::Locked(
        Operation::SystemPackages
      )))
    ));
    assert!(matches!(
      parse_request(&[OsString::from("--verify-system-upgrade")]),
      Ok(Request::Root(RootRequest::VerifyApproval(
        approval::Input::SystemUpgrade
      )))
    ));
    assert!(matches!(
      parse_request(&["--allow-update-method", "password"].map(OsString::from)),
      Ok(Request::Root(RootRequest::Locked(
        Operation::ConfigureApproval(approval::Configuration::Allow(
          UpdateAuthentication::Password
        ))
      )))
    ));
  }

  #[test]
  fn status_queries_do_not_select_a_mutating_operation() {
    assert!(matches!(
      parse_option(OsStr::new("--approval-status")),
      Ok(Request::Root(RootRequest::Status(StatusReport::Approval)))
    ));
    assert!(matches!(
      parse_option(OsStr::new("--pattern-status")),
      Ok(Request::Root(RootRequest::Status(StatusReport::Pattern)))
    ));
    assert!(matches!(
      parse_option(OsStr::new("--rollback-status")),
      Ok(Request::Root(RootRequest::Locked(Operation::Inspect(
        Inspection::RollbackStatus
      ))))
    ));
  }

  #[test]
  fn pending_switches_resume_before_install_or_rollback_and_block_undo() {
    for request in [
      ReleaseRequest::Latest,
      ReleaseRequest::Rollback,
      ReleaseRequest::Tag(String::from("console-v1.2.3")),
    ] {
      let planned = plan_switch(Some(String::from("pending")), request);
      assert!(matches!(planned, Ok(SwitchPlan::Resume(_))));
    }

    let undo = || ReleaseRequest::Undo(String::from("previous"));
    assert!(matches!(
      plan_switch(Some(String::from("pending")), undo()),
      Err(UndoFault::Pending)
    ));
    assert!(matches!(
      plan_switch(None, undo()),
      Ok(SwitchPlan::Start(ReleaseRequest::Undo(_)))
    ));
  }

  #[test]
  fn malformed_update_requests_return_usage() {
    for arguments in [
      vec!["--allow-update-method"],
      vec!["--system-packages", "extra"],
      vec!["--undo", "one", "two"],
    ] {
      let words: Vec<_> = arguments.into_iter().map(OsString::from).collect();
      assert!(matches!(parse_request(&words), Err(fault) if fault.to_string() == USAGE));
    }
  }

  fn release_metadata(tag: &str) -> Result<serde_json::Value, Never> {
    Ok(serde_json::json!({
      "immutable": true,
      "draft": false,
      "prerelease": false,
      "tag_name": tag,
      "author": {"login": "release-bot"},
      "assets": [
        {"name": CONSOLE_BUNDLE, "state": "uploaded", "digest": format!("sha256:{DIGEST}"), "size": 42, "download_count": 12},
        {"name": CONSOLE_BUNDLE, "state": "new"},
        {"name": console_repository::distribution::CONSOLE_OS.archive, "state": "uploaded", "digest": format!("sha256:{DIGEST}"), "size": 87},
        {"name": "release-notes.txt", "state": "uploaded"}
      ]
    }))
  }

  fn parse_response(response: &[u8], requested: Option<&str>) -> Result<Release, UpdateError> {
    let published = release_metadata::decode(response)?;
    parse_release(published, requested)
  }

  #[test]
  fn resume_only_offers_the_pending_install_revision() -> Result<(), UpdateError> {
    let releases =
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::private("console-resume"),
      )?;
    let live = releases.join("live");
    let revision = "a".repeat(40);
    let change = Switch::read(&format!("release-1-2\n-\n{revision}\napply\n"))?;
    let staged = slot_path(&releases, &change.slot)?;
    LocalFiles::run(filesystem::create_directory(releases.join("release-1-2")))?;
    LocalFiles::run(filesystem::create_directory(&staged))?;
    check_staged(releases, live, revision, change, &staged)
  }

  #[cfg(test)]
  fn check_staged(
    releases: PathBuf,
    live: PathBuf,
    revision: String,
    change: Switch,
    staged: &PathBuf,
  ) -> Result<(), UpdateError> {
    LocalFiles::run(filesystem::create_directory(staged.join(".git")))?;
    let record = staged.join(MARK);
    write(&record, &format!("{TAG}\n{revision}\n"))?;
    let offered = resumable_tag(&live, &releases, &change)?;
    assert_eq!(offered.as_deref(), Some(TAG));
    let restore = Switch {
      direction: Direction::Restore,
      ..change
    };
    assert!(matches!(
      resumable_tag(&live, &releases, &restore),
      Ok(None)
    ));
    let apply = Switch {
      direction: Direction::Apply,
      ..restore
    };
    write(&record, &format!("{TAG}\n{}\n", "b".repeat(40)))?;
    assert!(matches!(resumable_tag(&live, &releases, &apply), Ok(None)));
    LocalFiles::run(filesystem::remove_folder_tree(releases))?;
    Ok(())
  }

  #[test]
  fn a_first_install_can_resume_after_its_checkout_was_published() -> Result<(), UpdateError> {
    let revision = "a".repeat(40);
    let record = format!("release-1-2\n-\n{revision}\napply\n");
    let pending = Switch::read(&record)?;
    let revisions = Revisions {
      wanted: &pending.after,
      previous: pending.before.as_deref(),
    };

    let first = revisions.activation(None, Some(&revision))?;
    let continued = revisions.activation(Some(&revision), None)?;
    assert_eq!(first, Activation::Switch);
    assert_eq!(continued, Activation::Resume);
    assert!(matches!(
      revisions.activation(Some(&revision), Some(&revision)),
      Err(fault) if fault.to_string() == "the checkout revisions changed while a release was pending"
    ));
    assert!(matches!(
      Switch::read(&format!("release-1-2\n-\n{revision}\nrestore\n")),
      Err(fault) if fault.to_string() == "invalid pending release record"
    ));
    Ok(())
  }

  #[test]
  fn a_new_install_requires_a_release_that_can_run_the_shared_updater() -> Result<(), UpdateError>
  {
    let root = Path::new(RELEASE_ROOT);
    let archived = "console-v0.1.12";
    let Ok(old) = release_metadata(archived);
    let bytes = serde_json::to_vec(&old)?;
    let old_release = parse_response(&bytes, Some(archived))?;
    assert!(matches!(
      check_release_layout(root, &old_release, None),
      Err(fault) if fault.to_string().contains("requires console-v0.1.13 or later")
    ));
    let installed = (archived.to_owned(), "a".repeat(40));
    check_release_layout(
      Path::new(console_repository::DEVICE_ROOT),
      &old_release,
      Some(&installed),
    )?;

    let supported = "console-v0.1.13";
    let Ok(metadata) = release_metadata(supported);
    let shared = serde_json::to_vec(&metadata)?;
    let release = parse_response(&shared, Some(supported))?;
    check_release_layout(root, &release, None)
  }

  #[test]
  fn an_unhealthy_release_explains_why_verification_failed() -> Result<(), UpdateError> {
    let Ok(mut shell) = Program::Sh.command();
    let result = check_desktop_health(shell.args([
      "-c",
      "printf '\\033[31mSomething did not start\\033[0m\\nNot running: console-example.service.\\n'; exit 1",
    ]));

    assert!(matches!(
      result,
      Err(fault) if fault.to_string() == "The desktop health check failed.\nSomething did not start\nNot running: console-example.service."
    ));

    Ok(())
  }

  #[test]
  fn the_release_parser_reads_the_one_uploaded_bundle() -> Result<(), UpdateError> {
    let Ok(fixture) = release_metadata(TAG);
    let metadata = serde_json::to_vec(&fixture)?;
    let release = parse_response(&metadata, Some(TAG))?;
    assert_eq!(release.tag, TAG);
    assert_eq!(release.digest, DIGEST);
    assert_eq!(release.bytes, 42);
    assert!(
      matches!(parse_response(&metadata, Some("console-v0.2.1")), Err(fault) if fault.to_string() == "GitHub returned invalid Console release metadata")
    );
    let oversized = vec![b' '; 1_048_577];
    let rejected = parse_response(&oversized, None);
    assert!(
      matches!(rejected, Err(fault) if fault.to_string() == "GitHub release metadata exceeds 1 MiB")
    );
    Ok(())
  }

  #[test]
  fn latest_can_find_the_canonical_bundle_during_the_migration() -> Result<(), UpdateError> {
    let bridge = "legion-go-v0.1.7";
    let canonical = "console-v0.1.7";
    let fetch = |tag: Option<&str>| match tag {
      None | Some("legion-go-v0.1.7") => Ok(release_metadata::GitHubRelease {
        publication: release_metadata::Publication::ImmutableRelease,
        tag_name: bridge.to_owned(),
        assets: Vec::new(),
      }),
      Some("console-v0.1.7") => {
        let Ok(fixture) = release_metadata(canonical);
        let response = serde_json::to_vec(&fixture)?;
        release_metadata::decode(&response)
      }
      Some(_) => Err(UpdateError::from("unexpected release lookup")),
    };

    let latest = release(None, fetch)?;
    assert_eq!(latest.tag, canonical);
    assert_eq!(latest.digest, DIGEST);
    assert!(
      matches!(release(Some(bridge), fetch), Err(fault) if fault.to_string() == "GitHub returned invalid Console release metadata")
    );
    Ok(())
  }

  #[test]
  fn the_release_parser_rejects_unsafe_or_ambiguous_metadata() -> Result<(), UpdateError> {
    use serde_json::json;

    let unsuitable = "GitHub did not report an immutable release with a Console bundle";
    let invalid = "GitHub returned invalid Console release metadata";

    for (field, value, reason) in [
      ("immutable", json!(false), unsuitable),
      ("draft", json!(true), unsuitable),
      ("prerelease", json!(true), unsuitable),
      ("tag_name", json!("console-v0.2.0/../../checkout"), invalid),
      ("assets", json!([]), unsuitable),
    ] {
      let Ok(mut metadata) = release_metadata(TAG);
      let entry = metadata
        .get_mut(field)
        .ok_or("missing release fixture field")?;
      *entry = value;
      let vec = serde_json::to_vec(&metadata)?;
      assert!(
        matches!(parse_response(&vec, None), Err(fault) if fault.to_string() == reason),
        "{field}"
      );
    }

    for (field, value, reason) in [
      ("state", json!("new"), unsuitable),
      ("digest", json!(null), "the release has no SHA-256 digest"),
      ("digest", json!("sha256:short"), invalid),
      ("size", json!(0), invalid),
      ("size", json!(2_147_483_648_u64), invalid),
    ] {
      let Ok(mut metadata) = release_metadata(TAG);
      let assets = metadata
        .get_mut("assets")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("missing release fixture assets")?;
      let asset = assets
        .first_mut()
        .ok_or("missing first release fixture asset")?;
      let entry = asset.get_mut(field).ok_or("missing asset fixture field")?;
      *entry = value;
      let vec = serde_json::to_vec(&metadata)?;
      assert!(
        matches!(parse_response(&vec, None), Err(fault) if fault.to_string() == reason),
        "{field}"
      );
    }

    the_release_parser_rejects_unsafe_or_ambiguous_metadata_continued()
  }

  fn the_release_parser_rejects_unsafe_or_ambiguous_metadata_continued() -> Result<(), UpdateError>
  {
    let Ok(mut metadata) = release_metadata(TAG);
    let assets = metadata
      .get_mut("assets")
      .and_then(serde_json::Value::as_array_mut)
      .ok_or("missing release fixture assets")?;

    match assets.as_mut_slice() {
      [first, second, ..] => *second = first.clone(),
      _ => return Err(UpdateError::from("missing duplicate asset fixture")),
    }

    let vec = serde_json::to_vec(&metadata)?;
    assert!(
      matches!(parse_response(&vec, None), Err(fault) if fault.to_string() == "GitHub did not report exactly one release bundle")
    );
    Ok(())
  }

  #[test]
  fn release_tags_have_an_order_and_cannot_form_paths() -> Result<(), InvalidVersion> {
    let later = version("console-v0.10.1")?;
    let earlier = recorded_version("legion-go-v0.9.9")?;
    assert!(later > earlier);
    assert_eq!(recorded_version("legion-go-v0.10.1"), Ok(later));
    assert_eq!(version("legion-go-v0.10.1"), Err(InvalidVersion));

    for prefix in ["console-v", "legion-go-v"] {
      for invalid in [
        "0.1.0/../checkout",
        "0.1.0-rc1",
        "0.1.00",
        "0.1.2.3",
        "+0.1.0",
      ] {
        let tag = format!("{prefix}{invalid}");
        assert_eq!(version(&tag), Err(InvalidVersion));
        assert_eq!(recorded_version(&tag), Err(InvalidVersion));
      }
    }

    Ok(())
  }

  #[test]
  fn an_old_install_record_compares_with_console_releases() -> Result<(), UpdateError> {
    let checkout =
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::private("console-update-record"),
      )?;
    let same = check_tag(&checkout)?;
    let next = newer(&checkout, "console-v0.1.8")?;
    assert!(matches!(same, ReleaseAge::Current));
    assert!(matches!(next, ReleaseAge::Available));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(checkout),
    )?;
    Ok(())
  }

  #[cfg(test)]
  fn check_tag(checkout: &PathBuf) -> Result<ReleaseAge, UpdateError> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(checkout.join(".git")),
    )?;
    let tag = "legion-go-v0.1.7";
    let commit = "0123456789abcdef0123456789abcdef01234567";
    write(&checkout.join(MARK), &format!("{tag}\n{commit}\n"))?;

    let saved = marker(checkout)?;
    assert!(
      matches!(saved, Some((saved_tag, saved_commit)) if (saved_tag.as_str(), saved_commit.as_str()) == (tag, commit))
    );
    let same = newer(checkout, "console-v0.1.7")?;
    Ok(same)
  }

  #[test]
  fn release_members_are_only_the_revision_and_regular_binary_names()
  -> Result<(), super::UpdateError> {
    let _ = BundleMember::parse("revision")?;
    let _ = BundleMember::parse("bin/console")?;

    for path in ["bin/../revision", "/bin/console", "bin/nested/console"] {
      let rejected = format!("unexpected bundle member {path:?}");
      assert!(matches!(BundleMember::parse(path), Err(fault) if fault.to_string() == rejected));
    }

    Ok(())
  }

  #[test]
  fn a_release_rejects_link_entries_and_excess_expansion() -> Result<(), UpdateError> {
    let regular = "-rwxr-xr-x 0/0 4 2026-01-01 00:01 bin/console";
    let valid = format!("{regular}\n-rw-r--r-- 0/0 40 2026-01-01 00:01 revision");
    let members = bundle_members(&valid)?;
    assert_eq!(members.get(&BundleMember("bin/console")), Some(&4));

    let duplicate = format!("{regular}\n{regular}");
    let oversized = MAX_EXPANDED_BUNDLE_BYTES.within_limits_add(1);
    let large = format!("-rw-r--r-- 0/0 {oversized} 2026-01-01 00:01 revision");

    for rejected in [
      "lrwxrwxrwx 0/0 0 2026-01-01 00:01 bin/console -> /outside",
      &duplicate,
      &large,
    ] {
      assert!(matches!(bundle_members(rejected), Err(fault) if !fault.to_string().is_empty()));
    }

    Ok(())
  }

  #[test]
  fn a_background_check_leaves_an_interrupted_install_for_the_user() -> Result<(), UpdateError> {
    check(
      Path::new("/unused-checkout"),
      Path::new("/unused-storage"),
      Some("pending release"),
    )
  }

  #[test]
  fn an_update_notice_is_remembered_only_after_delivery() -> Result<(), UpdateError> {
    let releases =
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::private("console-update-notice"),
      )?;
    let tag = "console-v1.2.3";
    let noticed = releases.join(NOTICED);

    offer_update(&releases, tag, |_| Ok(Delivery::Deferred))?;
    let deferred = optional(&noticed)?;
    assert_eq!(deferred, None);

    let failed = offer_update(&releases, tag, |_| {
      Err(UpdateError::from("notification failed"))
    });
    assert!(matches!(failed, Err(fault) if fault.to_string() == "notification failed"));
    let failed_delivery = optional(&noticed)?;
    assert_eq!(failed_delivery, None);

    offer_update(&releases, tag, |available| {
      assert_eq!(available, tag);
      Ok(Delivery::Posted)
    })?;
    let delivered = optional(&noticed)?;
    assert_eq!(delivered.as_deref(), Some(tag));
    let saved = "legion-go-v1.2.3";
    write(&noticed, saved)?;
    offer_update(&releases, tag, |_| {
      Err(UpdateError::from("duplicate notification"))
    })?;

    check_saved(releases, &noticed, saved)
  }

  #[cfg(test)]
  fn check_saved(releases: PathBuf, noticed: &Path, saved: &str) -> Result<(), UpdateError> {
    let next = "console-v1.2.4";
    write(&releases.join(HELD), "legion-go-v1.2.4")?;
    offer_update(&releases, next, |_| {
      Err(UpdateError::from("held release notification"))
    })?;
    let after_hold = optional(noticed)?;
    assert_eq!(after_hold.as_deref(), Some(saved));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(releases),
    )?;
    Ok(())
  }
}
