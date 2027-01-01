//! A picker a test can be the second of.
//!
//! The lock is between processes, so nothing inside one process proves anything
//! about it. This is the other process. It takes the screen and keeps it, or it
//! asks for the screen once and says what it was told.
//!
//! It says "held" on the way in rather than being given a moment, because
//! waiting for a line is waiting for the lock and waiting for a moment is a test
//! that fails on a busy machine.

use std::process::ExitCode;

use console_core_arguments::{Command, Operands, Subcommand, ValidationError, read_with};
use console_core_never::Never;
use console_core_words::Words;
use console_panel_user_interface::picker::{Again, Alone, alone, gone, mark_drawn};
use console_operating_system_waiting::clock::{Clock, LiveClock};

const KEPT: console_core_time::Duration = console_core_time::Duration::from_secs(30);

const DRAWING: console_core_time::Duration = console_core_time::Duration::from_millis(200);

const GOING: console_core_time::Duration = console_core_time::Duration::from_millis(300);

fn as_word(so: Alone) -> Result<&'static str, Never> {
  Ok(match so {
    Alone::Yes => "yes",
    Alone::No => "no",
  })
}

fn posing(for_: console_core_time::Duration) -> Result<(), Never> {
  LiveClock::run(|clock: &mut LiveClock| clock.pause(for_))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Pose {
  #[words(word = "hold", about = "take the screen and keep it")]
  Hold,
  #[words(word = "coming", about = "take the screen and draw late")]
  Coming,
  #[words(word = "going", about = "take the screen, draw, and leave late")]
  Going,
  #[words(word = "stuck", about = "take the screen and never draw")]
  Stuck,
  #[words(
    word = "twice",
    about = "ask for the screen twice and say both answers"
  )]
  Twice,
  #[words(word = "ask", about = "ask for the screen once and say the answer")]
  Ask,
}

impl Subcommand for Pose {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Pose::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Pose::about(self)
  }
}

const NAME: [&str; 1] = ["NAME"];

const COMMAND: Command = Command {
  name: "second-picker",
  about: "a picker a test can be the second of, posing one way under NAME",
  flags: &[],
  operands: Operands::Named(&NAME),
};

fn request(words: &[String]) -> Result<(Pose, String), ValidationError> {
  let read = read_with::<Pose, String>(&COMMAND, words);
  let line = read?;
  let required = line.require_subcommand();
  let pose = required?;
  let operands = line.exactly(NAME);
  let [name] = operands?;

  Ok((pose, name.clone()))
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let (pose, name) = match request(&words) {
    Ok(request) => request,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(exit) = play(pose, &name);
  exit
}

enum Drawing {
  Immediate,
  Delayed,
  Withdrawn,
  Never,
}

fn play(pose: Pose, name: &str) -> Result<ExitCode, Never> {
  let Ok(first) = alone(name, Again::Closes);
  let drawing = match pose {
    Pose::Hold => Drawing::Immediate,
    Pose::Coming => Drawing::Delayed,
    Pose::Going => Drawing::Withdrawn,
    Pose::Stuck => Drawing::Never,
    Pose::Ask | Pose::Twice => {
      let again = (pose == Pose::Twice).then(|| {
        let Ok(second) = alone(name, Again::Closes);
        second
      });

      return report(first, again);
    }
  };

  hold(drawing, first, name)
}

fn report(first: Alone, again: Option<Alone>) -> Result<ExitCode, Never> {
  let Ok(one) = as_word(first);

  match again {
    Some(second) => {
      let Ok(other) = as_word(second);
      println!("{one} {other}");
    }
    None => println!("{one}"),
  }

  Ok(ExitCode::SUCCESS)
}

fn hold(drawing: Drawing, first: Alone, name: &str) -> Result<ExitCode, Never> {
  match first {
    Alone::Yes => draw(drawing),
    Alone::No => {
      eprintln!("second-picker: {name} is already held");
      Ok(ExitCode::FAILURE)
    }
  }
}

fn draw(drawing: Drawing) -> Result<ExitCode, Never> {
  match drawing {
    Drawing::Immediate => {
      let Ok(()) = mark_drawn();

      println!("held");
      let Ok(()) = posing(KEPT);
    }
    Drawing::Delayed => {
      println!("held");
      let Ok(()) = posing(DRAWING);

      let Ok(()) = mark_drawn();

      let Ok(()) = posing(KEPT);
    }
    Drawing::Withdrawn => {
      let Ok(()) = mark_drawn();
      let Ok(()) = gone();

      println!("held");
      let Ok(()) = posing(GOING);
    }
    Drawing::Never => {
      println!("held");
      let Ok(()) = posing(KEPT);
    }
  }

  Ok(ExitCode::SUCCESS)
}
