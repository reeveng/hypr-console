//! The privileged operation for configuring uinput on a development machine.

use console_core_time::Duration;
use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::io;
use std::num::NonZeroU32;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::{Unwritten, whole_with_permissions};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, sudo_invoker};
use console_operating_system::Effect;
use console_operating_system::files::{RequiredAccess, require_real_access};
use console_operating_system::program_lifetime::alongside;
use console_operating_system_waiting::{Schedule, clock::LiveClock, until_some_handed_result};

const MODULE: &str = "/etc/modules-load.d/uinput.conf";
const RULE: &str = "/etc/udev/rules.d/99-uinput.rules";
pub const DEVICE: &str = "/dev/uinput";
const COMMAND_TIME: Duration = Duration::from_secs(30);
const REAP_TIME: Duration = Duration::from_secs(1);

const RULED: &str = "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", TAG+=\"uaccess\", GROUP=\"input\", MODE=\"0660\", OPTIONS+=\"static_node=uinput\"\n";

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum InstallError {
    NeedsRoot => "the installer requires root privileges",
    InvalidCaller => "sudo supplied an invalid caller UID",
    MissingAclTool(fault: io::Error) => "could not use /usr/bin/setfacl: {fault}",
    Write(fault: Unwritten) => fault,
    Start(program: Program, fault: io::Error) => ("could not start {}: {fault}", Executable(*program)),
    Wait(program: Program, fault: io::Error) => ("could not wait for {}: {fault}", Executable(*program)),
    TimedOut(program: Program) => ("{} timed out after {} seconds", Executable(*program),COMMAND_TIME.as_secs()),
    StopTimedOut(program: Program, fault: io::Error) =>
      ("{} timed out and could not be reaped: {fault}", Executable(*program)),
    Command(program: Program, status: ExitStatus) => ("{} ended with {status}", Executable(*program)),
  }
}

struct Executable(Program);

impl std::fmt::Display for Executable {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let Ok(name) = self.0.name();
    to.write_str(name)
  }
}

impl std::error::Error for InstallError {}

pub struct InstallUinputConfiguration;

pub trait UinputInstaller {
  fn invoker(&mut self) -> Result<Option<OsString>, InstallError>;

  fn check_acl_tool(&mut self) -> Result<(), InstallError>;

  fn command(&mut self, program: Program, arguments: &[&str]) -> Result<(), InstallError>;

  fn write(&mut self, path: &Path, text: &str) -> Result<(), InstallError>;
}

pub struct LocalUinputInstaller;

impl UinputInstaller for LocalUinputInstaller {
  fn invoker(&mut self) -> Result<Option<OsString>, InstallError> {
    use console_operating_system::files::{Privilege, effective_privilege, real_privilege};
    let Ok(real) = real_privilege();
    let Ok(effective) = effective_privilege();

    match (real, effective) {
      (Privilege::Root, Privilege::Root) => {}
      (Privilege::Ordinary, _) | (Privilege::Root, Privilege::Ordinary) => {
        return Err(InstallError::NeedsRoot);
      }
    }

    let Ok(uid) = LocalPlaces::run(sudo_invoker());
    Ok(uid)
  }

  fn check_acl_tool(&mut self) -> Result<(), InstallError> {
    require_real_access(Path::new("/usr/bin/setfacl"), RequiredAccess::Execute)
      .map_err(InstallError::MissingAclTool)
  }

  fn command(&mut self, program: Program, arguments: &[&str]) -> Result<(), InstallError> {
    system_command(program, arguments)
  }

  fn write(&mut self, path: &Path, text: &str) -> Result<(), InstallError> {
    LocalFiles::run(whole_with_permissions(
      path,
      text.as_bytes(),
      Permissions::from_mode(0o644),
    ))
    .map_err(InstallError::Write)
  }
}

impl InstallUinputConfiguration {
  #[must_use = "run the effect to install the uinput configuration"]
  pub fn apply<Installer: UinputInstaller>(self) -> impl Effect<(), InstallError, Installer> {
    |installer: &mut Installer| {
      let sudo_uid = installer.invoker()?;
      let caller = caller(sudo_uid.as_deref())?;

      configure(caller, installer, perform)
    }
  }
}

fn caller(sudo_uid: Option<&OsStr>) -> Result<Option<NonZeroU32>, InstallError> {
  let supplied = match sudo_uid {
    Some(supplied) => supplied,
    None => return Ok(None),
  };
  let spelled = supplied.to_str().ok_or(InstallError::InvalidCaller)?;
  let uid = spelled
    .parse::<u32>()
    .map_err(|_invalid| InstallError::InvalidCaller)?;

  caller_with_uid(uid)
}

fn caller_with_uid(uid: u32) -> Result<Option<NonZeroU32>, InstallError> {
  match uid {
    u32::MAX => Err(InstallError::InvalidCaller),
    _ => Ok(NonZeroU32::new(uid)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
  CheckAclTool,
  LoadModule,
  Write(Configuration),
  ReloadRules,
  TriggerDevice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Configuration {
  Module,
  DeviceRule,
  CallerRule(NonZeroU32),
}

impl Configuration {
  fn write(self, installer: &mut impl UinputInstaller) -> Result<(), InstallError> {
    match self {
      Self::Module => installer.write(Path::new(MODULE), "uinput\n"),
      Self::DeviceRule => installer.write(Path::new(RULE), RULED),
      Self::CallerRule(uid) => {
        let Ok((path, rule)) = caller_rule(uid);
        installer.write(&path, &rule)
      }
    }
  }
}

fn configure<Host, E>(
  caller: Option<NonZeroU32>,
  host: &mut Host,
  mut perform: impl FnMut(&mut Host, Step) -> Result<(), E>,
) -> Result<(), E> {
  let plan = [
    caller.map(|_| Step::CheckAclTool),
    Some(Step::LoadModule),
    Some(Step::Write(Configuration::Module)),
    Some(Step::Write(Configuration::DeviceRule)),
    caller.map(|uid| Step::Write(Configuration::CallerRule(uid))),
    Some(Step::ReloadRules),
    Some(Step::TriggerDevice),
  ];

  for step in plan.into_iter().flatten() {
    perform(host, step)?;
  }

  Ok(())
}

fn caller_rule(uid: NonZeroU32) -> Result<(PathBuf, String), Never> {
  let path = PathBuf::from(format!("/etc/udev/rules.d/99-uinput-user-{uid}.rules"));
  let rule = format!(
    "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", RUN+=\"/usr/bin/setfacl -m u:{uid}:rw {DEVICE}\"\n"
  );

  Ok((path, rule))
}

fn perform(installer: &mut impl UinputInstaller, step: Step) -> Result<(), InstallError> {
  match step {
    Step::CheckAclTool => installer.check_acl_tool(),
    Step::LoadModule => installer.command(Program::Modprobe, &["uinput"]),
    Step::Write(configuration) => configuration.write(installer),
    Step::ReloadRules => installer.command(Program::Udevadm, &["control", "--reload-rules"]),
    Step::TriggerDevice => installer.command(
      Program::Udevadm,
      &[
        "trigger",
        "--subsystem-match=misc",
        "--name-match=uinput",
        "--settle",
      ],
    ),
  }
}

fn system_command(program: Program, arguments: &[&str]) -> Result<(), InstallError> {
  let Ok(mut command) = program.command_from(Path::new("/usr/bin"));
  command
    .args(arguments)
    .env_clear()
    .env("PATH", "/usr/bin")
    .current_dir("/")
    .stdin(Stdio::null());
  let mut child = console_operating_system::Effect::run(alongside(), &mut command)
    .map_err(|fault| InstallError::Start(program, fault))?;
  let Ok(mut clock) = LiveClock::started();
  let Ok(schedule) = Schedule::asking_every(COMMAND_TIME, Duration::from_millis(25));
  let finished = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, &mut child, |process| {
      console_program_lifetime::LocalChildren::run(process.try_wait())
    }),
    &mut clock,
  )
  .map_err(|fault| InstallError::Wait(program, fault))?;

  system_command_with_finished(program, &mut child, finished)
}

fn system_command_with_finished(
  program: Program,
  child: &mut console_operating_system::program_lifetime::BoundToParent,
  finished: Option<ExitStatus>,
) -> Result<(), InstallError> {
  match finished {
    Some(status) => status
      .success()
      .then_some(())
      .ok_or(InstallError::Command(program, status)),
    None => match console_operating_system_waiting::clock::LiveClock::run(child.kill_and_wait(REAP_TIME)) {
      Ok(_stopped) => Err(InstallError::TimedOut(program)),
      Err(fault) => Err(InstallError::StopTimedOut(program, fault)),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_installer_applies_the_rule_before_reloading_and_triggering() -> Result<(), InstallError>
  {
    let parsed = caller(Some(OsStr::new("1000")))?;
    let uid = parsed.ok_or(InstallError::InvalidCaller)?;
    let mut carried = Vec::new();
    let Ok(()) = configure(Some(uid), &mut carried, |steps, step| {
      steps.push(step);

      Ok::<(), Never>(())
    });

    assert_eq!(
      carried,
      [
        Step::CheckAclTool,
        Step::LoadModule,
        Step::Write(Configuration::Module),
        Step::Write(Configuration::DeviceRule),
        Step::Write(Configuration::CallerRule(uid)),
        Step::ReloadRules,
        Step::TriggerDevice,
      ],
    );

    Ok(())
  }

  #[test]
  fn each_failure_stops_the_install_at_that_step() -> Result<(), InstallError> {
    let parsed = caller(Some(OsStr::new("1000")))?;
    let uid = parsed.ok_or(InstallError::InvalidCaller)?;
    let steps = [
      Step::CheckAclTool,
      Step::LoadModule,
      Step::Write(Configuration::Module),
      Step::Write(Configuration::DeviceRule),
      Step::Write(Configuration::CallerRule(uid)),
      Step::ReloadRules,
      Step::TriggerDevice,
    ];

    for (position, failed) in steps.iter().copied().enumerate() {
      let mut carried = Vec::new();
      let outcome = configure(Some(uid), &mut carried, |carried_steps, step| {
        carried_steps.push(step);

        (step != failed).then_some(()).ok_or(step)
      });

      assert_eq!(outcome, Err(failed));
      assert_eq!(Some(carried.as_slice()), steps.get(..=position));
    }

    Ok(())
  }

  #[test]
  fn caller_rules_only_grant_the_named_numeric_user_access_to_uinput() -> Result<(), InstallError>
  {
    let parsed = caller(Some(OsStr::new("1000")))?;
    let uid = parsed.ok_or(InstallError::InvalidCaller)?;
    let Ok((path, rule)) = caller_rule(uid);
    assert_eq!(
      path,
      Path::new("/etc/udev/rules.d/99-uinput-user-1000.rules")
    );
    assert_eq!(
      rule,
      "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", RUN+=\"/usr/bin/setfacl -m u:1000:rw /dev/uinput\"\n"
    );

    let missing = caller(None)?;
    let root = caller(Some(OsStr::new("0")))?;
    assert_eq!(missing, None);
    assert_eq!(root, None);

    for invalid in ["", "--root", "1000 /etc/passwd", "4294967295"] {
      assert!(matches!(
        caller(Some(OsStr::new(invalid))),
        Err(InstallError::InvalidCaller)
      ));
    }

    Ok(())
  }
}
