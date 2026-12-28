//! Child process trees owned by systemd user scopes.
//!
//! Each launcher reuses its successful manager probe while the private
//! socket is unchanged. Missing sockets and failed probes always retry.
//! Other scope operations continue to probe independently.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

mod user_installation;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{Installed, Program, installed};
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::process::Stdio;
use std::process::{Command, ExitStatus};

use console_core_effect::portable::Effect;
use console_core_processes::commands::command_status;

pub use user_installation::{InstallationServices, UserSystemd, install_user_service};

const USER_SYSTEMD_TIMEOUT: Duration = Duration::from_secs(120);

pub trait Service {
  fn runtime(&mut self) -> Result<Option<PathBuf>, Never>;

  fn invocation(&mut self) -> io::Result<String>;

  fn installed(&mut self, program: Program) -> Result<Installed, Never>;

  fn status(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn application_scopes(&mut self) -> Result<Scopes, Never>
  where
    Self: Sized,
  {
    available(self)
  }
}

#[derive(Default)]
pub struct LocalSystemd {
  verified: Option<ManagerSocket>,
}

impl LocalSystemd {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Service for LocalSystemd {
  fn runtime(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(console_core_places::application_runtime())
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "each service command reads its systemd invocation ID once at startup"
    )
  )]
  fn invocation(&mut self) -> io::Result<String> {
    std::env::var("INVOCATION_ID")
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))
  }

  fn installed(&mut self, program: Program) -> Result<Installed, Never> {
    let Ok(name) = program.name();

    LocalPrograms::run(installed(name))
  }

  fn status(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    command_status(USER_SYSTEMD_TIMEOUT).run(command)
  }

  fn application_scopes(&mut self) -> Result<Scopes, Never> {
    let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
    let manager = runtime.and_then(|directory| {
      let at = directory.join("systemd/private");
      let metadata = match LocalFiles::run(filesystem::metadata(at)) {
        Ok(metadata) => metadata,
        Err(_socket_unavailable) => return None,
      };

      metadata.file_type().is_socket().then_some(ManagerSocket {
        device: metadata.dev(),
        inode: metadata.ino(),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
      })
    });
    let Ok(installed) = self.installed(Program::SystemdRun);

    application_scopes(self, manager, installed, probe)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ManagerSocket {
  device: u64,
  inode: u64,
  changed: (i64, i64),
}

fn application_scopes(
  service: &mut LocalSystemd,
  manager: Option<ManagerSocket>,
  found: Installed,
  check: impl FnOnce(&mut LocalSystemd) -> Result<Scopes, Never>,
) -> Result<Scopes, Never> {
  match found {
    Installed::No => return Ok(Scopes::Unavailable),
    Installed::Yes => {}
  }

  match manager.reject(|socket| service.verified != Some(*socket)) {
    Some(_verified_manager) => return Ok(Scopes::Available),
    None => {}
  }

  let Ok(answer) = check(service);
  application_scopes_verified(service, manager, answer)
}

fn application_scopes_verified(
  service: &mut LocalSystemd,
  manager: Option<ManagerSocket>,
  answer: Scopes,
) -> Result<Scopes, Never> {
  service.verified = match answer {
    Scopes::Available => manager,
    Scopes::Unavailable => None,
  };

  Ok(answer)
}

#[doc = "The stop socket for one service invocation, in its systemd runtime directory."]
#[must_use = "this effect does nothing until it is run"]
pub fn stop_socket_path<ServiceProvider: Service>(
  process: std::num::NonZeroI32,
) -> impl Effect<PathBuf, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| stop_path(process, service)
}

fn stop_path<S: Service>(process: std::num::NonZeroI32, service: &mut S) -> io::Result<PathBuf> {
  let Ok(runtime) = service.runtime();
  let directory = runtime.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      "missing absolute XDG_RUNTIME_DIR",
    )
  })?;
  let invocation = service.invocation()?;
  let valid = invocation
    .as_bytes()
    .as_array::<32>()
    .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit));

  let identifier = valid.then_some(invocation).ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      "expected a 32-digit INVOCATION_ID",
    )
  })?;

  let id = u128::from_str_radix(&identifier, 16)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))?;
  let pid = process.get();
  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the invocation ID and PID are formatted from integers"
    )
  )]
  let socket = directory.join("stop").join(format!("{id:032x}-{pid}.sock"));

  Ok(socket)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrapped {
  InAScope,
  AsItWasHandedIn,
}

#[must_use = "this effect does nothing until it is run"]
pub fn in_a_scope_of_its_own<ServiceProvider: Service>(
  named: Option<&str>,
  arguments: &[String],
) -> impl Effect<(Wrapped, Vec<String>), Never, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let Ok(scopes) = scopes().run(service);

    match scopes {
      Scopes::Unavailable => return Ok((Wrapped::AsItWasHandedIn, arguments.to_vec())),
      Scopes::Available => {}
    }

    let Ok(words) = scope_words(named, arguments);

    Ok((Wrapped::InAScope, words))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn command_in_a_scope_of_its_own<ServiceProvider: Service>(
  named: Option<&str>,
  program: &OsStr,
  arguments: &[String],
) -> impl Effect<(Wrapped, Command), Never, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let Ok(available) = service.application_scopes();

    scoped_command(available, named, program, arguments)
  }
}

fn scoped_command(
  available: Scopes,
  named: Option<&str>,
  program: &OsStr,
  arguments: &[String],
) -> Result<(Wrapped, Command), Never> {
  match available {
    Scopes::Unavailable => {
      let Ok(mut command) = console_core_external_programs::command_for(program);
      command.args(arguments);

      Ok((Wrapped::AsItWasHandedIn, command))
    }
    Scopes::Available => {
      let words: Vec<OsString> = std::iter::once(program.to_os_string())
        .chain(arguments.iter().map(OsString::from))
        .collect();
      let Ok(words_2) = scope_words(named, &words);
      let Ok(mut command) = Program::SystemdRun.command();

      command.args(words_2.iter().skip(1));

      Ok((Wrapped::InAScope, command))
    }
  }
}

fn scope_words<Word>(named: Option<&str>, arguments: &[Word]) -> Result<Vec<Word>, Never>
where
  Word: Clone + From<String> + From<&'static str>,
{
  let unit = named.map(|name| Word::from(format!("--unit={name}")));
  let Ok(program) = Program::SystemdRun.name();

  Ok(
    std::iter::once(Word::from(program))
      .chain(["--user", "--scope", "--quiet"].map(Word::from))
      .chain(unit)
      .chain(std::iter::once(Word::from("--")))
      .chain(arguments.iter().cloned())
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn nothing_left_in<ServiceProvider: Service>(
  named: &str,
) -> impl Effect<(), Never, ServiceProvider> {
  move |service: &mut ServiceProvider| stop_scope(named, service)
}

fn stop_scope<S: Service>(named: &str, service: &mut S) -> Result<(), Never> {
  let Ok(scopes) = scopes().run(service);

  match scopes {
    Scopes::Unavailable => return Ok(()),
    Scopes::Available => {}
  }

  let Ok(mut asking) = Program::Systemctl.command();

  asking
    .args(["--user", "stop", "--no-block", &format!("{named}.scope")])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let _ended = service.status(&mut asking);

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scopes {
  Available,
  Unavailable,
}

#[must_use = "this effect does nothing until it is run"]
pub fn scopes<ServiceProvider: Service>() -> impl Effect<Scopes, Never, ServiceProvider> {
  available::<ServiceProvider>
}

fn available<S: Service>(service: &mut S) -> Result<Scopes, Never> {
  let Ok(found) = service.installed(Program::SystemdRun);

  match found {
    Installed::No => return Ok(Scopes::Unavailable),
    Installed::Yes => {}
  }

  probe(service)
}

fn probe(service: &mut impl Service) -> Result<Scopes, Never> {
  let Ok(mut asking) = Program::Systemctl.command();
  asking
    .args(["--user", "show", "-p", "Version"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let answered = service.status(&mut asking);

  Ok(match answered {
    Ok(how) => match how.code() {
      Some(0) => Scopes::Available,
      Some(_) | None => Scopes::Unavailable,
    },
    Err(_no_systemctl) => Scopes::Unavailable,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn application_launches_only_reuse_a_success_for_the_same_manager() {
    let mut service = LocalSystemd::default();
    let socket = ManagerSocket {
      device: 1,
      inode: 2,
      changed: (3, 4),
    };
    let replacement = ManagerSocket { inode: 5, ..socket };
    let unavailable = |_: &mut LocalSystemd| Ok(Scopes::Unavailable);
    let available = |_: &mut LocalSystemd| Ok(Scopes::Available);
    assert_eq!(
      application_scopes(&mut service, Some(socket), Installed::Yes, unavailable),
      Ok(Scopes::Unavailable)
    );
    assert_eq!(
      application_scopes(&mut service, Some(socket), Installed::Yes, available),
      Ok(Scopes::Available)
    );
    assert_eq!(
      application_scopes(&mut service, Some(socket), Installed::Yes, unavailable),
      Ok(Scopes::Available)
    );
    assert_eq!(
      application_scopes(&mut service, Some(socket), Installed::No, available),
      Ok(Scopes::Unavailable)
    );
    assert_eq!(
      application_scopes(&mut service, Some(replacement), Installed::Yes, unavailable),
      Ok(Scopes::Unavailable)
    );
    assert_eq!(
      application_scopes(&mut service, Some(replacement), Installed::Yes, available),
      Ok(Scopes::Available)
    );
    assert_eq!(
      application_scopes(&mut service, Some(replacement), Installed::Yes, unavailable),
      Ok(Scopes::Available)
    );
    let mut separate = LocalSystemd::default();
    assert_eq!(
      application_scopes(
        &mut separate,
        Some(replacement),
        Installed::Yes,
        unavailable
      ),
      Ok(Scopes::Unavailable)
    );
    assert_eq!(
      application_scopes(&mut service, None, Installed::Yes, unavailable),
      Ok(Scopes::Unavailable)
    );
  }

  #[test]
  fn scope_arguments_preserve_non_utf8_paths_and_literal_arguments() {
    use std::os::unix::ffi::OsStringExt;

    let program = OsString::from_vec(b"/staged/\xff/program".to_vec());
    let arguments = vec![program.clone(), OsString::from("two words; $(untouched)")];
    let Ok(words) = scope_words(None, &arguments);

    assert_eq!(words.get(4), Some(&OsString::from("--")));
    assert_eq!(words.get(5), Some(&program));
    assert_eq!(words.get(6), arguments.get(1));
  }

  #[test]
  fn the_wrap_is_in_front_of_everything_else() {
    let arguments = vec![
      "firefox".to_string(),
      "--new-window".to_string(),
      "https://example.com".to_string(),
    ];
    let Ok((wrapped, made)) = LocalSystemd::run(in_a_scope_of_its_own(None, &arguments));

    match wrapped {
      Wrapped::AsItWasHandedIn => {
        eprintln!("skipped: no systemd-run on PATH; scopes cannot be made");

        return;
      }
      Wrapped::InAScope => {}
    }

    assert_eq!(
      made,
      vec![
        "systemd-run".to_string(),
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        "--".to_string(),
        "firefox".to_string(),
        "--new-window".to_string(),
        "https://example.com".to_string(),
      ]
    );
  }

  #[test]
  fn a_program_named_like_a_flag_is_kept_a_program() {
    let arguments = vec!["--something".to_string()];
    let Ok((wrapped, made)) = LocalSystemd::run(in_a_scope_of_its_own(None, &arguments));

    match wrapped {
      Wrapped::AsItWasHandedIn => return,
      Wrapped::InAScope => {}
    }

    assert_eq!(
      made.get(4).map(String::as_str),
      Some("--"),
      "the terminator is what keeps the program a program"
    );
    assert!(
      made.iter().take(4).all(|word| word != "--"),
      "the terminator is what keeps the program a program"
    );
    assert_eq!(made.last().map(String::as_str), Some("--something"));
  }

  #[test]
  fn a_scope_that_is_named_can_be_stopped_by_that_name() {
    let arguments = vec!["sleep".to_string()];
    let Ok((wrapped, made)) =
      LocalSystemd::run(in_a_scope_of_its_own(Some("console-run-1"), &arguments));

    match wrapped {
      Wrapped::AsItWasHandedIn => return,
      Wrapped::InAScope => {}
    }

    assert!(
      made.contains(&"--unit=console-run-1".to_string()),
      "a scope nothing named is a scope nothing can stop: {made:?}"
    );
  }
}
