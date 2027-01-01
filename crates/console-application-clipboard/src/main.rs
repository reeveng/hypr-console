use std::process::ExitCode;

use console_application_clipboard::{
  COMMAND, LocalClipboard, WHO, card, copy_png, copy_text, door,
};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{
  CLIPBOARD_COPY_PNG, CLIPBOARD_COPY_TEXT, CLIPBOARD_READ_TEXT, CLIPBOARD_WATCH, InternalProgram,
  LocalInternalPrograms,
};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_panel_user_interface::card::{Panel, opened};

const READ: &str = CLIPBOARD_READ_TEXT.spelling;
const WATCH_SESSION: &str = CLIPBOARD_WATCH.spelling;
const COPY_TEXT: &str = CLIPBOARD_COPY_TEXT.spelling;
const COPY_PNG: &str = CLIPBOARD_COPY_PNG.spelling;

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let Ok(code) = launch(&asked);

  code
}

fn launch(asked: &[String]) -> Result<ExitCode, Never> {
  let flag = match asked {
    [single] => single.as_str(),
    [] | [_, _, ..] => return show_panel(asked),
  };

  run_mode(flag, asked)
}

fn run_mode(flag: &str, asked: &[String]) -> Result<ExitCode, Never> {
  match flag {
    READ | WATCH_SESSION => {
      let Ok(mut command) =
        LocalInternalPrograms::run(InternalProgram::ClipboardService.command());
      let Err(fault) = console_operating_system_processes::replace_process().run(command.arg(flag));
      console_core_logging::error!("starting the clipboard service: {fault}");

      Ok(ExitCode::FAILURE)
    }
    COPY_TEXT => copy_status(LocalClipboard::run(copy_text(std::io::stdin().lock()))),
    COPY_PNG => copy_status(LocalClipboard::run(copy_png(std::io::stdin().lock()))),
    _ => show_panel(asked),
  }
}

fn copy_status(copy: std::io::Result<()>) -> Result<ExitCode, Never> {
  Ok(match copy {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("clipboard copy: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn show_panel(asked: &[String]) -> Result<ExitCode, Never> {
  opened(
    asked,
    Panel {
      who: WHO,
      command: COMMAND,
      door,
      card,
    },
  )
}
