//! Cold boot reopens a prompt. Only a live kernel image can preserve a
//! terminal's PTY, scrollback, history and running jobs. Never turn foreground
//! argv or an old terminal launch command into work to be performed again.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use console_device_applications::terminal::{Matches, Terminal};
use console_compositor::Window;
use console_operating_system_atomic_writes::LocalFiles;
use console_device_external_programs::shell::recognize;
use console_core_iteration::Step;
use console_core_never::Never;
use console_operating_system::processes::{CommandLine, ProcessId};

const SEARCH_LIMIT: u32 = 64;
const PROMPT: &str = r#"cd -- "$1" && exec "$0" -i"#;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Occupant {
  pub directory: Option<String>,
  pub shell: Option<String>,
}

#[derive(Clone, Copy)]
enum Value {
  Attached,
  Separate,
}

#[derive(Clone, Copy)]
enum Command {
  Flag(&'static str),
  Trailing,
}

#[derive(Clone, Copy)]
struct Configuration {
  subcommand: Option<&'static str>,
  directory: Option<(&'static str, Value)>,
  command: Command,
}

const TERMINALS: &[(&[&str], Configuration)] = &[
  (
    &["alacritty"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-directory", Value::Separate)),
      command: Command::Flag("-e"),
    },
  ),
  (
    &["foot", "ghostty", "tilix"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-directory", Value::Attached)),
      command: Command::Flag("-e"),
    },
  ),
  (
    &["footclient"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-directory", Value::Attached)),
      command: Command::Trailing,
    },
  ),
  (
    &["gnome-terminal"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-directory", Value::Attached)),
      command: Command::Flag("--"),
    },
  ),
  (
    &["kitty"],
    Configuration {
      subcommand: None,
      directory: Some(("--directory", Value::Separate)),
      command: Command::Trailing,
    },
  ),
  (
    &["konsole"],
    Configuration {
      subcommand: None,
      directory: Some(("--workdir", Value::Separate)),
      command: Command::Flag("-e"),
    },
  ),
  (
    &["rio"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-dir", Value::Separate)),
      command: Command::Flag("-e"),
    },
  ),
  (
    &["st", "xterm", "x-terminal-emulator"],
    Configuration {
      subcommand: None,
      directory: None,
      command: Command::Flag("-e"),
    },
  ),
  (
    &["terminator", "xfce4-terminal"],
    Configuration {
      subcommand: None,
      directory: Some(("--working-directory", Value::Attached)),
      command: Command::Flag("-x"),
    },
  ),
  (
    &["rxvt", "urxvt", "urxvtc"],
    Configuration {
      subcommand: None,
      directory: Some(("-cd", Value::Separate)),
      command: Command::Flag("-e"),
    },
  ),
  (
    &["wezterm", "wezterm-gui"],
    Configuration {
      subcommand: Some("start"),
      directory: Some(("--cwd", Value::Separate)),
      command: Command::Flag("--"),
    },
  ),
];

fn configuration(binary: &str) -> Result<Option<Configuration>, Never> {
  Ok(
    TERMINALS
      .iter()
      .find_map(|(names, terminal)| names.contains(&binary).then_some(*terminal)),
  )
}

pub fn restore_command(arguments: &[String], pid: i32) -> Result<Option<Vec<String>>, Never> {
  let first = {
    let optional_first = arguments.first();

    match optional_first {
      Some(matched_first) => matched_first,
      ::core::option::Option::None => return Ok(None),
    }
  };

  let Ok(binary) = binary(first);
  let Ok(terminal) = configuration(binary);

  match terminal {
    ::core::option::Option::None => {
      return Ok(None);
    }
    ::core::option::Option::Some(_configuration) => {}
  }

  let Ok(occupant) = inspect(pid);

  restore(arguments, &occupant)
}

pub fn inspect(pid: i32) -> Result<Occupant, Never> {
  let Ok(within) = shell_within(pid, ShellSelection::First);

  let shell = match within {
    Some(shell) => shell,
    None => return Ok(Occupant::default()),
  };

  let Ok(directory) = directory(shell);
  let Ok(words) = argv_of(shell);
  let named = words.as_ref().and_then(|argv| argv.first()).map(|word| {
    let Ok(name) = binary(word);
    name.to_owned()
  });

  Ok(Occupant {
    directory,
    shell: named,
  })
}

pub fn shell_directory(window: &Window, terminal: &Terminal) -> Result<Option<PathBuf>, Never> {
  let pid = match i32::try_from(window.pid) {
    Ok(pid) => pid,
    Err(_outside_linux_pid_range) => return Ok(None),
  };
  let Ok(recognized) = matches_terminal(pid, terminal, &window.first_class);

  match recognized {
    Matches::Yes => {}
    Matches::No => return Ok(None),
  }

  let Ok(shell) = shell_within(pid, ShellSelection::Unique);

  Ok(shell.and_then(|shell_pid| {
    let Ok(at) = directory_path(shell_pid);

    at
  }))
}

fn matches_terminal(pid: i32, terminal: &Terminal, class: &str) -> Result<Matches, Never> {
  let executable = match LocalFiles::run(ProcessId::from(pid).executable()) {
    Ok(executable) => executable,
    Err(_unavailable_process) => return Ok(Matches::No),
  };
  let name = match executable.file_name().and_then(std::ffi::OsStr::to_str) {
    Some(name) => name,
    None => return Ok(Matches::No),
  };
  let Ok(binary) = binary(name);
  let Ok(configuration) = configuration(binary);

  Ok(configuration.map_or_else(
    || {
      let Ok(selected) = terminal.matches(Path::new(binary), class);
      selected
    },
    |_known| Matches::Yes,
  ))
}

struct OptionWord<'a> {
  terminal: &'a str,
  flag: &'a str,
}

fn presentation(word: OptionWord<'_>) -> Result<Option<Value>, Never> {
  let key = word.flag.split_once('=').map(|(key, _)| key);

  Ok(match (word.terminal, word.flag, key) {
    ("alacritty" | "foot" | "kitty", "--title" | "--class", None) => Some(Value::Separate),
    ("foot", _, Some("--font" | "--title")) => Some(Value::Attached),
    _ => None,
  })
}

fn shell_name(word: &str) -> Result<Option<&str>, Never> {
  let Ok(name) = binary(word);
  let Ok(dialect) = recognize(name);
  Ok(dialect.map(|_| name))
}

fn prompt(words: &[String]) -> Result<Occupant, Never> {
  let (shell, directory) = match words {
    [shell] => (shell, None),
    [sh, option, script, shell, directory] => {
      match (sh.as_str(), option.as_str(), script.as_str()) {
        ("sh", "-c", PROMPT) => (shell, Some(directory.clone())),
        _ => return Ok(Occupant::default()),
      }
    }
    _ => return Ok(Occupant::default()),
  };
  let Ok(name) = shell_name(shell);
  Ok(Occupant {
    directory,
    shell: name.map(str::to_owned),
  })
}

enum Parsed {
  Next,
  Finished,
}

struct Options<'a> {
  name: &'a str,
  configuration: &'a Configuration,
  remaining: std::slice::Iter<'a, String>,
  line: &'a mut Vec<String>,
  saved: Occupant,
}

impl<'a> Options<'a> {
  fn read(mut self) -> Result<Occupant, Never> {
    for _ in self.remaining.clone() {
      let current = match self.remaining.next() {
        Some(word) => word,
        None => break,
      };
      let Ok(parsed) = self.accept(current);

      match parsed {
        Parsed::Next => {}
        Parsed::Finished => break,
      }
    }

    Ok(self.saved)
  }

  fn accept(&mut self, current: &'a String) -> Result<Parsed, Never> {
    let directory_flag = self.configuration.directory.map(|(flag, _)| flag);
    let subcommand = self
      .configuration
      .subcommand
      .reject(|command| *command != current);
    let separate = directory_flag.reject(|flag| *flag != current);
    let attached = current
      .split_once('=')
      .reject(|(key, _)| Some(*key) != directory_flag);

    match (subcommand, separate, attached) {
      (Some(_), _, _) => {}
      (None, Some(_), _) => self.saved.directory = self.remaining.next().cloned(),
      (None, None, Some((_, at))) => self.saved.directory = Some(at.to_owned()),
      (None, None, None) => return self.appearance(current),
    }

    Ok(Parsed::Next)
  }

  fn appearance(&mut self, current: &'a String) -> Result<Parsed, Never> {
    let Ok(value) = presentation(OptionWord {
      terminal: self.name,
      flag: current,
    });

    match value {
      Some(Value::Attached) => self.line.push(current.clone()),
      Some(Value::Separate) => {
        let argument = match self.remaining.next() {
          Some(word) => word,
          None => return Ok(Parsed::Finished),
        };
        self.line.extend([current.clone(), argument.clone()]);
      }
      None => return self.command(current),
    }

    Ok(Parsed::Next)
  }

  fn command(&mut self, current: &'a String) -> Result<Parsed, Never> {
    let rest = self.remaining.as_slice();
    let candidate = match self.configuration.command {
      Command::Flag(flag) => (current == flag).then_some(rest),
      Command::Trailing => rest.is_empty().then_some(core::slice::from_ref(current)),
    };

    match candidate {
      Some(words) => {
        let Ok(found) = prompt(words);
        self.saved.directory = self.saved.directory.take().or(found.directory);
        self.saved.shell = found.shell;
      }
      None => {}
    }

    Ok(Parsed::Finished)
  }
}

pub(crate) fn restore(
  arguments: &[String],
  occupant: &Occupant,
) -> Result<Option<Vec<String>>, Never> {
  let (first, rest) = match arguments.split_first() {
    Some(parts) => parts,
    None => return Ok(None),
  };
  let Ok(name) = binary(first);
  let Ok(known) = configuration(name);
  let configuration = match known {
    Some(terminal) => terminal,
    None => return Ok(None),
  };
  let mut line = vec![first.clone()];
  line.extend(configuration.subcommand.map(str::to_owned));
  let Ok(saved) = Options {
    name,
    configuration: &configuration,
    remaining: rest.iter(),
    line: &mut line,
    saved: Occupant::default(),
  }
  .read();
  let Ok(()) = append_prompt(&mut line, configuration, occupant, &saved);

  Ok(Some(line))
}

fn append_prompt(
  line: &mut Vec<String>,
  configuration: Configuration,
  occupant: &Occupant,
  saved: &Occupant,
) -> Result<(), Never> {
  let directory = occupant
    .directory
    .as_ref()
    .or(saved.directory.as_ref())
    .reject(|at| !Path::new(at).is_absolute());
  let shell = occupant
    .shell
    .as_ref()
    .or(saved.shell.as_ref())
    .and_then(|word| {
      let Ok(recognized) = shell_name(word);
      recognized
    });

  match (configuration.directory, directory) {
    (Some((flag, Value::Attached)), Some(at)) => line.push(format!("{flag}={at}")),
    (Some((flag, Value::Separate)), Some(at)) => line.extend([flag.to_owned(), at.clone()]),
    (None, Some(at)) => {
      let prompt = shell.map_or("sh", |executable| executable);
      line.extend(["-e", "sh", "-c", PROMPT, prompt, at.as_str()].map(str::to_owned));
      return Ok(());
    }
    (_, None) => {}
  }

  append_shell(line, shell, configuration.command)
}

fn append_shell(
  line: &mut Vec<String>,
  shell: Option<&str>,
  command: Command,
) -> Result<(), Never> {
  match (shell, command) {
    (Some(executable), Command::Flag(flag)) => {
      line.extend([flag.to_owned(), executable.to_owned()])
    }
    (Some(executable), Command::Trailing) => line.push(executable.to_owned()),
    (None, _) => {}
  }

  Ok(())
}

#[derive(Clone, Copy)]
enum ShellSelection {
  First,
  Unique,
}

struct ShellSearch {
  select: ShellSelection,
  queue: VecDeque<i32>,
  examined: u32,
  found: Option<i32>,
}

impl ShellSearch {
  fn next(mut self) -> Result<Step<Self, Option<i32>>, Never> {
    let candidate = match self.queue.pop_front() {
      Some(candidate) => candidate,
      None => return Ok(Step::Halt(self.found)),
    };

    self.examined = self.examined.within_limits_add(1);

    match self.examined.cmp(&SEARCH_LIMIT) {
      Ordering::Greater => Ok(Step::Halt(None)),
      Ordering::Less | Ordering::Equal => self.examine(candidate),
    }
  }

  fn examine(mut self, candidate: i32) -> Result<Step<Self, Option<i32>>, Never> {
    let Ok(words) = argv_of(candidate);
    let shell = words
      .as_ref()
      .and_then(|arguments| arguments.first())
      .and_then(|word| {
        let Ok(dialect) = recognize(word);

        dialect
      });

    match (shell, self.select, self.found) {
      (Some(_), ShellSelection::First, _) => return Ok(Step::Halt(Some(candidate))),
      (Some(_), ShellSelection::Unique, Some(_)) => return Ok(Step::Halt(None)),
      (Some(_), ShellSelection::Unique, None) => self.found = Some(candidate),
      (None, _, _) => {
        let Ok(more) = children(candidate);
        self.queue.extend(more);
      }
    }

    Ok(Step::Again(self))
  }
}

fn shell_within(pid: i32, select: ShellSelection) -> Result<Option<i32>, Never> {
  let Ok(first) = children(pid);
  let search = ShellSearch {
    select,
    queue: VecDeque::from(first),
    examined: 0,
    found: None,
  };
  let searched = console_core_iteration::iterate(search, ShellSearch::next);

  Ok(match searched {
    Ok(found) => found,
    Err(_endless) => None,
  })
}

fn children(pid: i32) -> Result<Vec<i32>, Never> {
  Ok(match LocalFiles::run(ProcessId::from(pid).children()) {
    Ok(children) => children,
    Err(_process_unavailable) => Vec::new(),
  })
}

fn argv_of(pid: i32) -> Result<Option<Vec<String>>, Never> {
  Ok(match LocalFiles::run(ProcessId::from(pid).command_line()) {
    Ok(CommandLine::Arguments(words)) => Some(words),
    Ok(CommandLine::Empty) => None,
    Err(_process_unavailable) => None,
  })
}

fn directory(pid: i32) -> Result<Option<String>, Never> {
  let Ok(path) = directory_path(pid);

  Ok(path.and_then(|at| at.to_str().map(str::to_string)))
}

fn directory_path(pid: i32) -> Result<Option<PathBuf>, Never> {
  Ok(
    match LocalFiles::run(ProcessId::from(pid).working_directory()) {
      Ok(at) => Some(at),
      Err(_process_unavailable) => None,
    },
  )
}

fn binary_path(word: &str) -> Result<&str, Never> {
  Ok(match word.strip_prefix('-') {
    Some(after) => after,
    None => word,
  })
}

fn binary(word: &str) -> Result<&str, Never> {
  let Ok(path) = binary_path(word);

  let base = path.rsplit('/').next().map_or(path, |name| name);
  Ok(
    base
      .strip_prefix('.')
      .and_then(|name| name.strip_suffix("-wrapped"))
      .map_or(base, |name| name),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn arguments(words: &[&str]) -> Result<Vec<String>, Never> {
    Ok(words.iter().map(|word| (*word).to_string()).collect())
  }

  #[test]
  fn a_running_job_never_becomes_a_cold_start_command() {
    let occupant = Occupant {
      directory: Some("/work/one two".to_owned()),
      shell: Some("-/usr/bin/zsh".to_owned()),
    };

    for (before, after) in [
      (
        vec!["alacritty", "--title", "Notes", "-e", "deploy", "live"],
        vec![
          "alacritty",
          "--title",
          "Notes",
          "--working-directory",
          "/work/one two",
          "-e",
          "zsh",
        ],
      ),
      (
        vec![
          "foot",
          "--font=Mono",
          "--working-directory=/old",
          "-e",
          "nvim",
        ],
        vec![
          "foot",
          "--font=Mono",
          "--working-directory=/work/one two",
          "-e",
          "zsh",
        ],
      ),
      (
        vec!["kitty", "--directory", "/old", "job"],
        vec!["kitty", "--directory", "/work/one two", "zsh"],
      ),
      (
        vec!["wezterm", "start", "--cwd", "/old", "--", "job"],
        vec!["wezterm", "start", "--cwd", "/work/one two", "--", "zsh"],
      ),
      (
        vec!["xterm", "-e", "job"],
        vec!["xterm", "-e", "sh", "-c", PROMPT, "zsh", "/work/one two"],
      ),
    ] {
      let Ok(input) = arguments(&before);
      let Ok(expected) = arguments(&after);
      assert_eq!(restore(&input, &occupant), Ok(Some(expected.clone())));
      assert_eq!(
        restore(&expected, &Occupant::default()),
        Ok(Some(expected.clone()))
      );
    }
  }

  #[test]
  fn a_missing_shell_cannot_fall_back_to_the_original_terminal_command() {
    for words in [
      vec!["alacritty", "-e", "bash", "-c", "deploy"],
      vec!["alacritty", "--command=deploy"],
      vec!["alacritty", "-o", "terminal.shell.program=deploy"],
      vec!["foot", "deploy"],
      vec!["kitty", "deploy"],
      vec!["x-terminal-emulator", "-e", "deploy"],
    ] {
      let Ok(input) = arguments(&words);
      let expected = input.iter().take(1).cloned().collect();
      assert_eq!(restore(&input, &Occupant::default()), Ok(Some(expected)));
    }

    let Ok(other) = arguments(&["librewolf"]);
    assert_eq!(restore(&other, &Occupant::default()), Ok(None));
  }

  #[test]
  fn names_a_program_without_its_path_or_a_login_shell_s_dash() {
    assert_eq!(binary("/usr/bin/zsh"), Ok("zsh"));
    assert_eq!(binary("-zsh"), Ok("zsh"));
    assert_eq!(binary("-/usr/bin/zsh"), Ok("zsh"));
    assert_eq!(binary_path("-/usr/bin/zsh"), Ok("/usr/bin/zsh"));
  }

  #[test]
  fn says_nothing_about_a_process_tree_with_no_shell_in_it() {
    let Ok(mine) = console_core_number_conversion::fitted::<u32, i32>(std::process::id());

    assert_eq!(inspect(mine), Ok(Occupant::default()));
  }
}
