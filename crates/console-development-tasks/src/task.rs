//! The tasks this tree runs on itself, each under the word somebody types.
//!
//! `cargo x <task>`, the way `mix <task>` is Elixir's: a task is a variant
//! here and a function in the program, the list `cargo x` prints is this
//! list, and one task that needs another asks for it rather than repeating
//! its lines. That list is drawn by `console-core-arguments` off this enum,
//! so `cargo x`, `cargo x help` and `cargo x --help` are one usage, and
//! `cargo x` refuses a word that is no task with that usage under it.

use console_core_arguments::{Command, Operands, Subcommand};
use console_core_never::Never;
use console_core_words::Words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Task {
  #[words(word = "help", about = "what this can do")]
  Help,
  #[words(
    word = "test",
    about = "run unit, integration or e2e suites in NixOS VMs"
  )]
  Test,
  #[words(word = "guest-test", about = "run a test suite inside its NixOS guest")]
  GuestTest,
  #[words(
    word = "guest-workspace",
    about = "prepare the test workspace path inside its NixOS guest"
  )]
  GuestWorkspace,
  #[words(word = "ready", about = "everything that must hold before a deploy")]
  Ready,
  #[words(
    word = "reached",
    about = "the crates a change since a tree can reach, as cargo's flags"
  )]
  Reached,
  #[words(word = "map", about = "draw the desktop and operating-system maps")]
  Map,
  #[words(
    word = "rules",
    about = "the EXPLICIT_* rules, enforced, over cargo's flags or the workspace"
  )]
  Rules,
  #[words(word = "alone", about = "a command in a control group of its own")]
  Alone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Suite {
  #[words(word = "unit")]
  Unit,
  #[words(word = "integration")]
  Integration,
  #[words(word = "architecture")]
  Architecture,
  #[words(word = "vocabulary")]
  Vocabulary,
  #[words(word = "rasterizer")]
  Rasterizer,
  #[words(word = "night-light")]
  NightLight,
  #[words(word = "kernel-gpu-checksums")]
  KernelGpuChecksums,
  #[words(word = "system-gpu-compute")]
  SystemGpuCompute,
  #[words(word = "e2e-desktop")]
  Desktop,
  #[words(word = "e2e-panels")]
  Panels,
  #[words(word = "e2e-live")]
  Live,
  #[words(word = "e2e-wayland")]
  Wayland,
  #[words(word = "e2e-media")]
  Media,
  #[words(word = "browser-chromium")]
  Chromium,
  #[words(word = "browser")]
  Browser,
  #[words(word = "browser-servo")]
  Servo,
}

pub const QUICK: [Suite; 2] = [Suite::Unit, Suite::Integration];

pub const E2E: [Suite; 8] = [
  Suite::Desktop,
  Suite::Panels,
  Suite::Live,
  Suite::Wayland,
  Suite::Media,
  Suite::Chromium,
  Suite::Browser,
  Suite::Servo,
];

impl Subcommand for Task {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Task::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Task::about(self)
  }
}

pub const COMMAND: Command = Command {
  name: "cargo x",
  about: "The tasks this tree runs on itself, each under the word somebody types.",
  flags: &[],
  operands: Operands::Verbatim("ARGUMENT"),
};

pub fn help() -> Result<String, Never> {
  console_core_arguments::usage::<Task>(&COMMAND)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn its_word_finds_every_task_again() -> Result<(), console_core_arguments::ValidationError> {
    for task in Task::VARIANTS {
      let Ok(word) = task.word();
      let line = console_core_arguments::read_with::<Task, &str>(&COMMAND, &[word])?;

      assert_eq!(line.subcommand(), Ok(Some(*task)));
    }

    Ok(())
  }

  #[test]
  fn the_reader_refuses_a_word_that_is_no_task() {
    let read = console_core_arguments::read_with::<Task, &str>(&COMMAND, &["deploy-everything"]);

    assert_eq!(
      read
        .map(|line| line.subcommand())
        .map_err(|refusal| refusal.reason),
      Err(console_core_arguments::Reason::NoSuchSubcommand(
        "deploy-everything".to_string()
      ))
    );
  }

  #[test]
  fn a_task_has_what_follows_it_as_the_person_types_it()
  -> Result<(), console_core_arguments::ValidationError> {
    let line = console_core_arguments::read_with::<Task, &str>(
      &COMMAND,
      &["rules", "--locked", "-p", "console-development-tasks"],
    )?;
    let Ok(handed) = line.operands();

    assert_eq!(line.subcommand(), Ok(Some(Task::Rules)));
    assert_eq!(handed, ["--locked", "-p", "console-development-tasks"]);

    Ok(())
  }

  #[test]
  fn the_help_names_every_task() {
    let Ok(said) = help();

    for task in Task::VARIANTS {
      let Ok(word) = task.word();

      assert!(
        said.lines().any(|line| line.trim_start().starts_with(word)),
        "{word} is not in {said}"
      );
    }
  }
}
