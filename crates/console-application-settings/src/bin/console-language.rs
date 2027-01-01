//! The language of the machine, the keyboard, and dictation.
//!
//!     console-language get | list
//!     console-language set LOCALE
//!     console-language layouts
//!     console-language layout KEY
//!     console-language dictation [KEY]
//!
//! Setting a language is the same request the Language tab makes: `console-machine`
//! makes the locale if this machine does not have it yet, then uses it.

use std::process::{Command, ExitCode, ExitStatus};

use console_application_settings_controls::Linux;
use console_application_settings_language::keyboard_layouts::LayoutFault;
use console_application_settings_language::languages::{Language, Locale};
use console_application_settings_language::{DICTATION, LanguageSettings};
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError};
use console_device_internal_programs::InternalCommand as _;
use console_device_external_programs::ExternalCommand as _;
use console_device_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_words::Words;
use console_program_contract::Executable;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-language",
  about: "the language of the machine, the keyboard, and dictation",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "get", about = "the language, keyboard and dictation in use")]
  Get,
  #[words(word = "list", about = "every locale this machine can use")]
  List,
  #[words(
    word = "set",
    about = "use LOCALE, making it first if it has not been made"
  )]
  Set,
  #[words(word = "layouts", about = "the keyboards installed")]
  Layouts,
  #[words(
    word = "layout",
    about = "type with KEY, installing it when it is not installed"
  )]
  Layout,
  #[words(word = "dictation", about = "the dictation language, or set KEY")]
  Dictation,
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
  Locale(LocaleRequest),
  Keyboard(KeyboardRequest),
  Dictation(DictationRequest),
}

enum DictationRequest {
  Dictation,
  DictationSet(&'static str),
}

enum KeyboardRequest {
  Layouts,
  Layout(String),
}

enum LocaleRequest {
  Get,
  List,
  Set(String),
}

enum NameMatch {
  Same,
  Different,
}

impl From<bool> for NameMatch {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

enum InstalledKeyboard {
  Present,
  Absent,
}

impl From<bool> for InstalledKeyboard {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

enum LocaleFault {
  Unknown(String),
  Ambiguous(String),
}

impl std::fmt::Display for LocaleFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Unknown(word) => write!(to, "no language called {word}"),
      Self::Ambiguous(word) => write!(
        to,
        "{word} names more than one language, say the charset too"
      ),
    }
  }
}

enum LanguageFault {
  Locale(LocaleFault),
  NoKeyboard { key: String },
  Layout(LayoutFault),
  Wait(std::io::Error),
  Exited(ExitStatus),
}

impl std::fmt::Display for LanguageFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Locale(fault) => write!(to, "{fault}"),
      Self::NoKeyboard { key } => write!(to, "no keyboard called {key}"),
      Self::Layout(fault) => write!(to, "{fault}"),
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
  (Asked::Get, |line| {
    line
      .exactly([])
      .map(|[]| Request::Locale(LocaleRequest::Get))
  }),
  (Asked::List, |line| {
    line
      .exactly([])
      .map(|[]| Request::Locale(LocaleRequest::List))
  }),
  (Asked::Set, |line| {
    line
      .exactly(["LOCALE"])
      .map(|[name]| Request::Locale(LocaleRequest::Set(name.clone())))
  }),
  (Asked::Layouts, |line| {
    line
      .exactly([])
      .map(|[]| Request::Keyboard(KeyboardRequest::Layouts))
  }),
  (Asked::Layout, |line| {
    line
      .exactly(["KEY"])
      .map(|[name]| Request::Keyboard(KeyboardRequest::Layout(name.clone())))
  }),
  (Asked::Dictation, |line| {
    let Ok(operands) = line.operands();
    line.validate(dictation_request(operands))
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

fn dictation_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Dictation(DictationRequest::Dictation)),
    [key] => match DICTATION.schema.decode(key) {
      Ok(language) => Ok(Request::Dictation(DictationRequest::DictationSet(
        language.key,
      ))),
      Err(_unknown) => Operand("KEY").invalid(key),
    },
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn carry(request: Request) -> Result<Vec<String>, LanguageFault> {
  match request {
    Request::Locale(task) => carry_locale(task),
    Request::Keyboard(task) => carry_keyboard(task),
    Request::Dictation(task) => carry_dictation(task),
  }
}

fn carry_dictation(request: DictationRequest) -> Result<Vec<String>, LanguageFault> {
  match request {
    DictationRequest::Dictation => dictation(),
    DictationRequest::DictationSet(key) => {
      let Ok(()) = Linux::set_dictation(key);

      dictation()
    }
  }
}

fn carry_keyboard(request: KeyboardRequest) -> Result<Vec<String>, LanguageFault> {
  match request {
    KeyboardRequest::Layouts => layouts(),
    KeyboardRequest::Layout(key) => layout(&key),
  }
}

fn carry_locale(request: LocaleRequest) -> Result<Vec<String>, LanguageFault> {
  match request {
    LocaleRequest::Get => current(),
    LocaleRequest::List => list(),
    LocaleRequest::Set(name) => choose(&name),
  }
}

fn current() -> Result<Vec<String>, LanguageFault> {
  let Ok(language) = Linux::language();
  let Ok(active) = Linux::active();
  let Ok(dictation) = Linux::dictation();
  let locale = match language {
    Some(name) => name,
    None => "unset".to_string(),
  };

  Ok(vec![
    format!("locale\t{locale}"),
    format!("layout\t{}", active.key),
    format!("dictation\t{dictation}"),
  ])
}

fn list() -> Result<Vec<String>, LanguageFault> {
  let Ok(languages) = Linux::supported();
  let mut lines = Vec::new();

  for language in languages {
    for locale in &language.locales {
      lines.push(format!(
        "{}.{}\t{}",
        locale.name, locale.charset, language.says
      ));
    }
  }

  Ok(lines)
}

fn choose(word: &str) -> Result<Vec<String>, LanguageFault> {
  let Ok(languages) = Linux::supported();
  let locale = locate(word, languages)?;
  let Ok(command) = Linux::set_locale(locale);
  run_contract(command)?;
  let named = format!("{}.{}", locale.name, locale.charset);
  let Ok(()) = Linux::remember(&named);

  current()
}

fn locate<'a>(word: &str, languages: &'a [Language]) -> Result<&'a Locale, LanguageFault> {
  let Ok(exact) = exact_locale(word, languages);

  match exact {
    Some(locale) => Ok(locale),
    None => unique_locale(word, languages),
  }
}

fn exact_locale<'a>(word: &str, languages: &'a [Language]) -> Result<Option<&'a Locale>, Never> {
  for language in languages {
    for locale in &language.locales {
      let named = format!("{}.{}", locale.name, locale.charset);

      match NameMatch::from(named == word) {
        NameMatch::Same => return Ok(Some(locale)),
        NameMatch::Different => {}
      }
    }
  }

  Ok(None)
}

fn unique_locale<'a>(word: &str, languages: &'a [Language]) -> Result<&'a Locale, LanguageFault> {
  let Ok(matched) = named_locales(word, languages);

  match matched.as_slice() {
    [one] => Ok(one),
    [] => Err(LanguageFault::Locale(LocaleFault::Unknown(
      word.to_string(),
    ))),
    [_, _, ..] => Err(LanguageFault::Locale(LocaleFault::Ambiguous(
      word.to_string(),
    ))),
  }
}

fn named_locales<'a>(word: &str, languages: &'a [Language]) -> Result<Vec<&'a Locale>, Never> {
  let mut matched = Vec::new();

  for language in languages {
    for locale in &language.locales {
      match NameMatch::from(locale.name == word) {
        NameMatch::Same => matched.push(locale),
        NameMatch::Different => {}
      }
    }
  }

  Ok(matched)
}

fn layouts() -> Result<Vec<String>, LanguageFault> {
  let Ok(installed) = Linux::layouts();
  let Ok(active) = Linux::active();

  Ok(
    installed
      .into_iter()
      .map(|alphabet| {
        let mark = match InstalledKeyboard::from(alphabet.key == active.key) {
          InstalledKeyboard::Present => "current",
          InstalledKeyboard::Absent => "installed",
        };

        format!("{}\t{mark}", alphabet.key)
      })
      .collect(),
  )
}

fn layout(key: &str) -> Result<Vec<String>, LanguageFault> {
  let alphabet = alphabet_named(key)?;

  prepare_layout(alphabet)?;

  layouts()
}

fn alphabet_named(
  key: &str,
) -> Result<&'static console_input_alphabets::Alphabet, LanguageFault> {
  match console_input_alphabets::ALPHABETS.decode(key) {
    Ok(alphabet) => Ok(alphabet),
    Err(_unknown) => Err(LanguageFault::NoKeyboard {
      key: key.to_string(),
    }),
  }
}

fn prepare_layout(alphabet: &console_input_alphabets::Alphabet) -> Result<(), LanguageFault> {
  let Ok(installed) = Linux::layouts();
  let present = installed.iter().any(|one| one.key == alphabet.key);

  match InstalledKeyboard::from(present) {
    InstalledKeyboard::Present => Linux::select(alphabet).map_err(LanguageFault::Layout),
    InstalledKeyboard::Absent => {
      Linux::install(alphabet).map_err(LanguageFault::Layout)?;

      Linux::select(alphabet).map_err(LanguageFault::Layout)
    }
  }
}

fn dictation() -> Result<Vec<String>, LanguageFault> {
  let Ok(key) = Linux::dictation();

  Ok(vec![key])
}

fn run_contract(command: console_program_contract::Command) -> Result<(), LanguageFault> {
  let Ok(mut spawned) = spawn(command.program);
  spawned.args(command.arguments);
  let waited = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut spawned,
  );
  let status = match waited {
    Ok(status) => status,
    Err(fault) => return Err(LanguageFault::Wait(fault)),
  };

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(LanguageFault::Exited(status)),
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
  fn keyboard_operands_use_the_registered_alphabets() -> Result<(), &'static str> {
    for alphabet in console_input_alphabets::ALPHABETS.entries {
      let found = alphabet_named(alphabet.key).map_err(|_missing| "registered layout missing")?;
      assert_eq!(found, alphabet);
    }

    assert!(matches!(
      alphabet_named("unknown"),
      Err(LanguageFault::NoKeyboard { .. })
    ));

    Ok(())
  }

  #[test]
  fn dictation_requires_a_registered_language() -> Result<(), ValidationError> {
    let choice = request(&["dictation".to_owned(), "nl".to_owned()])?;
    assert!(matches!(
      choice,
      Request::Dictation(DictationRequest::DictationSet("nl"))
    ));
    assert!(matches!(
      request(&["dictation".to_owned(), "unknown".to_owned()]),
      Err(_unknown_option)
    ));
    Ok(())
  }

  #[test]
  fn set_takes_a_locale_and_dictation_can_be_read() -> Result<(), ValidationError> {
    let got = request(&["get".to_string()])?;

    assert!(matches!(got, Request::Locale(LocaleRequest::Get)));

    let chosen = request(&["set".to_string(), "en_US.UTF-8".to_string()])?;

    match chosen {
      Request::Locale(LocaleRequest::Set(name)) => assert_eq!(name, "en_US.UTF-8"),
      Request::Locale(LocaleRequest::Get)
      | Request::Locale(LocaleRequest::List)
      | Request::Keyboard(KeyboardRequest::Layouts)
      | Request::Keyboard(KeyboardRequest::Layout(_))
      | Request::Dictation(DictationRequest::Dictation)
      | Request::Dictation(DictationRequest::DictationSet(_)) => {
        assert_eq!("set", "another request")
      }
    }

    let dictation = request(&["dictation".to_string()])?;

    assert!(matches!(
      dictation,
      Request::Dictation(DictationRequest::Dictation)
    ));

    Ok(())
  }
}
