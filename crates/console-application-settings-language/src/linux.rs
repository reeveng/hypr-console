use crate::LanguageSettings;
use crate::languages;
use crate::{
  keyboard_layouts::LayoutFault,
  languages::{Language, Locale, Names},
};
use console_application_settings_controls::Linux;
use console_application_settings_general::machine::MachineSetting;
use console_operating_system_atomic_writes::LocalFiles;
use console_core_computer_concepts::Equality;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_default_applications::keyboard::LocalDefaults;
use console_device_default_applications::keyboard::{Automatic, AutomaticAction};
use console_input_alphabets::Alphabet;
use console_input_language::LocalLanguage;
use console_panel_user_interface::before::{LocalObservations, keep, last};
use console_panel_user_interface::running::run_output;
use console_program_contract::Command;
use std::path::Path;
use std::sync::OnceLock;

impl LanguageSettings for Linux {
  fn supported() -> Result<&'static [Language], Never> {
    let Ok(languages) = supported_languages();
    Ok(languages)
  }

  fn names() -> Result<&'static Names, Never> {
    names()
  }

  fn generated() -> Result<Vec<String>, Never> {
    generated()
  }

  fn language() -> Result<Option<String>, Never> {
    lang()
  }

  fn last_language() -> Result<String, Never> {
    LocalObservations::run(last(LANGUAGE_NAME))
  }

  fn remember(name: &str) -> Result<(), Never> {
    LocalObservations::run(keep(LANGUAGE_NAME, name.as_bytes()))
  }

  fn set_locale(locale: &Locale) -> Result<Command, Never> {
    let Ok(language_2) = MachineSetting::Language.word();
    Command::external(
      Program::Sudo,
      &[
        "-n",
        "console-machine",
        language_2,
        &locale.name,
        &locale.charset,
      ],
    )
  }

  fn dictation() -> Result<String, Never> {
    console_input_dictation::languages::current()
  }

  fn set_dictation(key: &str) -> Result<(), Never> {
    console_input_dictation::languages::choose(key)
  }

  fn active() -> Result<&'static Alphabet, Never> {
    LocalLanguage::run(console_input_language::active())
  }

  fn layouts() -> Result<Vec<&'static Alphabet>, Never> {
    LocalDefaults::run(console_input_alphabets::current())
  }

  fn automatic(action: AutomaticAction) -> Result<Automatic, Never> {
    LocalDefaults::run(action.setting())
  }

  fn set_automatic(action: AutomaticAction, next: Automatic) -> Result<(), Never> {
    LocalDefaults::run(action.choose(next))
  }

  fn install(alphabet: &Alphabet) -> Result<(), LayoutFault> {
    install(alphabet)
  }

  fn remove(alphabet: &Alphabet) -> Result<(), LayoutFault> {
    remove(alphabet)
  }

  fn select(alphabet: &Alphabet) -> Result<(), LayoutFault> {
    LocalLanguage::run(console_input_language::select(alphabet)).map_err(LayoutFault::Select)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Description<'a>(&'a str);

fn run(at: &str, what: Description<'_>) -> Result<String, Never> {
  let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(Path::new(at)));

  Ok(match held {
    console_operating_system_atomic_writes::Stored::Text(said) => said,
    console_operating_system_atomic_writes::Stored::Absent => String::new(),
    console_operating_system_atomic_writes::Stored::Failed(fault) => {
      console_core_logging::warn!(
        "settings-panel: {at} is {}, and it will not be read: {fault}. The list is \
                 drawn empty, which is a machine that says it can do nothing rather than one \
                 that quietly offers half.",
        what.0
      );

      String::new()
    }
  })
}

fn names() -> Result<&'static Names, Never> {
  static ASKED: OnceLock<Names> = OnceLock::new();

  Ok(ASKED.get_or_init(|| {
    let Ok(names) = Names::here();

    names
  }))
}

fn supported_languages() -> Result<&'static Vec<Language>, Never> {
  static ASKED: OnceLock<Vec<Language>> = OnceLock::new();

  Ok(ASKED.get_or_init(|| {
    let Ok(said) = run(
      languages::SUPPORTED,
      Description("every language glibc can make"),
    );
    let Ok(supported) = languages::supported(&said);
    let Ok(names) = names();
    let Ok(spoken) = languages::languages(&supported, names);

    spoken
  }))
}

fn generated() -> Result<Vec<String>, Never> {
  let Ok(said) =
    console_panel_user_interface::running::background(run_output(Program::Locale, &["-a"]));

  languages::generated(&said)
}

fn lang() -> Result<Option<String>, Never> {
  let Ok(said) = console_panel_user_interface::running::background(run_output(
    Program::Localectl,
    &["status"],
  ));

  languages::parse_lang(&said)
}

const LANGUAGE_NAME: &str = "current language name";

fn install(alphabet: &Alphabet) -> Result<(), LayoutFault> {
  save_installation(alphabet, Installation::Present)?;

  LocalLanguage::run(console_input_language::select(alphabet)).map_err(LayoutFault::Select)
}

fn remove(alphabet: &Alphabet) -> Result<(), LayoutFault> {
  let Ok(active) = LocalLanguage::run(console_input_language::active());
  let selected = match Equality::from(active.key == alphabet.key) {
    Equality::Equal => {
      let Ok(latin) = console_input_alphabets::latin();

      latin
    }
    Equality::Unequal => active,
  };

  LocalLanguage::run(console_input_language::select(selected)).map_err(LayoutFault::Select)?;
  save_installation(alphabet, Installation::Absent)?;
  let Ok(()) = LocalLanguage::run(console_input_language::reload_screen());

  Ok(())
}

enum Installation {
  Present,
  Absent,
}

fn save_installation(alphabet: &Alphabet, installation: Installation) -> Result<(), LayoutFault> {
  let install = matches!(installation, Installation::Present);
  let Ok(installed) = LocalDefaults::run(console_input_alphabets::current());
  let present = installed.iter().any(|other| other.key == alphabet.key);

  match Equality::from(present == install) {
    Equality::Equal => {
      return Ok(());
    }
    Equality::Unequal => {}
  }

  let Ok(keys) = console_input_alphabets::toggle(&installed, alphabet.key);
  let Ok(()) = LocalDefaults::run(console_input_alphabets::choose(&keys));
  let Ok(updated) = LocalDefaults::run(console_input_alphabets::current());

  match Equality::from(updated.iter().any(|other| other.key == alphabet.key) == install) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(LayoutFault::Save),
  }
}
