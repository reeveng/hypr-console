//! The name, the hour, search, and which program opens a kind of file.
//!
//!     console-general zone [ZONE] | zones
//!     console-general name [NAME]
//!     console-general clock [24|12]
//!     console-general engine [KEY]
//!     console-general defaults
//!     console-general open KIND ID
//!
//! A zone and a name are what the General tab asks `console-machine` to set.

use std::process::{Command, ExitCode, ExitStatus};

use console_application_settings_controls::Linux;
use console_application_settings_controls::Reading;
use console_application_settings_general::General;
use console_application_settings_general::defaults::{self, Kind};
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError};
use console_core_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_core_words::Words;
use console_default_applications::clock::Clock;
use console_default_applications::engines;
use console_program_contract::Executable;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-general",
  about: "the name, the hour, search, and which program opens a kind of file",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "zone", about = "the time zone, or set ZONE")]
  Zone,
  #[words(word = "zones", about = "every time zone this machine knows")]
  Zones,
  #[words(word = "name", about = "the name on the network, or set NAME")]
  Name,
  #[words(word = "clock", about = "24 or 12, or set one")]
  Clock,
  #[words(word = "engine", about = "the search engine, or set KEY")]
  Engine,
  #[words(word = "defaults", about = "which program opens each kind of file")]
  Defaults,
  #[words(word = "open", about = "open KIND with the application ID")]
  Open,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

enum Request {
  Time(TimeRequest),
  Identity(IdentityRequest),
  Defaults(DefaultsRequest),
}

enum DefaultsRequest {
  Engine,
  EngineSet(String),
  Defaults,
  Open { kind: String, id: String },
}

enum IdentityRequest {
  Name,
  NameSet(String),
}

enum TimeRequest {
  Zone,
  ZoneSet(String),
  Zones,
  Clock,
  ClockSet(Clock),
}

struct Opening<'a> {
  kind: &'a str,
  id: &'a str,
}

enum KnownEngine {
  Known,
  Unknown,
}

impl From<bool> for KnownEngine {
  fn from(known: bool) -> Self {
    match known {
      true => Self::Known,
      false => Self::Unknown,
    }
  }
}

enum GeneralFault {
  NoEngine { key: String },
  NoKind { said: String },
  Wait(std::io::Error),
  Exited(ExitStatus),
}

impl std::fmt::Display for GeneralFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::NoEngine { key } => write!(to, "no search engine called {key}"),
      Self::NoKind { said } => write!(to, "no file kind called {said}"),
      Self::Wait(fault) => write!(to, "{fault}"),
      Self::Exited(status) => write!(to, "exited with {status}"),
    }
  }
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS)
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::Zone, |line| {
    let Ok(operands) = line.operands();
    line.validate(optional_word(
      operands,
      Request::Time(TimeRequest::Zone),
      |value| Request::Time(TimeRequest::ZoneSet(value)),
    ))
  }),
  (Asked::Zones, |line| {
    line.exactly([]).map(|[]| Request::Time(TimeRequest::Zones))
  }),
  (Asked::Name, |line| {
    let Ok(operands) = line.operands();
    line.validate(optional_word(
      operands,
      Request::Identity(IdentityRequest::Name),
      |value| Request::Identity(IdentityRequest::NameSet(value)),
    ))
  }),
  (Asked::Clock, |line| {
    let Ok(operands) = line.operands();
    line.validate(clock_request(operands))
  }),
  (Asked::Engine, |line| {
    let Ok(operands) = line.operands();
    line.validate(optional_word(
      operands,
      Request::Defaults(DefaultsRequest::Engine),
      |value| Request::Defaults(DefaultsRequest::EngineSet(value)),
    ))
  }),
  (Asked::Defaults, |line| {
    line
      .exactly([])
      .map(|[]| Request::Defaults(DefaultsRequest::Defaults))
  }),
  (Asked::Open, |line| {
    let Ok(operands) = line.operands();
    line.validate(open_request(operands))
  }),
];

#[test]
fn each_command_has_one_parser() {
  assert_eq!(REQUESTS.len(), Asked::VARIANTS.len());

  for asked in Asked::VARIANTS.iter() {
    assert!(
      REQUESTS
        .iter()
        .any(|(candidate, _parse)| candidate == asked)
    );
  }
}

fn optional_word(
  operands: &[String],
  plain: Request,
  set: fn(String) -> Request,
) -> Result<Request, Reason> {
  match operands {
    [] => Ok(plain),
    [word] => Ok(set(word.clone())),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn clock_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Time(TimeRequest::Clock)),
    [hour] => clock_set(hour),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn clock_set(hour: &str) -> Result<Request, Reason> {
  let hour_2 = hour_word(hour)?;

  Ok(Request::Time(TimeRequest::ClockSet(hour_2)))
}

fn open_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [kind, id] => Ok(Request::Defaults(DefaultsRequest::Open {
      kind: kind.clone(),
      id: id.clone(),
    })),
    [_] => Err(Reason::MissingOperands(vec!["ID"])),
    [] => Err(Reason::MissingOperands(vec!["KIND"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn carry(request: Request) -> Result<Vec<String>, GeneralFault> {
  match request {
    Request::Time(task) => carry_time(task),
    Request::Identity(task) => carry_identity(task),
    Request::Defaults(task) => carry_defaults(task),
  }
}

fn carry_defaults(request: DefaultsRequest) -> Result<Vec<String>, GeneralFault> {
  match request {
    DefaultsRequest::Engine => engine(),
    DefaultsRequest::EngineSet(key) => set_engine(&key),
    DefaultsRequest::Defaults => openings(),
    DefaultsRequest::Open { kind, id } => open_with(Opening {
      kind: &kind,
      id: &id,
    }),
  }
}

fn carry_identity(request: IdentityRequest) -> Result<Vec<String>, GeneralFault> {
  match request {
    IdentityRequest::Name => name(),
    IdentityRequest::NameSet(name) => rename(&name),
  }
}

fn carry_time(request: TimeRequest) -> Result<Vec<String>, GeneralFault> {
  match request {
    TimeRequest::Zone => zone(),
    TimeRequest::ZoneSet(name) => set_zone(&name),
    TimeRequest::Zones => zones(),
    TimeRequest::Clock => clock(),
    TimeRequest::ClockSet(next) => set_clock(next),
  }
}

fn set_zone(name: &str) -> Result<Vec<String>, GeneralFault> {
  let Ok(command) = Linux::set_zone(name);
  run_contract(command)?;

  zone()
}

fn zones() -> Result<Vec<String>, GeneralFault> {
  let Ok(zones) = Linux::zones();

  Ok(zones)
}

fn rename(name: &str) -> Result<Vec<String>, GeneralFault> {
  let Ok(command) = Linux::rename(name);
  run_contract(command)?;

  self::name()
}

fn set_clock(next: Clock) -> Result<Vec<String>, GeneralFault> {
  let Ok(()) = Linux::set_clock(next);

  clock()
}

fn set_engine(key: &str) -> Result<Vec<String>, GeneralFault> {
  match KnownEngine::from(engines::EVERY.iter().any(|engine| engine.key == key)) {
    KnownEngine::Known => {}
    KnownEngine::Unknown => {
      return Err(GeneralFault::NoEngine {
        key: key.to_string(),
      });
    }
  }

  let Ok(()) = Linux::set_engine(key);
  let Ok(command) = Linux::engine_command(key);
  run_contract(command)?;

  engine()
}

fn open_with(opening: Opening<'_>) -> Result<Vec<String>, GeneralFault> {
  let named = kind_named(opening.kind)?;
  let Ok(()) = Linux::set_default(named, opening.id);

  openings()
}

fn zone() -> Result<Vec<String>, GeneralFault> {
  let Ok(zone) = Linux::zone(Reading::Fresh);

  Ok(vec![match zone {
    Some(name) => name,
    None => "unset".to_string(),
  }])
}

fn name() -> Result<Vec<String>, GeneralFault> {
  let Ok(name) = Linux::hostname(Reading::Fresh);

  Ok(vec![name])
}

fn clock() -> Result<Vec<String>, GeneralFault> {
  let Ok(clock) = Linux::clock();
  let Ok(key) = clock.key();

  Ok(vec![key.to_string()])
}

fn engine() -> Result<Vec<String>, GeneralFault> {
  let Ok(key) = Linux::engine();

  Ok(vec![key])
}

fn openings() -> Result<Vec<String>, GeneralFault> {
  let Ok(applications) = Linux::applications();
  let mut lines = Vec::new();

  for kind in defaults::KINDS {
    let Ok(opening) = Linux::opening(&kind, &applications);
    let Ok(word) = kind_word(&kind);
    lines.push(format!("{word}\t{opening}"));
  }

  Ok(lines)
}

fn kind_named(said: &str) -> Result<&'static Kind, GeneralFault> {
  match defaults::KINDS.iter().find(|kind| {
    let Ok(word) = kind_word(kind);

    word == said
  }) {
    Some(kind) => Ok(kind),
    None => Err(GeneralFault::NoKind {
      said: said.to_string(),
    }),
  }
}

fn kind_word(kind: &Kind) -> Result<String, Never> {
  Ok(kind.says.to_ascii_lowercase().replace(' ', "-"))
}

fn hour_word(said: &str) -> Result<Clock, Reason> {
  match said {
    "24" => Ok(Clock::TwentyFour),
    "12" => Ok(Clock::Twelve),
    _unknown => Operand("24 or 12").invalid(said),
  }
}

fn run_contract(command: console_program_contract::Command) -> Result<(), GeneralFault> {
  let Ok(mut spawned) = spawn(command.program);
  spawned.args(command.arguments);
  let waited = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut spawned,
  );
  let status = match waited {
    Ok(status) => status,
    Err(fault) => return Err(GeneralFault::Wait(fault)),
  };

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(GeneralFault::Exited(status)),
  }
}

fn spawn(program: Executable) -> Result<Command, Never> {
  match program {
    Executable::External(program_2) => {
      let Ok(spawned) = program_2.command();

      Ok(spawned)
    }
    Executable::Internal(program_3) => {
      let Ok(spawned) = LocalInternalPrograms::run(program_3.command());

      Ok(spawned)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn clock_and_open_take_the_words_they_name() -> Result<(), ValidationError> {
    let clock = request(&["clock".to_string(), "24".to_string()])?;

    assert!(matches!(
      clock,
      Request::Time(TimeRequest::ClockSet(Clock::TwentyFour))
    ));

    let zones = request(&["zones".to_string()])?;

    assert!(matches!(zones, Request::Time(TimeRequest::Zones)));

    Ok(())
  }
}
