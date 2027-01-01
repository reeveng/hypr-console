//! The lock, how it is opened, and the prompts that change a secret.
//!
//!     console-security run read|edit /absolute/folder /absolute/program [args...]
//!     console-security disposable offline|online [--wayland] /absolute/program [args...]
//!     console-security permissions [application|folder]
//!     console-security get
//!     console-security lock on|off
//!     console-security method automatic|pattern|fingerprint|password
//!     console-security measuring on|off
//!     console-security pattern [off]
//!     console-security password
//!     console-security fingerprint
//!
//! Pattern, password and fingerprint are the prompts the Security tab opens.
//! Pattern is drawn. Password and fingerprint ask in this terminal.

use console_operating_system::{
  Effect,
  files::access::{self, Admission, Network, Permission},
  processes::sandbox::Isolation,
};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};

use console_application_settings_controls::Linux;
use console_application_settings_security::Security;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_words::Words;
use console_device_lock_configuration::idle::SERVICE;
use console_device_lock_configuration::{LOCK, LockScreen, METHOD, Method};
use console_login_window::stored_pattern::{PatternStoreError, StoredPattern};
use console_program_response_times::measuring::{MEASURING, Measuring};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-security",
  about: "the lock, how it is opened, and the prompts that change a secret",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum AccessCommand {
  #[words(
    word = "get",
    about = "the lock, the method and whether responses are measured"
  )]
  Get,
  #[words(
    word = "run",
    about = "run read|edit FOLDER PROGRAM [args...] offline in /work"
  )]
  Run,
  #[words(
    word = "disposable",
    about = "run offline|online [--wayland] PROGRAM [args...] with a temporary home"
  )]
  Disposable,
  #[words(
    word = "permissions",
    about = "list restricted permissions by application or folder"
  )]
  Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Setting {
  #[words(word = "lock", about = "turn the lock on or off")]
  Lock,
  #[words(word = "method", about = "how the lock is opened")]
  Method,
  #[words(word = "measuring", about = "whether a response is timed")]
  Measuring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Credential {
  #[words(word = "pattern", about = "choose a pattern, or forget it with off")]
  Pattern,
  #[words(word = "password", about = "change the account password")]
  Password,
  #[words(word = "fingerprint", about = "enroll a fingerprint")]
  Fingerprint,
}

#[derive(Clone, Copy)]
enum Asked {
  Access(AccessCommand),
  Configure(Setting),
  Enroll(Credential),
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(
      AccessCommand::VARIANTS
        .iter()
        .copied()
        .map(Self::Access)
        .chain(Setting::VARIANTS.iter().copied().map(Self::Configure))
        .chain(Credential::VARIANTS.iter().copied().map(Self::Enroll)),
    )
  }

  fn spelling(self) -> Result<&'static str, Never> {
    match self {
      Self::Access(command) => command.word(),
      Self::Configure(setting) => setting.word(),
      Self::Enroll(credential) => credential.word(),
    }
  }

  fn about(self) -> Result<&'static str, Never> {
    match self {
      Self::Access(command) => command.about(),
      Self::Configure(setting) => setting.about(),
      Self::Enroll(credential) => credential.about(),
    }
  }
}

enum Request {
  Launch(Launch),
  Permissions(Order),
  Get,
  Configure(Change),
  Enroll(Enrollment),
}

enum Launch {
  Disposable {
    network: Network,
    display: DisplayAccess,
    program: String,
    arguments: Vec<String>,
  },
  Run {
    permission: Permission,
    folder: String,
    program: String,
    arguments: Vec<String>,
  },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DisplayAccess {
  None,
  Wayland,
}

enum Change {
  Lock(LockScreen),
  Method(Option<Method>),
  Measuring(Measuring),
}

enum Enrollment {
  Pattern(PatternWord),
  Password,
  Fingerprint,
}

#[derive(Clone, Copy)]
enum PatternWord {
  Choose,
  Off,
}

#[derive(Clone, Copy, Words)]
enum Order {
  #[words(word = "application")]
  Application,
  #[words(word = "folder")]
  Folder,
}

enum SecurityFault {
  Access(std::io::Error),
  Wait(std::io::Error),
  Exited { name: String, status: ExitStatus },
}

impl std::fmt::Display for SecurityFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Access(fault) => write!(to, "application permissions: {fault}"),
      Self::Wait(fault) => write!(to, "{fault}"),
      Self::Exited { name, status } => write!(to, "{name} exited with {status}"),
    }
  }
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let Ok(command) = command_for(words);
  let line = read_with::<Asked, String>(&command, words)?;
  let asked = line.require_subcommand()?;

  match asked {
    Asked::Access(access) => access_request(access, &line),
    Asked::Configure(setting) => setting_request(setting, &line).map(Request::Configure),
    Asked::Enroll(credential) => enrollment_request(credential, &line).map(Request::Enroll),
  }
}

fn command_for(words: &[String]) -> Result<console_core_arguments::Command, Never> {
  Ok(match words.first().map(String::as_str) {
    Some("run" | "disposable") => console_core_arguments::Command {
      operands: Operands::Verbatim("VALUE"),
      ..COMMAND
    },
    Some(_) | None => COMMAND,
  })
}

type Line = console_core_arguments::CommandLine<Asked>;

fn access_request(command: AccessCommand, line: &Line) -> Result<Request, ValidationError> {
  let Ok(operands) = line.operands();

  match command {
    AccessCommand::Run => line.validate(restricted(operands)),
    AccessCommand::Disposable => line.validate(disposable(operands)),
    AccessCommand::Permissions => line.validate(permission_order(operands)),
    AccessCommand::Get => line.exactly([]).map(|[]| Request::Get),
  }
}

fn setting_request(setting: Setting, line: &Line) -> Result<Change, ValidationError> {
  let operand = match setting {
    Setting::Lock | Setting::Measuring => "on or off",
    Setting::Method => "METHOD",
  };
  let [value] = line.exactly([operand])?;

  line.validate(setting.parse(value))
}

impl Setting {
  fn parse(self, value: &str) -> Result<Change, Reason> {
    match self {
      Self::Lock => setting_value(&LOCK.schema, value, Operand("on or off")).map(Change::Lock),
      Self::Method => setting_value(&METHOD.schema, value, Operand("METHOD")).map(Change::Method),
      Self::Measuring => {
        setting_value(&MEASURING.schema, value, Operand("on or off")).map(Change::Measuring)
      }
    }
  }
}

fn enrollment_request(
  credential: Credential,
  line: &Line,
) -> Result<Enrollment, ValidationError> {
  let Ok(operands) = line.operands();

  match credential {
    Credential::Pattern => line.validate(pattern_request(operands)),
    Credential::Password => line.exactly([]).map(|[]| Enrollment::Password),
    Credential::Fingerprint => line.exactly([]).map(|[]| Enrollment::Fingerprint),
  }
}

fn permission_order(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Permissions(Order::Application)),
    [mode] => {
      let Ok(order) = Order::from_word(mode);
      order
        .map(Request::Permissions)
        .map_or_else(|| Operand("application or folder").invalid(mode), Ok)
    }
    [mode, _, ..] => Operand("application or folder").invalid(mode),
  }
}

fn disposable(operands: &[String]) -> Result<Request, Reason> {
  let missing = || Reason::MissingOperands(vec!["offline|online [--wayland] PROGRAM [args...]"]);
  let (mode, rest) = operands.split_first().ok_or_else(missing)?;
  let network = match mode.as_str() {
    "offline" => Network::Offline,
    "online" => Network::Online,
    _ => return Operand("offline or online").invalid(mode),
  };
  let Ok((display, command)) = display_option(rest);
  let (program, arguments) = command.split_first().ok_or_else(missing)?;

  Path::new(program)
    .is_absolute()
    .then(|| {
      Request::Launch(Launch::Disposable {
        network,
        display,
        program: program.clone(),
        arguments: arguments.to_vec(),
      })
    })
    .map_or_else(|| Operand("absolute program path").invalid(program), Ok)
}

fn display_option(words: &[String]) -> Result<(DisplayAccess, &[String]), Never> {
  Ok(
    match words
      .split_first()
      .map(|(flag, rest)| (flag.as_str(), rest))
    {
      Some(("--wayland", rest)) => (DisplayAccess::Wayland, rest),
      Some((_, _)) | None => (DisplayAccess::None, words),
    },
  )
}

fn restricted(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [mode, folder, program, arguments @ ..] => {
      let permission = permission_word(mode)?;

      [folder, program]
        .into_iter()
        .all(|path| Path::new(path).is_absolute())
        .then(|| {
          Request::Launch(Launch::Run {
            permission,
            folder: folder.clone(),
            program: program.clone(),
            arguments: arguments.to_vec(),
          })
        })
        .map_or_else(
          || Operand("absolute folder and program paths").invalid(folder),
          Ok,
        )
    }
    _ => Err(Reason::MissingOperands(vec![
      "read|edit FOLDER PROGRAM [args...]",
    ])),
  }
}

fn permission_word(mode: &str) -> Result<Permission, Reason> {
  match mode {
    "read" => Ok(Permission::Read),
    "edit" => Ok(Permission::Edit),
    _ => Operand("read or edit").invalid(mode),
  }
}

fn pattern_request(operands: &[String]) -> Result<Enrollment, Reason> {
  match operands {
    [] => Ok(Enrollment::Pattern(PatternWord::Choose)),
    [word] => pattern_off(word),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn pattern_off(word: &str) -> Result<Enrollment, Reason> {
  match word {
    "off" => Ok(Enrollment::Pattern(PatternWord::Off)),
    _other => Operand("off").invalid(word),
  }
}

fn carry(request: Request) -> Result<Vec<String>, SecurityFault> {
  match request {
    Request::Get => show(),
    Request::Launch(access) => run_program(access),
    Request::Permissions(order) => permissions(order).map_err(SecurityFault::Access),
    Request::Configure(change) => configure(change),
    Request::Enroll(credential) => enroll(credential),
  }
}

fn run_program(request: Launch) -> Result<Vec<String>, SecurityFault> {
  match request {
    Launch::Disposable {
      network,
      display,
      program,
      arguments,
    } => {
      let admission = access::disposable(Path::new(&program), network)
        .run(&mut ())
        .map_err(SecurityFault::Access)?;
      let Err(fault) = launch(admission, display, &arguments, "Network access requested");
      Err(SecurityFault::Access(fault))
    }
    Launch::Run {
      permission,
      folder,
      program,
      arguments,
    } => {
      let admission = access::request(Path::new(&program), Path::new(&folder), permission)
        .run(&mut ())
        .map_err(SecurityFault::Access)?;
      let Err(fault) = launch(
        admission,
        DisplayAccess::None,
        &arguments,
        "Folder access requested",
      );
      Err(SecurityFault::Access(fault))
    }
  }
}

fn configure(change: Change) -> Result<Vec<String>, SecurityFault> {
  match change {
    Change::Lock(lock) => set_lock(lock),
    Change::Method(method) => set_method(method),
    Change::Measuring(measuring) => set_measuring(measuring),
  }
}

fn enroll(credential: Enrollment) -> Result<Vec<String>, SecurityFault> {
  match credential {
    Enrollment::Pattern(word) => set_pattern(word),
    Enrollment::Password => set_password(),
    Enrollment::Fingerprint => set_fingerprint(),
  }
}

fn launch(
  admitted: Admission,
  display: DisplayAccess,
  arguments: &[String],
  notice: &str,
) -> std::io::Result<Never> {
  let launch = match admitted {
    Admission::Approved(launch) => launch,
    Admission::Denied => return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
    Admission::Review => return review_access(notice),
  };
  launch_replace_process(display, arguments, &launch)
}

fn launch_replace_process(
  display: DisplayAccess,
  arguments: &[String],
  launch: &console_operating_system::files::access::Launch,
) -> std::io::Result<Never> {
  let Ok(mut command) = Isolation::Offline.command();
  let _socket = match display {
    DisplayAccess::None => None,
    DisplayAccess::Wayland => {
      let socket = wayland_socket()?;
      let pinned = launch.window(&mut command, &socket)?;
      Some(pinned)
    }
  };
  launch.prepare(&mut command)?;
  command.args(arguments);
  console_device_external_programs::replace_process().run(&mut command)
}

fn wayland_socket() -> std::io::Result<PathBuf> {
  use console_device_locations::{self, LocalPlaces};
  let Ok(display) = LocalPlaces::run(console_device_locations::wayland_display());
  let name = display.ok_or(std::io::ErrorKind::NotFound)?;
  let Ok(directory) = LocalPlaces::run(console_device_locations::runtime());
  let runtime = directory.ok_or(std::io::ErrorKind::NotFound)?;
  display_path(&runtime, Path::new(&name))
}

struct SocketName<'a>(&'a std::ffi::OsStr);

impl AsRef<Path> for SocketName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

fn display_path(runtime: &Path, display: &Path) -> std::io::Result<PathBuf> {
  let relative = match display.strip_prefix(runtime) {
    Ok(path) => path,
    Err(_outside_runtime) => display,
  };
  let name = relative
    .file_name()
    .ok_or(std::io::ErrorKind::PermissionDenied)?;

  (relative.as_os_str() == name)
    .then(|| runtime.join(SocketName(name)))
    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::PermissionDenied))
}

fn review_access(notice: &str) -> std::io::Result<Never> {
  let review_required =
    || std::io::Error::other("review application permissions in Settings → Security, then retry");
  let Ok(display) = console_device_locations::LocalPlaces::run(console_device_locations::wayland_display());
  let _display = display.ok_or_else(review_required)?;
  let Ok(mut settings) = LocalInternalPrograms::run(InternalProgram::SettingsPanel.command());
  settings.arg("Security");
  let Ok(()) =
    console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
      console_notifications_client::Application("Security"),
      notice,
      Some("Review application permissions in Security, then repeat the command."),
    ));
  let child = console_program_lifetime::let_go().run(&mut settings)?;
  drop(child);
  Err(review_required())
}

fn permissions(order: Order) -> std::io::Result<Vec<String>> {
  let rules = access::list().run(&mut ())?;
  let mut lines = Vec::new();

  for rule in rules {
    let (first, second) = match order {
      Order::Application => (rule.application, rule.folder),
      Order::Folder => (rule.folder, rule.application),
    };
    let Ok(permission) = rule.permission.label();
    let Ok(decision) = rule.decision.label();
    lines.push(format!("{first}\t{second}\t{permission}\t{decision}"));
  }

  lines.sort();
  Ok(lines)
}

fn set_lock(lock: LockScreen) -> Result<Vec<String>, SecurityFault> {
  let Ok(()) = Linux::choose_lock(lock);
  restart_idle()?;

  show()
}

fn set_method(method: Option<Method>) -> Result<Vec<String>, SecurityFault> {
  let Ok(()) = Linux::prefer(method);

  show()
}

fn set_measuring(measuring: Measuring) -> Result<Vec<String>, SecurityFault> {
  let Ok(()) = Linux::measure(measuring);

  show()
}

fn set_pattern(word: PatternWord) -> Result<Vec<String>, SecurityFault> {
  prompt_pattern(word)?;

  show()
}

fn set_password() -> Result<Vec<String>, SecurityFault> {
  prompt(Program::Passwd, &[])?;

  show()
}

fn set_fingerprint() -> Result<Vec<String>, SecurityFault> {
  prompt(Program::FprintdEnroll, &[])?;

  show()
}

fn show() -> Result<Vec<String>, SecurityFault> {
  let Ok(stored) = Linux::pattern();
  let Ok(settings) = Linux::lock_settings(&stored);
  let Ok(measuring) = Linux::measurements();
  let Ok(lock_word) = settings.lock.key();
  let Ok(measuring_word) = measuring.key();
  let method = match settings.preferred {
    Some(method) => {
      let Ok(key) = method.key();

      key
    }
    None => METHOD.schema.none,
  };

  Ok(vec![
    format!("lock\t{lock_word}"),
    format!("method\t{method}"),
    format!("pattern\t{}", {
      let Ok(word) = pattern_word(&stored);

      word
    }),
    format!("measuring\t{measuring_word}"),
  ])
}

fn pattern_word(
  stored: &Result<StoredPattern, PatternStoreError>,
) -> Result<&'static str, Never> {
  Ok(match stored {
    Ok(StoredPattern::Hash(_)) => "set",
    Ok(StoredPattern::Absent) => "off",
    Err(_unreadable) => "unreadable",
  })
}

fn prompt_pattern(word: PatternWord) -> Result<(), SecurityFault> {
  let Ok(mut command) =
    LocalInternalPrograms::run(InternalProgram::SettingsLoginPattern.command());

  match word {
    PatternWord::Choose => {}
    PatternWord::Off => {
      command.arg("off");
    }
  }

  let waited = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut command,
  );

  finished("settings-login-pattern", waited)
}

fn finished(name: &str, waited: Result<ExitStatus, std::io::Error>) -> Result<(), SecurityFault> {
  let status = match waited {
    Ok(status) => status,
    Err(fault) => return Err(SecurityFault::Wait(fault)),
  };

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(SecurityFault::Exited {
      name: name.to_string(),
      status,
    }),
  }
}

fn prompt(program: Program, arguments: &[&str]) -> Result<(), SecurityFault> {
  let Ok(mut command) = program.command();
  command.args(arguments);
  let waited = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut command,
  );
  let Ok(name) = program.name();

  finished(name, waited)
}

fn restart_idle() -> Result<(), SecurityFault> {
  prompt(Program::Systemctl, &["--user", "try-restart", SERVICE])
}

fn setting_value<S: Codec<Encoded = str>>(
  schema: &S,
  said: &str,
  expected: Operand,
) -> Result<S::Value, Reason> {
  schema.decode(said).or_else(|_| expected.invalid(said))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn disposable_needs_a_network_choice_and_keeps_program_arguments() -> Result<(), ValidationError>
  {
    let words = [
      "disposable",
      "offline",
      "--wayland",
      "/usr/bin/editor",
      "--help",
      "--",
      "-",
    ]
    .map(String::from);
    let parsed = request(&words)?;

    assert!(matches!(parsed, Request::Launch(Launch::Disposable {
      display: DisplayAccess::Wayland,
      network: Network::Offline,
      arguments, ..
    }) if arguments == ["--help", "--", "-"]));

    for invalid in [
      ["disposable", "unknown", "/usr/bin/editor"],
      ["disposable", "online", "--wayland"],
      ["disposable", "offline", "./relative"],
    ] {
      assert!(matches!(
        request(&invalid.map(String::from)),
        Err(ValidationError {
          reason: Reason::InvalidValue { .. } | Reason::MissingOperands(_),
          ..
        })
      ));
    }

    Ok(())
  }

  #[test]
  fn display_must_name_a_socket_directly_in_the_runtime_directory() -> std::io::Result<()> {
    let runtime = Path::new("/run/user/1000");
    let expected = runtime.join("wayland-0");

    for name in [Path::new("wayland-0"), expected.as_path()] {
      let socket = display_path(runtime, name)?;
      assert_eq!(socket, expected);
    }

    for name in [
      "",
      ".",
      "..",
      "../socket",
      "nested/socket",
      "/elsewhere/socket",
    ] {
      let result = display_path(runtime, Path::new(name));
      assert!(
        matches!(result, Err(fault) if fault.kind() == std::io::ErrorKind::PermissionDenied)
      );
    }

    Ok(())
  }

  #[test]
  fn permissions_accepts_only_one_known_order() {
    assert!(matches!(
      permission_order(&[]),
      Ok(Request::Permissions(Order::Application))
    ));
    assert!(matches!(
      permission_order(&["folder".to_owned()]),
      Ok(Request::Permissions(Order::Folder))
    ));
    assert!(matches!(
      permission_order(&["unknown".to_owned()]),
      Err(Reason::InvalidValue { .. })
    ));
    assert!(matches!(
      permission_order(&["folder".to_owned(), "extra".to_owned()]),
      Err(Reason::InvalidValue { .. })
    ));
  }

  #[test]
  fn run_passes_flags_and_separators_to_the_program() -> Result<(), ValidationError> {
    let words = ["run", "read", "/work", "/bin/test", "--help", "--", "-h"].map(String::from);
    let parsed = request(&words)?;

    assert!(matches!(
      parsed,
      Request::Launch(Launch::Run { arguments, .. }) if arguments == ["--help", "--", "-h"]
    ));

    Ok(())
  }

  #[test]
  fn lock_method_and_pattern_off_parse() -> Result<(), ValidationError> {
    let lock = request(&["lock".to_string(), "on".to_string()])?;

    assert!(matches!(
      lock,
      Request::Configure(Change::Lock(LockScreen::On))
    ));

    let method = request(&["method".to_string(), "automatic".to_string()])?;

    assert!(matches!(method, Request::Configure(Change::Method(None))));

    let pattern = request(&["pattern".to_string(), "off".to_string()])?;

    assert!(matches!(
      pattern,
      Request::Enroll(Enrollment::Pattern(PatternWord::Off))
    ));

    Ok(())
  }
}
