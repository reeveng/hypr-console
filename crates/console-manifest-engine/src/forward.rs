//! The words `console` hands to the programs that already own them.
//!
//! `console-update` and the rest stay as they are: a unit, a keybinding and a
//! person at a prompt all still name them. `console` is the same set under one
//! name, so `console update` is `console-update` and `console brightness get`
//! is `console-brightness get`. The engine keeps its own words -- `apply`,
//! `check`, `buttons` -- and a forwarded word never takes one of those.

use std::process::ExitCode;

use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;

struct Exposed {
  word: &'static str,
  program: InternalProgram,
  about: &'static str,
}

const EXPOSED: &[Exposed] = &[
  Exposed {
    word: "application-books",
    program: InternalProgram::Books,
    about: "console-application-books",
  },
  Exposed {
    word: "books",
    program: InternalProgram::Books,
    about: "console-application-books",
  },
  Exposed {
    word: "application-browser",
    program: InternalProgram::BrowserWindow,
    about: "console-application-browser",
  },
  Exposed {
    word: "application-calculator",
    program: InternalProgram::Calculator,
    about: "console-application-calculator",
  },
  Exposed {
    word: "calculator",
    program: InternalProgram::Calculator,
    about: "console-application-calculator",
  },
  Exposed {
    word: "application-camera",
    program: InternalProgram::Camera,
    about: "console-application-camera",
  },
  Exposed {
    word: "camera",
    program: InternalProgram::Camera,
    about: "console-application-camera",
  },
  Exposed {
    word: "application-clipboard",
    program: InternalProgram::Clipboard,
    about: "console-application-clipboard",
  },
  Exposed {
    word: "clipboard",
    program: InternalProgram::Clipboard,
    about: "console-application-clipboard",
  },
  Exposed {
    word: "application-downloads",
    program: InternalProgram::Downloads,
    about: "console-application-downloads",
  },
  Exposed {
    word: "downloads",
    program: InternalProgram::Downloads,
    about: "console-application-downloads",
  },
  Exposed {
    word: "application-files",
    program: InternalProgram::Files,
    about: "console-application-files",
  },
  Exposed {
    word: "files",
    program: InternalProgram::Files,
    about: "console-application-files",
  },
  Exposed {
    word: "application-habits",
    program: InternalProgram::Habits,
    about: "console-application-habits",
  },
  Exposed {
    word: "habits",
    program: InternalProgram::Habits,
    about: "console-application-habits",
  },
  Exposed {
    word: "application-media-viewer",
    program: InternalProgram::Viewer,
    about: "console-application-media-viewer",
  },
  Exposed {
    word: "media-viewer",
    program: InternalProgram::Viewer,
    about: "console-application-media-viewer",
  },
  Exposed {
    word: "application-music",
    program: InternalProgram::Music,
    about: "console-application-music",
  },
  Exposed {
    word: "music",
    program: InternalProgram::Music,
    about: "console-application-music",
  },
  Exposed {
    word: "application-music-library",
    program: InternalProgram::MusicLibrary,
    about: "console-application-music-library",
  },
  Exposed {
    word: "music-library",
    program: InternalProgram::MusicLibrary,
    about: "console-application-music-library",
  },
  Exposed {
    word: "application-notes",
    program: InternalProgram::Notes,
    about: "console-application-notes",
  },
  Exposed {
    word: "notes",
    program: InternalProgram::Notes,
    about: "console-application-notes",
  },
  Exposed {
    word: "application-software-store",
    program: InternalProgram::SoftwareStore,
    about: "console-application-software-store",
  },
  Exposed {
    word: "software-store",
    program: InternalProgram::SoftwareStore,
    about: "console-application-software-store",
  },
  Exposed {
    word: "application-task-manager",
    program: InternalProgram::TaskManager,
    about: "console-application-task-manager",
  },
  Exposed {
    word: "task-manager",
    program: InternalProgram::TaskManager,
    about: "console-application-task-manager",
  },
  Exposed {
    word: "bar",
    program: InternalProgram::Bar,
    about: "console-bar",
  },
  Exposed {
    word: "background-job-outcome",
    program: InternalProgram::BackgroundJobOutcome,
    about: "console-background-job-outcome",
  },
  Exposed {
    word: "battery",
    program: InternalProgram::Battery,
    about: "console-battery",
  },
  Exposed {
    word: "bluetooth",
    program: InternalProgram::Bluetooth,
    about: "console-bluetooth",
  },
  Exposed {
    word: "brightness",
    program: InternalProgram::Brightness,
    about: "console-brightness",
  },
  Exposed {
    word: "hotkey",
    program: InternalProgram::Hotkey,
    about: "console-hotkey",
  },
  Exposed {
    word: "compositor",
    program: InternalProgram::Compositor,
    about: "console-compositor",
  },
  Exposed {
    word: "compositor-service",
    program: InternalProgram::CompositorService,
    about: "console-compositor-service",
  },
  Exposed {
    word: "browser",
    program: InternalProgram::Browser,
    about: "console-browser",
  },
  Exposed {
    word: "browser-renderer-chromium",
    program: InternalProgram::BrowserChromium,
    about: "console-browser-renderer-chromium",
  },
  Exposed {
    word: "guide",
    program: InternalProgram::ButtonGuide,
    about: "console-buttons",
  },
  Exposed {
    word: "confirm",
    program: InternalProgram::Confirm,
    about: "console-confirm",
  },
  Exposed {
    word: "control-center",
    program: InternalProgram::ControlCenter,
    about: "console-control-center",
  },
  Exposed {
    word: "dependencies",
    program: InternalProgram::Dependencies,
    about: "console-dependencies",
  },
  Exposed {
    word: "dictate",
    program: InternalProgram::Dictate,
    about: "console-dictate",
  },
  Exposed {
    word: "engine",
    program: InternalProgram::SearchEngine,
    about: "console-engine",
  },
  Exposed {
    word: "events",
    program: InternalProgram::Events,
    about: "console-events",
  },
  Exposed {
    word: "home",
    program: InternalProgram::Home,
    about: "console-home",
  },
  Exposed {
    word: "input-binding-prompt",
    program: InternalProgram::InputBindingPrompt,
    about: "console-input-binding-prompt",
  },
  Exposed {
    word: "keyboard",
    program: InternalProgram::Keyboard,
    about: "console-keyboard",
  },
  Exposed {
    word: "machine",
    program: InternalProgram::Machine,
    about: "console-machine",
  },
  Exposed {
    word: "notify",
    program: InternalProgram::Notify,
    about: "console-notify",
  },
  Exposed {
    word: "open",
    program: InternalProgram::Open,
    about: "console-open",
  },
  Exposed {
    word: "overview",
    program: InternalProgram::Overview,
    about: "console-overview",
  },
  Exposed {
    word: "panels",
    program: InternalProgram::Panels,
    about: "console-panels",
  },
  Exposed {
    word: "point",
    program: InternalProgram::Point,
    about: "console-point",
  },
  Exposed {
    word: "put-away",
    program: InternalProgram::PutAway,
    about: "console-put-away",
  },
  Exposed {
    word: "report-crash",
    program: InternalProgram::ReportCrash,
    about: "console-report-crash",
  },
  Exposed {
    word: "response-times",
    program: InternalProgram::ResponseTimes,
    about: "console-response-times",
  },
  Exposed {
    word: "backup",
    program: InternalProgram::Backup,
    about: "console-backup",
  },
  Exposed {
    word: "resource-usage",
    program: InternalProgram::ResourceUsage,
    about: "console-resource-usage",
  },
  Exposed {
    word: "resume",
    program: InternalProgram::Resume,
    about: "console-resume",
  },
  Exposed {
    word: "say",
    program: InternalProgram::Say,
    about: "console-say",
  },
  Exposed {
    word: "scale",
    program: InternalProgram::Scale,
    about: "console-scale",
  },
  Exposed {
    word: "screenshot",
    program: InternalProgram::Screenshot,
    about: "console-screenshot",
  },
  Exposed {
    word: "sound-effect",
    program: InternalProgram::SoundEffect,
    about: "console-sound-effect",
  },
  Exposed {
    word: "tap",
    program: InternalProgram::Tap,
    about: "console-tap",
  },
  Exposed {
    word: "update",
    program: InternalProgram::Update,
    about: "console-update",
  },
  Exposed {
    word: "update-pattern",
    program: InternalProgram::UpdatePattern,
    about: "console-update-pattern",
  },
  Exposed {
    word: "updating",
    program: InternalProgram::Updating,
    about: "console-updating",
  },
  Exposed {
    word: "upload-errors",
    program: InternalProgram::UploadErrors,
    about: "console-upload-errors",
  },
  Exposed {
    word: "volume",
    program: InternalProgram::Volume,
    about: "console-volume",
  },
  Exposed {
    word: "paper",
    program: InternalProgram::Paper,
    about: "console-paper",
  },
  Exposed {
    word: "wallpaper",
    program: InternalProgram::Wallpaper,
    about: "console-wallpaper",
  },
  Exposed {
    word: "warm",
    program: InternalProgram::NightShift,
    about: "console-warm",
  },
  Exposed {
    word: "web",
    program: InternalProgram::Web,
    about: "console-web",
  },
  Exposed {
    word: "wifi",
    program: InternalProgram::Wifi,
    about: "console-wifi",
  },
  Exposed {
    word: "do-not-disturb",
    program: InternalProgram::DoNotDisturb,
    about: "console-do-not-disturb",
  },
  Exposed {
    word: "display",
    program: InternalProgram::Display,
    about: "console-display",
  },
  Exposed {
    word: "general",
    program: InternalProgram::General,
    about: "console-general",
  },
  Exposed {
    word: "language",
    program: InternalProgram::Language,
    about: "console-language",
  },
  Exposed {
    word: "power",
    program: InternalProgram::Power,
    about: "console-power",
  },
  Exposed {
    word: "book-appearance",
    program: InternalProgram::BookAppearance,
    about: "console-book-appearance",
  },
  Exposed {
    word: "security",
    program: InternalProgram::Security,
    about: "console-security",
  },
  Exposed {
    word: "status-bar",
    program: InternalProgram::StatusBar,
    about: "console-status-bar",
  },
  Exposed {
    word: "theme",
    program: InternalProgram::Theme,
    about: "console-theme",
  },
];

pub fn program(word: &str) -> Result<Option<InternalProgram>, Never> {
  Ok(
    EXPOSED
      .iter()
      .find_map(|exposed| match exposed.word.cmp(word) {
        std::cmp::Ordering::Equal => Some(exposed.program),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => None,
      }),
  )
}

pub fn run(program: InternalProgram, arguments: &[String]) -> Result<ExitCode, Never> {
  let Ok(mut command) = LocalInternalPrograms::run(program.command());
  command.args(arguments);
  let Err(fault) = console_device_external_programs::Effect::run(
    console_device_external_programs::replace_process(),
    &mut command,
  );
  let Ok(named) = program.name();

  eprintln!("console: {named} would not start: {fault}");

  Ok(ExitCode::FAILURE)
}

pub fn help() -> Result<String, Never> {
  let mut lines = vec![
    "commands".to_string(),
    "the same programs as their own console- names, under this one".to_string(),
  ];
  let widest = match EXPOSED.iter().map(|exposed| exposed.word.len()).max() {
    Some(measured) => {
      let Ok(width) = console_core_number_conversion::fixed_index(measured);

      width
    }
    None => 0u64,
  };
  let Ok(width) = console_core_number_conversion::index(widest);

  for exposed in EXPOSED {
    lines.push(format!(
      "  {:width$}  {}",
      exposed.word,
      exposed.about,
      width = width
    ));
  }

  Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn update_is_console_update_and_apply_stays_the_engine() {
    assert_eq!(program("update"), Ok(Some(InternalProgram::Update)));
    assert_eq!(program("brightness"), Ok(Some(InternalProgram::Brightness)));
    assert_eq!(program("power"), Ok(Some(InternalProgram::Power)));
    assert_eq!(program("theme"), Ok(Some(InternalProgram::Theme)));
    assert_eq!(
      program("do-not-disturb"),
      Ok(Some(InternalProgram::DoNotDisturb))
    );
    assert_eq!(program("display"), Ok(Some(InternalProgram::Display)));
    assert_eq!(program("apply"), Ok(None));
    assert_eq!(program("buttons"), Ok(None));
    assert_eq!(program("guide"), Ok(Some(InternalProgram::ButtonGuide)));
  }

  #[test]
  fn help_names_the_forwarded_words() {
    let Ok(said) = help();

    assert!(said.contains("update"));
    assert!(said.contains("console-update"));
    assert!(said.contains("brightness"));
  }
}
