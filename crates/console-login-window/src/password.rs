//! Password checks for an already logged-in account.
//! The bundled backend can disclose password status without reading a secret.
//! An administrator-installed alternative owns its account policy.
//! The user manager starts `passwd --status` and PAM verification separately
//! so the confined lock screen never needs access to the shadow file.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use console_operating_system_waiting::clock::Instant;
use std::fs::File;
use std::io;
#[cfg(test)]
use std::io::Write;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::Program;
use console_core_interprocess_communication::shared_memory::sealed_bytes;
use console_core_never::Never;
use console_core_number_conversion::{const_u16_index, fitted, index};
#[cfg(test)]
use console_operating_system_processes::pipe::LocalPipes;
use console_operating_system_processes::pipe::{PipeService, TimedReadPipe};
use console_core_text_boundaries::previous_word_start;
use console_core_time::{Effect, MonotonicClock};
use console_login_session::{BorrowedSecret, Request, Rules, authenticate};
use console_operating_system::files::transactions;
use console_operating_system::files::transactions::EntryKind;
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system::shared_memory::LocalMemory;

use crate::authentication::{AuthenticationFiles, PAM_DIRECTORY, PamService, worker_path};
use crate::fingerprint::{Worker, session_account};
use crate::{Availability, Verification};

pub const WORKER: &str = "--password-worker";
const LIMIT: u16 = 16_384;
const MAX_READ: u16 = {
  let Ok(value) = WithinLimits(LIMIT).add(1);
  value
};

const UNIX_LIMIT: u32 = 511;
const MASK_CHARACTERS: u32 = 24;
const PASSWORD_STATUS_BUDGET: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 16 * 1024,
  stderr_bytes: 64 * 1024,
};

pub struct Password {
  bytes: Vec<u8>,
  overflow: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
  Empty,
  Entered,
}

impl Default for Password {
  fn default() -> Self {
    Self {
      bytes: Vec::with_capacity(
        const {
          match const_u16_index(LIMIT) {
            Ok(capacity) => capacity,
          }
        },
      ),
      overflow: 0,
    }
  }
}

impl Password {
  pub fn text(&self) -> Result<&str, std::str::Utf8Error> {
    std::str::from_utf8(&self.bytes)
  }

  pub fn push(&mut self, key: char) -> Result<(), Never> {
    match Key::from(key.is_control()) {
      Key::Control => {
        return Ok(());
      }
      Key::Text => {}
    }

    let mut encoded = [0; 4];
    let text = key.encode_utf8(&mut encoded);
    let Ok(incoming) = fitted::<_, u32>(text.len());
    let Ok(overflow_length) = self.push_overflow_length(incoming);

    match overflow_length {
      Length::Accepted => {
        self.bytes.extend_from_slice(text.as_bytes());
      }
      Length::OutsideLimit => {
        self.overflow = self.overflow.within_limits_add(1);
      }
    }

    std::hint::black_box(&mut encoded).fill(0);
    Ok(())
  }

  fn push_overflow_length(&mut self, incoming: u32) -> Result<Length, Never> {
    let Ok(entered) = fitted::<_, u32>(self.bytes.len());

    Ok(match Length::from(self.overflow == 0) {
      Length::Accepted => {
        Length::from(incoming <= u32::from(LIMIT).within_limits_subtract(entered))
      }
      Length::OutsideLimit => Length::OutsideLimit,
    })
  }

  pub fn erase(&mut self) -> Result<(), Never> {
    match self.overflow {
      0 => {}
      _ => {
        self.overflow = self.overflow.within_limits_subtract(1);
        return Ok(());
      }
    }

    self.erase_utf8_text()
  }

  fn erase_utf8_text(&mut self) -> Result<(), Never> {
    let text = match std::str::from_utf8(&self.bytes) {
      Ok(text) => text,
      Err(_invalid_text) => return Ok(()),
    };
    let character = match text.chars().next_back() {
      Some(last) => last,
      None => return Ok(()),
    };
    let Ok(length) = fitted::<_, u32>(self.bytes.len());
    let Ok(width) = fitted::<_, u32>(character.len_utf8());
    self.erase_from(u64::from(length.within_limits_subtract(width)))
  }

  pub fn erase_previous_word(&mut self) -> Result<(), Never> {
    match self.overflow {
      0 => {}
      _ => return self.erase(),
    }

    let text = match std::str::from_utf8(&self.bytes) {
      Ok(text) => text,
      Err(_invalid_text) => return Ok(()),
    };
    let Ok(from) = previous_word_start(text);

    self.erase_from(from)
  }

  fn erase_from(&mut self, from: u64) -> Result<(), Never> {
    let Ok(start) = index(from);

    match self.bytes.get_mut(start..) {
      Some(erased) => {
        std::hint::black_box(erased).fill(0);
        self.bytes.truncate(start);
      }
      None => {}
    }

    Ok(())
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    std::hint::black_box(self.bytes.as_mut_slice()).fill(0);
    self.bytes.clear();
    self.overflow = 0;

    Ok(())
  }

  #[must_use]
  pub fn entry(&self) -> Result<Entry, Never> {
    Ok(match self.bytes.as_slice() {
      [] => Entry::Empty,
      [_, ..] => Entry::Entered,
    })
  }

  #[must_use]
  pub fn mask(&self) -> Result<String, Never> {
    let Ok(shown) = index(MASK_CHARACTERS);
    Ok(std::str::from_utf8(&self.bytes).map_or_else(
      |_| String::new(),
      |text| text.chars().take(shown).map(|_| '•').collect(),
    ))
  }

  fn check_length(&self, limit: u32) -> Result<(), CheckError> {
    let Ok(length) = fitted::<_, u32>(self.bytes.len());

    {
      let match_value = {
        ::core::cmp::Ord::cmp(
          &::core::convert::identity(self.overflow),
          &::core::convert::identity(0),
        )
      };

      match match_value {
        ::core::cmp::Ordering::Greater => {
          return Err(CheckError::InputTooLong);
        }
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
      }
    }

    match ::core::cmp::PartialOrd::partial_cmp(&(length), &(limit)) {
      Some(::core::cmp::Ordering::Greater) => {
        return Err(CheckError::SystemLimit);
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    Ok(())
  }
}

impl Drop for Password {
  fn drop(&mut self) {
    let Ok(()) = self.clear();
  }
}

pub struct Check(Worker);

enum Key {
  Control,
  Text,
}

impl From<bool> for Key {
  fn from(control: bool) -> Self {
    match control {
      true => Self::Control,
      false => Self::Text,
    }
  }
}

enum Length {
  Accepted,
  OutsideLimit,
}

impl From<bool> for Length {
  fn from(within_limit: bool) -> Self {
    match within_limit {
      true => Self::Accepted,
      false => Self::OutsideLimit,
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckError {
  InputTooLong,
  SystemLimit,
  Unavailable,
}

impl Check {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<System: crate::system::LoginResources, Files: AuthenticationFiles>(
    password: Password,
  ) -> impl Effect<Self, CheckError, (System, Files)> {
    move |(system, files): &mut (System, Files)| {
      let Ok(configured) = rules(files);
      let (service, limit) = match configured {
        PasswordConfiguration::Configured { service, limit } => (service, limit),
        PasswordConfiguration::Unavailable => return Err(CheckError::Unavailable),
      };
      password.check_length(limit)?;
      let Ok(service_name) = service.name();

      match Self::spawn(&password, service_name, system) {
        Ok(check) => Ok(check),
        Err(fault) => {
          console_core_logging::warn!("cannot start password check: {fault}");
          Err(CheckError::Unavailable)
        }
      }
    }
  }

  fn spawn(
    password: &Password,
    service: &str,
    system: &mut impl crate::system::LoginResources,
  ) -> io::Result<Self> {
    let mut command = transient_worker("RuntimeMaxSec=20s")?;
    let executable = worker_path().run(system)?;
    let input = sealed_input(password)?;
    command
      .arg("--")
      .arg(executable)
      .arg(WORKER)
      .arg(service)
      .stdin(Stdio::from(input))
      .stdout(Stdio::null());
    Worker::spawn(&mut command).map(Self)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn result() -> impl Effect<Verification, Never, Self> {
    |check: &mut Self| check.0.result()
  }
}

fn transient_worker(runtime: &str) -> io::Result<Command> {
  let mut command = launcher()?;
  command
    .args([
      "--user",
      "--quiet",
      "--wait",
      "--collect",
      "--pipe",
      "--property=LimitCORE=0",
      "--property",
    ])
    .arg(runtime);
  Ok(command)
}

fn launcher() -> io::Result<Command> {
  const LAUNCHER: &str = {
    let Ok(program) = Program::SystemdRun.name();
    program
  };

  for directory in ["/usr/bin", "/run/current-system/sw/bin"] {
    let found = transactions::open_path_directory(Path::new(directory))
      .and_then(|parent| transactions::metadata_at(&parent, Path::new(LAUNCHER)));

    match found {
      Ok(metadata) => match Equality::from(matches!(metadata.kind, EntryKind::Regular)) {
        Equality::Equal => {
          let Ok(command) = Program::SystemdRun.command_from(Path::new(directory));
          return Ok(command);
        }
        Equality::Unequal => {}
      },
      Err(_not_available) => continue,
    }
  }

  Err(io::Error::from(io::ErrorKind::NotFound))
}

fn sealed_input(password: &Password) -> io::Result<File> {
  let chunks = [password.bytes.as_slice()];
  let sealed = LocalMemory::run(sealed_bytes("console-lock-input", &chunks))?;

  Ok(sealed.file)
}

impl AsFd for Check {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn enable_for_lock<Files: AuthenticationFiles>() -> impl Effect<Availability, Never, Files> {
  |files: &mut Files| {
    let Ok(configured) = rules(files);

    Ok(match configured {
      PasswordConfiguration::Configured { .. } => {
        let Ok(protection) = protect_process();

        match protection {
          Protection::Protected => Availability::Available,
          Protection::Unavailable => Availability::Unavailable,
        }
      }
      PasswordConfiguration::Unavailable => Availability::Unavailable,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn configured_for_session<Files: AuthenticationFiles>()
-> impl Effect<Availability, Never, Files> {
  |files: &mut Files| {
    let Ok(configured) = rules(files);

    Ok(match configured {
      PasswordConfiguration::Configured {
        service: PamService::LongPassword,
        ..
      } => Availability::Available,
      PasswordConfiguration::Configured {
        service: PamService::Password,
        ..
      } => match account_password_status() {
        Ok(availability) => availability,
        Err(fault) => {
          console_core_logging::warn!("cannot check account password status: {fault}");
          Availability::Unavailable
        }
      },
      PasswordConfiguration::Configured {
        service: PamService::Fingerprint,
        ..
      }
      | PasswordConfiguration::Unavailable => Availability::Unavailable,
    })
  }
}

fn account_password_status() -> io::Result<Availability> {
  let passwd = LocalPrograms::run(Program::Passwd.provide())?;
  let mut command = prepare_command()?;

  command
    .args(["--setenv=LC_ALL=C", "--"])
    .arg(passwd.get_program())
    .arg("--status")
    .stdin(Stdio::null());
  let output =
    console_operating_system::Effect::run(capture_command(PASSWORD_STATUS_BUDGET), &mut command)?;

  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      let Ok(reason) = prepare_reason(&output);

      return Err(io::Error::other(reason));
    }
  }

  let Ok(availability) = password_status(&output.stdout);
  Ok(availability)
}

fn prepare_command() -> io::Result<Command> {
  let mut command = transient_worker("RuntimeMaxSec=1500ms")?;
  command.env_clear();

  let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime());

  match runtime {
    Some(path) => {
      command.env("XDG_RUNTIME_DIR", path);
    }
    None => {}
  }

  let Ok(address) = console_bus_freedesktop::connection::Effect::run(
    console_bus_freedesktop::connection::session_address(),
    &mut console_bus_freedesktop::connection::LocalBus,
  );

  match address {
    Some(bus) => {
      command.env("DBUS_SESSION_BUS_ADDRESS", bus);
    }
    None => {}
  }

  Ok(command)
}

fn prepare_reason(output: &std::process::Output) -> core::result::Result<String, Never> {
  Ok(match std::str::from_utf8(&output.stderr) {
    Ok(message) => format!("{}: {}", output.status, message.trim()),
    Err(fault) => format!("{}: unreadable error output ({fault})", output.status),
  })
}

fn password_status(output: &[u8]) -> Result<Availability, Never> {
  let field = output
    .split(|byte| byte.is_ascii_whitespace())
    .reject(|part| part.is_empty())
    .nth(1);

  Ok(match field {
    Some(b"P" | b"PS") => Availability::Available,
    Some(_) | None => Availability::Unavailable,
  })
}

enum PasswordConfiguration {
  Configured { service: PamService, limit: u32 },
  Unavailable,
}

fn rules(files: &mut impl AuthenticationFiles) -> Result<PasswordConfiguration, Never> {
  for (service, limit) in [
    (PamService::LongPassword, u32::from(LIMIT)),
    (PamService::Password, UNIX_LIMIT),
  ] {
    let Ok(availability) = service.availability().run(files);

    match availability {
      Availability::Available => return Ok(PasswordConfiguration::Configured { service, limit }),
      Availability::Unavailable => {}
    }
  }

  Ok(PasswordConfiguration::Unavailable)
}

enum Protection {
  Protected,
  Unavailable,
}

fn protect_process() -> Result<Protection, Never> {
  Ok(
    match console_operating_system_descriptors::restrict_process_dumps() {
      Ok(()) => Protection::Protected,
      Err(fault) => {
        console_core_logging::warn!("cannot protect password memory: {fault}");
        Protection::Unavailable
      }
    },
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn work<
  'request,
  Pipes: PipeService,
  Files: AuthenticationFiles,
  Pam: console_login_session::Authentication,
>(
  service: &'request str,
  login_name: Option<&'request str>,
  input: OwnedFd,
  clock: &'request impl MonotonicClock<Instant = Instant>,
) -> impl Effect<ExitCode, Never, (Pipes, Files, Pam)> {
  move |(pipes, files, pam): &mut (Pipes, Files, Pam)| {
    let Ok(protection) = protect_process();

    match protection {
      Protection::Protected => {}
      Protection::Unavailable => return Ok(ExitCode::FAILURE),
    }

    let Ok(configuration) = rules(files);
    let Ok(requested) = configuration.requested(service, login_name);

    match requested {
      Some(check) => check.read_and_verify(input, clock, pipes, pam),
      None => Ok(ExitCode::FAILURE),
    }
  }
}

struct LoginCheck<'a> {
  request: Request<'a>,
  limit: u32,
}

impl PasswordConfiguration {
  fn requested<'a>(
    self,
    requested: &str,
    login_name: Option<&'a str>,
  ) -> Result<Option<LoginCheck<'a>>, Never> {
    let (backend, limit) = match self {
      Self::Configured { service, limit } => (service, limit),
      Self::Unavailable => return Ok(None),
    };
    let Ok(service) = backend.name();

    match Equality::from(requested == service) {
      Equality::Unequal => return Ok(None),
      Equality::Equal => {}
    }

    let Ok(account) = session_account(login_name);

    Ok(account.map(|person| LoginCheck {
      request: Request {
        service,
        person,
        rules: Rules::Directory(Path::new(PAM_DIRECTORY)),
      },
      limit,
    }))
  }
}

impl LoginCheck<'_> {
  fn read_and_verify(
    self,
    input: OwnedFd,
    clock: &impl MonotonicClock<Instant = Instant>,
    pipes: &mut impl PipeService,
    pam: &mut impl console_login_session::Authentication,
  ) -> Result<ExitCode, Never> {
    let Ok(entry) = read_entry(input, clock, pipes, self.limit);
    let password = match entry {
      Some(password) => password,
      None => return Ok(ExitCode::FAILURE),
    };

    match detach_input() {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not detach password input: {fault}");
        return Ok(ExitCode::FAILURE);
      }
    }

    self.verify(&password, pam)
  }

  fn verify(
    self,
    password: &Password,
    pam: &mut impl console_login_session::Authentication,
  ) -> Result<ExitCode, Never> {
    let secret = match std::str::from_utf8(&password.bytes) {
      Ok(secret) => BorrowedSecret(secret),
      Err(_invalid_password_encoding) => return Ok(ExitCode::FAILURE),
    };

    Ok(match authenticate(self.request, secret).run(pam) {
      Ok(_) => ExitCode::SUCCESS,
      Err(_authentication_refused) => ExitCode::FAILURE,
    })
  }
}

fn detach_input() -> io::Result<()> {
  let null = crate::system::LocalLoginResources::run(crate::system::null_input())?;
  crate::system::replace_input(null)
}

fn read_entry(
  input: OwnedFd,
  clock: &impl MonotonicClock<Instant = Instant>,
  pipes: &mut impl PipeService,
  limit: u32,
) -> Result<Option<Password>, Never> {
  let mut password = Password {
    bytes: vec![
      0;
      const {
        match const_u16_index(MAX_READ) {
          Ok(capacity) => capacity,
        }
      }
    ],
    overflow: 0,
  };

  let received = read_password(input, &mut password.bytes, clock, pipes);
  let entered = match received {
    Ok(bytes) => bytes,
    Err(fault) => {
      console_core_logging::debug!("could not read password input: {fault}");
      return Ok(None);
    }
  };
  let Ok(cutoff) = index(entered);
  password.bytes.truncate(cutoff);

  Ok(match Length::from((1..=limit).contains(&entered)) {
    Length::OutsideLimit => None,
    Length::Accepted => Some(password),
  })
}

fn read_password(
  input: OwnedFd,
  bytes: &mut [u8],
  clock: &impl MonotonicClock<Instant = Instant>,
  pipes: &mut impl PipeService,
) -> io::Result<u32> {
  const WAIT_FOR_INPUT: Duration = Duration::from_secs(5);
  let Ok(now) = clock.now();
  let deadline = now
    .checked_add(WAIT_FOR_INPUT)
    .ok_or(io::ErrorKind::TimedOut)?;
  let pipe = TimedReadPipe::new(input).run(pipes)?;
  let filled = pipe.read_until(bytes, deadline, clock).run(pipes)?;
  let Ok(received) = fitted::<_, u32>(filled.len());
  Ok(received)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Default)]
  struct MissingRules(Vec<String>);

  impl AuthenticationFiles for MissingRules {
    fn configured_type(&mut self, name: &str) -> io::Result<EntryKind> {
      self.0.push(name.to_owned());
      Err(io::Error::from(io::ErrorKind::NotFound))
    }
  }

  #[test]
  fn password_status_checks_the_preferred_rules_first_only_when_run() {
    let mut files = MissingRules::default();
    let request = configured_for_session();
    assert!(files.0.is_empty());
    let Ok(availability) = request.run(&mut files);
    assert_eq!(availability, Availability::Unavailable);
    assert_eq!(
      files.0,
      ["console-lock-password-long", "console-lock-password"]
    );
  }

  #[test]
  fn only_a_usable_account_password_can_be_the_unlock_fallback() {
    let statuses: [(&[u8], Availability); 5] = [
      (b"account P 2026-01-01", Availability::Available),
      (b"account PS 2026-01-01", Availability::Available),
      (b"account L 2026-01-01", Availability::Unavailable),
      (b"account NP 2026-01-01", Availability::Unavailable),
      (b"", Availability::Unavailable),
    ];

    for (status, availability) in statuses {
      assert_eq!(password_status(status), Ok(availability));
    }
  }

  #[test]
  fn word_deletion_uses_the_same_boundaries_in_passwords() {
    let mut password = Password::default();

    for letter in "one cafe\u{301}  ".chars() {
      let Ok(()) = password.push(letter);
    }

    let Ok(()) = password.erase_previous_word();
    assert_eq!(password.bytes, b"one ");
  }

  #[test]
  fn long_unicode_passwords_are_kept_whole_and_rejected_by_the_legacy_backend() {
    let mut password = Password::default();

    for _ in 0..1024_u32 {
      let Ok(()) = password.push('😀');
    }

    let Ok(length) = fitted::<_, u32>(password.bytes.len());

    assert_eq!(length, 4096);
    assert_eq!(password.check_length(u32::from(LIMIT)), Ok(()));
    assert_eq!(
      password.check_length(UNIX_LIMIT),
      Err(CheckError::SystemLimit)
    );
    let Ok(()) = password.erase();
    let Ok(after_erase) = fitted::<_, u32>(password.bytes.len());

    assert_eq!(after_erase, 4092);
    assert!(
      password
        .bytes
        .chunks_exact(4)
        .all(|key| key == "😀".as_bytes())
    );
  }

  #[test]
  fn overflow_never_authenticates_a_shortened_password() {
    let mut password = Password::default();

    for _ in 0..LIMIT {
      let Ok(()) = password.push('x');
    }

    let Ok(()) = password.push('y');
    assert_eq!(
      password.check_length(u32::from(LIMIT)),
      Err(CheckError::InputTooLong)
    );
    let Ok(()) = password.erase();
    assert_eq!(password.check_length(u32::from(LIMIT)), Ok(()));
  }

  #[test]
  fn the_password_handoff_cannot_be_changed() -> io::Result<()> {
    let mut password = Password::default();
    let Ok(()) = password.push('😀');
    let mut input = sealed_input(&password)?;

    let truncate = console_operating_system_atomic_writes::run_shared(
      console_operating_system_atomic_writes::filesystem::set_file_length(0),
      &input,
    );
    let overwrite = input.write_all(b"?");
    assert!(matches!(truncate, Err(fault) if fault.kind() == io::ErrorKind::PermissionDenied));
    assert!(matches!(overwrite, Err(fault) if fault.kind() == io::ErrorKind::PermissionDenied));
    let mut encoded = [0_u8; 4];
    let file = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(input)))?;
    let clock = console_operating_system_waiting::clock::SystemMonotonicClock;
    let Ok(now) = clock.now();
    let deadline = now
      .checked_add(Duration::from_secs(1))
      .ok_or(io::ErrorKind::TimedOut)?;
    let received = LocalPipes::run(file.read_until(&mut encoded, deadline, &clock))?;
    assert_eq!(received, "😀".as_bytes());
    Ok(())
  }
}
