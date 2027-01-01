use crate::{
  keyboard_layouts::LayoutFault,
  languages::{Language, Locale, Names},
};
use console_core_never::Never;
use console_device_default_applications::keyboard::{Automatic, AutomaticAction};
use console_input_alphabets::Alphabet;
use console_program_contract::Command;

pub trait LanguageSettings: 'static {
  fn supported() -> Result<&'static [Language], Never>;

  fn names() -> Result<&'static Names, Never>;

  fn generated() -> Result<Vec<String>, Never>;

  fn language() -> Result<Option<String>, Never>;

  fn last_language() -> Result<String, Never>;

  fn remember(name: &str) -> Result<(), Never>;

  fn set_locale(locale: &Locale) -> Result<Command, Never>;

  fn dictation() -> Result<String, Never>;

  fn set_dictation(key: &str) -> Result<(), Never>;

  fn active() -> Result<&'static Alphabet, Never>;

  fn layouts() -> Result<Vec<&'static Alphabet>, Never>;

  fn automatic(action: AutomaticAction) -> Result<Automatic, Never>;

  fn set_automatic(action: AutomaticAction, next: Automatic) -> Result<(), Never>;

  fn install(alphabet: &Alphabet) -> Result<(), LayoutFault>;

  fn remove(alphabet: &Alphabet) -> Result<(), LayoutFault>;

  fn select(alphabet: &Alphabet) -> Result<(), LayoutFault>;
}
