//! What the machine has been spending, and what spent it.
//!
//!     console-resource-usage             the readings so far, added up
//!     console-resource-usage hardware    inspect sensors once without logging
//!     console-resource-usage hardware-history   summarize stored readings
//!     console-resource-usage note        take one reading and keep it
//!     console-resource-usage --file PATH somewhere other than the store
//!
//! `note` is what the timer runs and no one types, and it keeps nothing while
//! the `measuring` setting is off; everything else is the reading. The store is
//! a line per reading and is meant to be read by anything -- `jq`, a
//! spreadsheet, whatever someone writes once -- and this is the reading that
//! should not have to be written twice: how much power went through the machine
//! while it was awake, how much battery that came to, and which programs were
//! holding the CPU while it happened.

use std::path::PathBuf;
use std::process::ExitCode;

use console_core_arguments::{Command, Flag, Operands, Subcommand, Takes, read_with};
use console_core_never::Never;
use console_core_words::Words;
use console_operating_system_linux::resource_usage::{
  LocalResources, hardware_snapshot, read_log, record, where_,
};
use console_operating_system_linux::wall_clock::LinuxWallClock;
use console_operating_system_wall_clock::{Effect, UnixTime, wall_time};
use console_core_resource_usage::{summarize, summarize_hardware, usage_between};
use console_program_response_times::measuring::{self, Measuring};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Taking {
  #[words(
    word = "note",
    about = "take one reading and keep it, which is what the timer runs"
  )]
  Note,
  #[words(
    word = "hardware",
    about = "inspect current hardware readings without recording them"
  )]
  Hardware,
  #[words(
    word = "hardware-history",
    about = "summarize hardware readings already in the log"
  )]
  HardwareHistory,
}

impl Subcommand for Taking {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Taking::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Taking::about(self)
  }
}

const FILE: Flag = Flag {
  spelling: "--file",
  takes: Takes::Value("PATH"),
  about: "read and keep the readings somewhere other than the store",
};

const COMMAND: Command = Command {
  name: "console-resource-usage",
  about: "what the machine has been spending, and what spent it",
  flags: &[FILE],
  operands: Operands::None,
};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();
  let line = match read_with::<Taking, String>(&COMMAND, &asked) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(taking) = line.subcommand();
  let Ok(file) = line.value(FILE);

  let outcome = match taking {
    Some(Taking::Hardware) => live(file),
    Some(Taking::Note) => note(file),
    Some(Taking::HardwareHistory) => history(file, Report::Hardware),
    None => history(file, Report::Usage),
  };

  match outcome {
    Ok(()) => ExitCode::SUCCESS,
    Err(code) => code,
  }
}

fn live(file: Option<&str>) -> Result<(), ExitCode> {
  if let Some(_) = file {
    eprintln!("Use hardware-history with --file to inspect a saved log.");
    return Err(ExitCode::FAILURE);
  }

  let Ok(reading) = LocalResources::run(hardware_snapshot());
  let Ok(summary) = summarize_hardware(&[reading]);
  print!("{summary}");
  Ok(())
}

fn note(file: Option<&str>) -> Result<(), ExitCode> {
  let Ok(chosen) = measuring::LocalDefaults::run(measuring::current());

  match chosen {
    Measuring::On => {}
    Measuring::Off => return Ok(()),
  }

  let path = main_store(file)?;

  let Ok(observed) = wall_time().provide(&LinuxWallClock).run(&mut ());
  let now = match observed {
    UnixTime::SinceEpoch(elapsed) => elapsed.as_secs(),
    UnixTime::BeforeEpoch(distance) => {
      eprintln!("console-resource-usage: the clock is {distance:?} before the epoch");
      return Err(ExitCode::FAILURE);
    }
  };

  match LocalResources::run(record(&path, now)) {
    Ok(()) => Ok(()),
    Err(fault) => {
      eprintln!("console-resource-usage: {fault}");
      Err(ExitCode::FAILURE)
    }
  }
}

enum Report {
  Hardware,
  Usage,
}

fn history(file: Option<&str>, report: Report) -> Result<(), ExitCode> {
  let path = main_store(file)?;
  let moments = match LocalResources::run(read_log(&path)) {
    Ok(Some(moments)) => moments,
    Ok(None) => {
      println!("nothing measured yet: {}", path.display());
      return Ok(());
    }
    Err(fault) => {
      eprintln!("console-resource-usage: {}: {fault}", path.display());
      return Err(ExitCode::FAILURE);
    }
  };

  let Ok(summary) = match report {
    Report::Hardware => summarize_hardware(&moments),
    Report::Usage => {
      let Ok(used) = usage_between(&moments);

      match used {
        Some(usage) => summarize(&usage),
        None => {
          println!("one reading is not a measurement: {}", path.display());
          return Ok(());
        }
      }
    }
  };
  print!("{summary}");
  Ok(())
}

fn main_store(file: Option<&str>) -> Result<PathBuf, ExitCode> {
  if let Some(location) = file {
    return Ok(PathBuf::from(location));
  }

  let Ok(store) = LocalResources::run(where_());

  match store {
    Some(path) => Ok(path),
    None => {
      eprintln!("console-resource-usage: nothing says where a reading would be written");
      Err(ExitCode::FAILURE)
    }
  }
}
