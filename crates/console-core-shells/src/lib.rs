//! Shell dialects, terminal replay arguments, and POSIX command text.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use console_core_never::Never;
use console_core_shells_bash::Bash;
use console_core_shells_fish::Fish;
use console_core_shells_posix::Posix;
use console_core_shells_zsh::Zsh;

pub use console_core_shells_contract::{ReplayBackend, Script, Startup};

pub fn quote(word: &str) -> Result<String, Never> {
  Ok(format!("'{}'", word.replace('\'', r"'\''")))
}

pub fn quote_word(word: &str) -> Result<String, Never> {
  let safe = |letter: char| matches!(letter, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '/' | ':' | '=' | '@' | '+' | ',');

  match (word, word.chars().find(|letter| !safe(*letter))) {
    ("", _) | (_, Some(_)) => quote(word),
    (_, None) => Ok(word.to_owned()),
  }
}

pub fn join(words: impl IntoIterator<Item = impl AsRef<str>>) -> Result<String, Never> {
  let arguments: Vec<String> = words
    .into_iter()
    .map(|word| {
      let text = word.as_ref();
      let bare = match text { "" => false, _ => text.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-' | b'/' | b'+')), };

      match bare.then_some(text) {
        Some(unquoted) => unquoted.to_owned(),
        None => {
          let Ok(quoted) = quote(text);

          quoted
        }
      }
    })
    .collect();

  Ok(arguments.join(" "))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
  Bash,
  Posix,
  Fish,
  Zsh,
  Other,
}

pub fn recognize(executable: &str) -> Result<Option<Dialect>, Never> {
  let path = executable
    .strip_prefix('-')
    .map_or(executable, |after| after);
  let name = path.rsplit('/').next().map_or(path, |component| component);

  Ok(match name {
    "ash" | "dash" | "ksh" | "mksh" | "oksh" | "sh" => Some(Dialect::Posix),
    "bash" => Some(Dialect::Bash),
    "fish" => Some(Dialect::Fish),
    "zsh" => Some(Dialect::Zsh),
    "csh" | "elvish" | "nu" | "pwsh" | "tcsh" | "xonsh" => Some(Dialect::Other),
    _ => None,
  })
}

pub struct Replay<'a> {
  pub shell: &'a str,
  pub directory: Option<&'a str>,
  pub program: &'a [String],
}

pub struct SystemShell<'a>(pub &'a str);

pub fn replay(
  Replay {
    shell,
    directory,
    program,
  }: Replay<'_>,
  SystemShell(system_shell): SystemShell<'_>,
) -> Result<Vec<String>, Never> {
  let prompt = shell.strip_prefix('-').map_or(shell, |path| path);
  let Ok(dialect) = recognize(prompt);
  let (executable, Ok(script)) = match dialect {
    Some(Dialect::Bash) => (prompt, Bash.script()),
    Some(Dialect::Posix) => (prompt, Posix(Startup::Interactive).script()),
    Some(Dialect::Fish) => (prompt, Fish.script()),
    Some(Dialect::Zsh) => (prompt, Zsh.script()),
    Some(Dialect::Other) | None => (system_shell, Posix(Startup::InheritedEnvironment).script()),
  };
  let startup = match script.startup {
    Startup::Interactive => Some("-i"),
    Startup::InheritedEnvironment => None,
  };
  let folder = match directory {
    Some(at) => at,
    None => "",
  };

  Ok(
    core::iter::once(executable)
      .chain(startup)
      .chain(script.arguments)
      .chain([prompt, folder])
      .chain(program.iter().map(String::as_str))
      .map(str::to_owned)
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn remote_arguments_quote_shell_metacharacters_and_preserve_empty_words() {
    assert_eq!(
      join(["tool", "", "two words", "it's", "$HOME", "one\ntwo", "*"]),
      Ok("tool '' 'two words' 'it'\\''s' '$HOME' 'one\ntwo' '*'".to_owned())
    );
  }

  #[test]
  fn replay_passes_a_directory_and_program_arguments_as_data_for_each_shell() {
    let program = [
      "editor".to_owned(),
      "chapter; draft".to_owned(),
      "".to_owned(),
    ];

    for (shell, executable) in [
      ("/bin/bash", "/bin/bash"),
      ("/bin/dash", "/bin/dash"),
      ("/bin/zsh", "/bin/zsh"),
      ("/bin/fish", "/bin/fish"),
      ("/bin/tcsh", "sh"),
    ] {
      let Ok(arguments) = replay(
        Replay {
          shell,
          directory: Some("/drafts and notes"),
          program: &program,
        },
        SystemShell("sh"),
      );
      assert_eq!(arguments.first().map(String::as_str), Some(executable));
      assert!(arguments.ends_with(&[
        shell.to_owned(),
        "/drafts and notes".to_owned(),
        "editor".to_owned(),
        "chapter; draft".to_owned(),
        String::new(),
      ]));
    }
  }
}
