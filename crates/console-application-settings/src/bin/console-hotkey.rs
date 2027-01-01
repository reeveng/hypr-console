//! Desktop actions invoked by the dedicated keyboard keys.

use std::{io, process::ExitCode};

use console_application_settings::power_profile::Profile;
use console_core_arguments::{Operands, Subcommand};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_core_words::Words;

#[path = "console-hotkey/media.rs"]
mod media;
#[path = "console-hotkey/touchpad.rs"]
mod touchpad;

#[derive(Clone, Copy, Words)]
enum Action {
  #[words(word = "power-profile", about = "cycle available power modes")]
  PowerProfile,
  #[words(word = "play-pause", about = "play or pause media")]
  PlayPause,
  #[words(word = "next-track", about = "play the next track")]
  Next,
  #[words(word = "previous-track", about = "play the previous track")]
  Previous,
  #[words(word = "toggle-touchpad", about = "enable or disable the touchpad")]
  Touchpad,
}

impl Subcommand for Action {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Self::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Action::about(self)
  }
}

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-hotkey",
  about: "desktop actions for dedicated keys",
  flags: &[],
  operands: Operands::None,
};

fn main() -> ExitCode {
  let Ok(words) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = console_application_settings::command::run_action(&COMMAND, &words, |action| {
    finish(run_action(action))
  });

  code
}

fn run_action(action: Action) -> io::Result<()> {
  match action {
    Action::PowerProfile => cycle_profile(),
    Action::PlayPause => media::run(media::Playback::PlayPause),
    Action::Next => media::run(media::Playback::Next),
    Action::Previous => media::run(media::Playback::Previous),
    Action::Touchpad => touchpad::toggle(),
  }
}

fn finish(result: io::Result<()>) -> Result<ExitCode, Never> {
  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("console-hotkey: {fault}");

      ExitCode::FAILURE
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
fn called<Dependency: Programs>(
  program: Program,
  arguments: &[&str],
) -> impl Effect<String, io::Error, Dependency> {
  move |programs: &mut Dependency| output_with(program, arguments, programs)
}

fn output_with(
  program: Program,
  arguments: &[&str],
  programs: &mut impl Programs,
) -> io::Result<String> {
  let Ok(mut command) = program.command();
  let output = programs.capture(command.env("LC_ALL", "C").args(arguments))?;

  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout).map_err(io::Error::other),
    Some(_) | None => {
      let Ok(name) = program.name();
      let message = String::from_utf8(output.stderr).map_err(io::Error::other)?;

      Err(io::Error::other(format!(
        "{name} {}: {}",
        output.status,
        message.trim()
      )))
    }
  }
}

fn cycle_profile() -> io::Result<()> {
  let list = LocalPrograms::run(called(Program::Powerprofilesctl, &["list"]))?;
  let Ok(next) = Profile::next(&list);
  let profile = next.ok_or_else(|| io::Error::other("no power profiles available"))?;
  let Ok(name) = profile.written();
  let _reply = LocalPrograms::run(called(Program::Powerprofilesctl, &["set", name]))?;
  let Ok(label) = profile.label();
  let Ok(()) =
    console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
      console_notifications_client::Application("Power"),
      &label,
      None,
    ));

  Ok(())
}
