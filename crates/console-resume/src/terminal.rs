//! Cold boot reopens a prompt. Only a live kernel image can preserve a
//! terminal's PTY, scrollback, history and running jobs. Never turn foreground
//! argv or an old terminal launch command into work to be performed again.

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use console_applications::terminal::{Matches, Terminal};
use console_compositor::Window;
use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::shell::recognize;
use console_core_iteration::Step;
use console_core_never::Never;
use console_operating_system_linux::processes::{CommandLine, ProcessId};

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

enum Command {
  Flag(&'static str),
  Trailing,
}

struct Configuration {
  subcommand: Option<&'static str>,
  directory: Option<(&'static str, Value)>,
  command: Command,
}

fn configuration(binary: &str) -> Result<Option<Configuration>, Never> {
  let attached = |flag| Some((flag, Value::Attached));
  let separate = |flag| Some((flag, Value::Separate));

  Ok(Some(match binary {
    "alacritty" => Configuration {
      subcommand: None,
      directory: separate("--working-directory"),
      command: Command::Flag("-e"),
    },
    "foot" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Flag("-e"),
    },
    "footclient" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Trailing,
    },
    "ghostty" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Flag("-e"),
    },
    "gnome-terminal" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Flag("--"),
    },
    "kitty" => Configuration {
      subcommand: None,
      directory: separate("--directory"),
      command: Command::Trailing,
    },
    "konsole" => Configuration {
      subcommand: None,
      directory: separate("--workdir"),
      command: Command::Flag("-e"),
    },
    "rio" => Configuration {
      subcommand: None,
      directory: separate("--working-dir"),
      command: Command::Flag("-e"),
    },
    "st" | "xterm" | "x-terminal-emulator" => Configuration {
      subcommand: None,
      directory: None,
      command: Command::Flag("-e"),
    },
    "terminator" | "xfce4-terminal" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Flag("-x"),
    },
    "tilix" => Configuration {
      subcommand: None,
      directory: attached("--working-directory"),
      command: Command::Flag("-e"),
    },
    "rxvt" | "urxvt" | "urxvtc" => Configuration {
      subcommand: None,
      directory: separate("-cd"),
      command: Command::Flag("-e"),
    },
    "wezterm" | "wezterm-gui" => Configuration {
      subcommand: Some("start"),
      directory: separate("--cwd"),
      command: Command::Flag("--"),
    },
    _something_this_does_not_know => return Ok(None),
  }))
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
  let executable = match LocalFiles::run(ProcessId::from(pid).executable()) {
    Ok(executable) => executable,
    Err(_unavailable_process) => return Ok(None),
  };
  let name = match executable.file_name().and_then(std::ffi::OsStr::to_str) {
    Some(name) => name,
    None => return Ok(None),
  };
  let Ok(binary) = binary(name);

  let Ok(configuration) = configuration(binary);
  let Ok(selected) = terminal.matches(Path::new(binary), &window.first_class);

  match (configuration, selected) {
    (Some(_), _) | (None, Matches::Yes) => {}
    (None, Matches::No) => return Ok(None),
  }

  let Ok(shell) = shell_within(pid, ShellSelection::Unique);

  Ok(shell.and_then(|shell_pid| {
    let Ok(at) = directory_path(shell_pid);

    at
  }))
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

fn options(
  name: &str,
  configuration: &Configuration,
  arguments: &[String],
  line: &mut Vec<String>,
) -> Result<Occupant, Never> {
  let mut saved = Occupant::default();
  let mut remaining = arguments.iter();
  let directory_flag = configuration.directory.map(|(flag, _)| flag);

  for _ in arguments {
    let current = match remaining.next() {
      Some(word) => word,
      None => break,
    };

    let subcommand = configuration
      .subcommand
      .filter(|command| *command == current);
    let separate = directory_flag.filter(|flag| *flag == current);
    let attached = current
      .split_once('=')
      .filter(|(key, _)| Some(*key) == directory_flag);

    match (subcommand, separate, attached) {
      (Some(_), _, _) => continue,
      (None, Some(_), _) => {
        saved.directory = remaining.next().cloned();
        continue;
      }
      (None, None, Some((_, at))) => {
        saved.directory = Some(at.to_owned());
        continue;
      }
      (None, None, None) => {}
    }

    let Ok(value) = presentation(OptionWord {
      terminal: name,
      flag: current,
    });

    match value {
      Some(Value::Attached) => line.push(current.clone()),
      Some(Value::Separate) => {
        let argument = match remaining.next() {
          Some(word) => word,
          None => break,
        };
        line.extend([current.clone(), argument.clone()]);
      }
      None => {
        let rest = remaining.as_slice();
        let candidate = match configuration.command {
          Command::Flag(flag) => Some(rest).filter(|_| current == flag),
          Command::Trailing => Some(core::slice::from_ref(current)).filter(|_| rest.is_empty()),
        };
        let Ok(found) = match candidate {
          Some(words) => prompt(words),
          None => break,
        };
        saved.directory = saved.directory.or(found.directory);
        saved.shell = found.shell;
        break;
      }
    }
  }

  Ok(saved)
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
  let Ok(saved) = options(name, &configuration, rest, &mut line);
  let directory = occupant
    .directory
    .as_ref()
    .or(saved.directory.as_ref())
    .filter(|at| Path::new(at).is_absolute());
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
      let prompt = match shell {
        Some(executable) => executable,
        None => "sh",
      };
      line.extend(["-e", "sh", "-c", PROMPT, prompt, at.as_str()].map(str::to_owned));
      return Ok(Some(line));
    }
    (_, None) => {}
  }

  match (shell, configuration.command) {
    (Some(executable), Command::Flag(flag)) => {
      line.extend([flag.to_owned(), executable.to_owned()])
    }
    (Some(executable), Command::Trailing) => line.push(executable.to_owned()),
    (None, _) => {}
  }

  Ok(Some(line))
}

#[derive(Clone, Copy)]
enum ShellSelection {
  First,
  Unique,
}

fn shell_within(pid: i32, select: ShellSelection) -> Result<Option<i32>, Never> {
  let Ok(first) = children(pid);

  let searched = console_core_iteration::iterate(
    (VecDeque::from(first), 0_u32, None),
    |(mut queue, examined, found)| {
      let candidate = match queue.pop_front() {
        Some(candidate) => candidate,
        None => return Ok(Step::Halt(found)),
      };

      let examined_2 = examined.saturating_add(1);

      match examined_2.cmp(&SEARCH_LIMIT) {
        Ordering::Greater => return Ok(Step::Halt(None)),
        Ordering::Less | Ordering::Equal => {}
      }

      let Ok(words) = argv_of(candidate);

      let shell = words
        .as_ref()
        .and_then(|words_2| words_2.first())
        .and_then(|word| {
          let Ok(dialect) = recognize(word);

          dialect
        });

      match shell {
        Some(_known_shell) => {
          return Ok(match (select, found) {
            (ShellSelection::First, _) => Step::Halt(Some(candidate)),
            (ShellSelection::Unique, Some(_)) => Step::Halt(None),
            (ShellSelection::Unique, None) => Step::Again((queue, examined_2, Some(candidate))),
          });
        }
        None => {}
      }

      let Ok(more) = children(candidate);

      queue.extend(more);

      Ok(Step::Again((queue, examined_2, found)))
    },
  );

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
