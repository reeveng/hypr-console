//! Whether cards are held back.
//!
//!     console-do-not-disturb get
//!     console-do-not-disturb on | off
//!
//! The panel toggles. A command that only toggled could not be asked twice and
//! answer the same way, so on and off set the mode and get reads it back.

use std::process::ExitCode;

use console_bus_freedesktop::cli;
use console_core_arguments::{Operands, Subcommand, ValidationError, read_with};
use console_device_external_programs::LocalPrograms;
use console_core_never::Never;
use console_core_words::Words;
use console_notifications_client::LocalNotifications;
use console_notifications_client::reading::DoNotDisturb;
use console_notifications_client::requests::{self, APPLICATION, AT, NOTIFICATIONS};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-do-not-disturb",
  about: "whether cards are held back",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "get", about = "whether cards are held back")]
  Get,
  #[words(word = "on", about = "hold cards back")]
  On,
  #[words(word = "off", about = "let cards through")]
  Off,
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
  Get,
  Set(DoNotDisturb),
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  match request(&words) {
    Ok(Request::Get) => {
      let Ok(code) = report_get();

      code
    }
    Ok(Request::Set(quiet)) => {
      let Ok(code) = report_set(quiet);

      code
    }
    Err(refusal) => {
      let Ok(code) = refusal.print();

      ExitCode::from(code)
    }
  }
}

fn report_get() -> Result<ExitCode, Never> {
  let Ok(lines) = read();

  for line in lines {
    println!("{line}");
  }

  Ok(ExitCode::SUCCESS)
}

fn report_set(quiet: DoNotDisturb) -> Result<ExitCode, Never> {
  match set(quiet) {
    Ok(word) => {
      println!("{word}");

      Ok(ExitCode::SUCCESS)
    }
    Err(fault) => {
      eprintln!("console-do-not-disturb: {fault}");

      Ok(ExitCode::FAILURE)
    }
  }
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = read_with::<Asked, String>(&COMMAND, words)?;
  let asked = line.require_subcommand()?;
  let [] = line.exactly([])?;

  let Ok(request) = request_for(asked);
  Ok(request)
}

fn request_for(asked: Asked) -> Result<Request, Never> {
  Ok(match asked {
    Asked::Get => Request::Get,
    Asked::On => Request::Set(DoNotDisturb::On),
    Asked::Off => Request::Set(DoNotDisturb::Off),
  })
}

fn read() -> Result<Vec<String>, Never> {
  let Ok(inbox) = LocalNotifications::run(requests::load_inbox());
  let Ok(word) = word(inbox.do_not_disturb);

  Ok(vec![word.to_string()])
}

fn set(quiet: DoNotDisturb) -> Result<&'static str, std::io::Error> {
  let member = match quiet {
    DoNotDisturb::On => "QuietOn",
    DoNotDisturb::Off => "QuietOff",
  };
  let _said = LocalPrograms::run(cli::capture(&[
    "--user",
    "call",
    NOTIFICATIONS,
    AT,
    APPLICATION,
    member,
  ]))?;
  let Ok(word) = word(quiet);

  Ok(word)
}

fn word(quiet: DoNotDisturb) -> Result<&'static str, Never> {
  Ok(match quiet {
    DoNotDisturb::On => "on",
    DoNotDisturb::Off => "off",
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn on_and_off_take_nothing_else() -> Result<(), ValidationError> {
    let get = request(&["get".to_string()])?;

    assert!(matches!(get, Request::Get));

    let on = request(&["on".to_string()])?;

    assert!(matches!(on, Request::Set(DoNotDisturb::On)));

    match request(&["off".to_string(), "please".to_string()]) {
      Err(refused) => {
        assert_eq!(refused.name, COMMAND.name);
      }
      Ok(Request::Get | Request::Set(_)) => {
        assert_eq!("accepted", "refused");
      }
    }

    Ok(())
  }
}
