use std::process::ExitCode;

use console_application_clipboard::{
  COMMAND, LocalClipboard, WHO, card, copy_png, copy_text, door,
};
use console_core_internal_programs::{
  CLIPBOARD_COPY_PNG, CLIPBOARD_COPY_TEXT, CLIPBOARD_READ_TEXT, CLIPBOARD_WATCH, InternalProgram,
  LocalInternalPrograms,
};
use console_core_state_machine::portable::Effect;
use console_panel_user_interface::card::{Panel, opened};

const READ: &str = CLIPBOARD_READ_TEXT.spelling;
const WATCH_SESSION: &str = CLIPBOARD_WATCH.spelling;
const COPY_TEXT: &str = CLIPBOARD_COPY_TEXT.spelling;
const COPY_PNG: &str = CLIPBOARD_COPY_PNG.spelling;

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let flag = match asked.as_slice() {
    [single] => Some(single.as_str()),
    [] | [_, _, ..] => None,
  };

  match flag {
    Some(mode @ (READ | WATCH_SESSION)) => {
      let Ok(mut command) =
        LocalInternalPrograms::run(InternalProgram::ClipboardService.command());
      let Err(fault) = console_core_processes::replace_process().run(command.arg(mode));
      console_core_logging::error!("starting the clipboard service: {fault}");
      return ExitCode::FAILURE;
    }
    Some(_) | None => {}
  }

  let copying = match asked.as_slice() {
    [copy_flag] => match copy_flag.as_str() {
      COPY_TEXT => Some(LocalClipboard::run(copy_text(std::io::stdin().lock()))),
      COPY_PNG => Some(LocalClipboard::run(copy_png(std::io::stdin().lock()))),
      _ => None,
    },
    [] | [_, _, ..] => None,
  };

  match copying {
    Some(result) => {
      return match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::error!("clipboard copy: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    None => {}
  }

  let Ok(code) = opened(
    &asked,
    Panel {
      who: WHO,
      command: COMMAND,
      door,
      card,
    },
  );

  code
}
