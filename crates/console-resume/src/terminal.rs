//! What a terminal window was showing, beyond the terminal itself.
//!
//! A terminal's own command line records where it was told to start, once, and
//! says nothing about the shell inside it. Replaying only that line hands back an
//! empty prompt in the directory the window was opened in, whatever it held by
//! the time the session was saved. The kernel keeps the rest: the shell is a
//! child of the terminal, its `cwd` is where its user actually got to, and the
//! pty's foreground process group is whatever they were running.
//!
//! ## Which terminal, and how it is told
//!
//! [`Configuration`] is the table: whether a terminal takes a subcommand first, what its
//! option for a working directory is called and whether the value hangs off it
//! or stands apart, and whether what to run follows an option or is simply the
//! words at the end. A terminal that is not in the table is left exactly as it
//! was found, because a command line this program does not understand is one it
//! cannot improve on.
//!
//! ## A program comes back through the shell that ran it
//!
//! Quitting `nvim` should leave a prompt where it was, not close the window, so
//! a fixed shell script takes the directory and program as arguments and
//! replaces itself with the interactive prompt after the program exits.
//! POSIX-style shells and Fish load their interactive configuration before
//! running the program. Other shells use the system shell for program startup.
//!
//! ## And some programs do not come back at all
//!
//! A half finished `sudo pacman -Syu` asking for a password at login is worse
//! than a terminal that comes back empty, and the same goes for anything else
//! that was part way through changing the machine. [`NEVER_RESUMED`] is that
//! list, and a `never-resume` file in this desktop's configuration replaces it
//! rather than adding to it -- so an empty file means everything comes back, and
//! someone who disagrees with the list does not have to agree with half of it.

use console_core_places::LocalPlaces;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use console_applications::terminal::{Matches, Terminal};
use console_compositor::Window;
use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::Program;
use console_core_external_programs::shell::{Replay, SystemShell, recognize, replay};
use console_core_iteration::Step;
use console_core_never::Never;
use console_operating_system_linux::processes::{CommandLine, ProcessId};

const NEVER_RESUMED: &[&str] = &[
  "dd", "doas", "fdisk", "mkfs", "pacman", "paru", "parted", "pkexec", "reboot", "rm",
  "shutdown", "su", "sudo", "yay",
];

const NEVER_RESUME_NAME: &str = "never-resume";

const SEARCH_LIMIT: u32 = 64;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Occupant {
  pub directory: Option<String>,
  pub program: Option<Vec<String>>,
  pub shell: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resumable {
  Yes,
  No,
}

impl From<bool> for Resumable {
  fn from(refused: bool) -> Self {
    match refused {
      true => Self::No,
      false => Self::Yes,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Directory {
  Known,
  NotTold,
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
    "st" | "xterm" => Configuration {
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
    "wezterm" => Configuration {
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

  let occupant = inspect(pid)?;

  restore(arguments, &occupant)
}

pub fn inspect(pid: i32) -> Result<Occupant, Never> {
  let Ok(within) = shell_within(pid, ShellSelection::First);

  let shell = match within {
    Some(shell) => shell,
    None => return Ok(Occupant::default()),
  };

  let groups = match LocalFiles::run(ProcessId::from(shell).groups()) {
    Ok(Some(groups)) => groups,
    Ok(None) => return Ok(Occupant::default()),
    Err(_unavailable_groups) => return Ok(Occupant::default()),
  };

  let foreground = match (
    groups.terminal_foreground_group,
    groups.terminal_foreground_group.cmp(&groups.group),
  ) {
    (1.., Ordering::Less | Ordering::Greater) => Some(groups.terminal_foreground_group),
    (..=0, _) | (_, Ordering::Equal) => None,
  };

  let program = match foreground {
    Some(foreground_2) => {
      let Ok(running) = running_command(foreground_2);

      running
    }
    None => None,
  };

  let Ok(under_the_shell) = directory(shell);

  let directory = match (&program, foreground) {
    (Some(_it_was_running_something), Some(foreground_3)) => {
      let Ok(where_it_got_to) = directory(foreground_3);

      match where_it_got_to {
        Some(directory) => Some(directory),
        None => under_the_shell,
      }
    }
    (Some(_), None) | (None, _) => under_the_shell,
  };

  let Ok(words) = argv_of(shell);

  let named = match words.as_ref().and_then(|words_2| words_2.first()) {
    Some(word) => {
      let Ok(path) = binary_path(word);

      Some(path.to_string())
    }
    None => None,
  };

  Ok(Occupant {
    directory,
    program,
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
  let binary = match name
    .strip_prefix('.')
    .and_then(|unwrapped| unwrapped.strip_suffix("-wrapped"))
  {
    Some(wrapped) => wrapped,
    None => name,
  };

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

fn running_command(pid: i32) -> Result<Option<Vec<String>>, Never> {
  let Ok(said) = argv_of(pid);

  let words = match said {
    Some(words) => words,
    None => return Ok(None),
  };

  let named = match words.first() {
    Some(word) => word,
    None => return Ok(None),
  };

  let Ok(binary) = binary(named);
  let Ok(resumable) = resumable(binary);

  Ok(match resumable {
    Resumable::Yes => Some(words),
    Resumable::No => None,
  })
}

fn restore(arguments: &[String], occupant: &Occupant) -> Result<Option<Vec<String>>, Never> {
  let first = match arguments.first() {
    Some(first) => first,
    None => return Ok(None),
  };

  let Ok(named) = binary(first);

  let Ok(known) = configuration(named);

  let configuration = match known {
    Some(configuration) => configuration,
    None => return Ok(None),
  };

  let mut line = vec![first.clone()];

  match configuration.subcommand {
    Some(subcommand) => line.push(subcommand.to_string()),
    None => {}
  }

  let rest = match arguments.split_first() {
    Some((_the_terminal_itself, rest)) => rest,
    None => &[],
  };

  let Ok(kept) = options(rest, &configuration);

  line.extend(kept);

  let told = match (&occupant.directory, &configuration.directory) {
    (Some(directory), Some((flag, value))) => {
      match value {
        Value::Attached => line.push(format!("{flag}={directory}")),
        Value::Separate => {
          line.push((*flag).to_string());
          line.push(directory.clone());
        }
      }

      Directory::Known
    }
    (Some(_), None) | (None, _) => Directory::NotTold,
  };

  let inside = inside(occupant, told)?;

  match &inside {
    Some(inside_2) => {
      match configuration.command {
        Command::Flag(flag) => line.push(flag.to_string()),
        Command::Trailing => {}
      }

      line.extend(inside_2.clone());
    }
    None => {}
  }

  Ok(match (told, &inside) {
    (Directory::NotTold, None) => None,
    (Directory::Known, _) | (_, Some(_)) => Some(line),
  })
}

fn inside(occupant: &Occupant, told: Directory) -> Result<Option<Vec<String>>, Never> {
  let step_in = match told {
    Directory::NotTold => occupant.directory.as_deref(),
    Directory::Known => None,
  };

  Ok(
    match (
      step_in,
      occupant.program.as_deref(),
      occupant.shell.as_deref(),
    ) {
      (directory, Some(program), Some(shell)) => {
        let Ok(call) = shell_call(shell, directory, program);
        Some(call)
      }
      (_, Some(program), None) => Some(program.to_vec()),
      (Some(directory), None, Some(shell)) => {
        let Ok(call) = shell_call(shell, Some(directory), &[]);
        Some(call)
      }
      (None, None, Some(_)) | (_, None, None) => None,
    },
  )
}

fn shell_call(
  shell: &str,
  directory: Option<&str>,
  program: &[String],
) -> Result<Vec<String>, Never> {
  let Ok(system_shell) = Program::Sh.name();
  replay(
    Replay {
      shell,
      directory,
      program,
    },
    SystemShell(system_shell),
  )
}

fn options(words: &[String], configuration: &Configuration) -> Result<Vec<String>, Never> {
  let mut kept = Vec::new();
  let mut directory_value = Value::Attached;

  for word in words {
    match directory_value {
      Value::Separate => {
        directory_value = Value::Attached;
        continue;
      }
      Value::Attached => {}
    }

    match Some(word.as_str()).cmp(&configuration.subcommand) {
      Ordering::Equal => continue,
      Ordering::Less | Ordering::Greater => {}
    }

    match configuration.directory {
      Some((flag, value)) => match word.split_once('=') {
        None => match word.as_str().cmp(flag) {
          Ordering::Equal => {
            directory_value = value;
            continue;
          }
          Ordering::Less | Ordering::Greater => {}
        },
        Some((key, _argument)) => match key.cmp(flag) {
          Ordering::Equal => continue,
          Ordering::Less | Ordering::Greater => {}
        },
      },
      None => {}
    }

    match configuration.command {
      Command::Flag(flag) => match word.as_str().cmp(flag) {
        Ordering::Equal => break,
        Ordering::Less | Ordering::Greater => kept.push(word.clone()),
      },
      Command::Trailing => match word.chars().next() {
        Some('-') => kept.push(word.clone()),
        Some(_) | None => break,
      },
    }
  }

  Ok(kept)
}

fn resumable(program: &str) -> Result<Resumable, Never> {
  let Ok(denied) = never_resumed();

  let Ok(shell) = recognize(program);
  let refused = shell.is_some() || denied.iter().any(|one| one == program);

  Ok(Resumable::from(refused))
}

fn never_resumed() -> Result<Vec<String>, Never> {
  let Ok(at) = never_resume_path();

  let said = match at {
    Some(at_2) => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at_2),
    ),
    None => {
      return Ok(
        NEVER_RESUMED
          .iter()
          .map(|name| (*name).to_string())
          .collect(),
      );
    }
  };

  Ok(match said {
    Ok(listed) => listed
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty() && !line.starts_with('#'))
      .map(str::to_string)
      .collect(),
    Err(_no_one_has_written_one) => NEVER_RESUMED
      .iter()
      .map(|name| (*name).to_string())
      .collect(),
  })
}

fn never_resume_path() -> Result<Option<PathBuf>, Never> {
  let ours = LocalPlaces::run(console_core_places::Base::Configuration.ours())?;

  Ok(ours.map(|at| at.join(crate::APPLICATION).join(NEVER_RESUME_NAME)))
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

  Ok(match path.rsplit('/').next() {
    Some(binary) => binary,
    None => path,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn arguments(words: &[&str]) -> Result<Vec<String>, Never> {
    Ok(words.iter().map(|word| (*word).to_string()).collect())
  }

  fn occupant(directory: &str, program: &[&str]) -> Result<Occupant, Never> {
    let Ok(program_words) = arguments(program);

    Ok(Occupant {
      directory: Some(directory.to_string()),
      program: match program.len() {
        0 => None,
        1.. => Some(program_words),
      },
      shell: Some("/usr/bin/zsh".to_string()),
    })
  }

  fn restore(words: &[&str], occupant: &Occupant) -> Result<Option<Vec<String>>, Never> {
    let Ok(words_2) = arguments(words);

    super::restore(&words_2, occupant)
  }

  fn comes_back_as(words: &[&str]) -> Result<Option<Vec<String>>, Never> {
    let Ok(words_2) = arguments(words);

    Ok(Some(words_2))
  }

  fn comes_back_through_shell(
    terminal: &[&str],
    directory: Option<&str>,
    program: &[&str],
  ) -> Result<Option<Vec<String>>, Never> {
    let Ok(mut expected) = arguments(terminal);
    let Ok(words) = arguments(program);
    let Ok(shell) = replay(
      Replay {
        shell: "/usr/bin/zsh",
        directory,
        program: &words,
      },
      SystemShell("sh"),
    );
    expected.extend(shell);

    Ok(Some(expected))
  }

  #[test]
  fn brings_back_the_directory_the_shell_was_in() {
    let Ok(occupant) = occupant("/home/ada/Documents/projects/website", &[]);

    assert_eq!(
      restore(&["foot", "--working-directory=/home/ada"], &occupant),
      comes_back_as(&[
        "foot",
        "--working-directory=/home/ada/Documents/projects/website"
      ])
    );
  }

  #[test]
  fn brings_back_the_program_through_the_shell_that_ran_it() {
    let Ok(occupant) = occupant("/home/ada/notes", &["nvim", "today.md"]);

    assert_eq!(
      restore(&["foot"], &occupant),
      comes_back_through_shell(
        &["foot", "--working-directory=/home/ada/notes", "-e",],
        None,
        &["nvim", "today.md"]
      )
    );
  }

  #[test]
  fn keeps_saved_words_out_of_the_script() {
    let Ok(occupant) = occupant("/home/console-test", &["nvim", "two words"]);
    let Ok(line) = restore(&["foot"], &occupant);

    assert_eq!(
      line
        .as_ref()
        .and_then(|line_2| line_2.last())
        .map(String::as_str),
      Some("two words")
    );
  }

  #[test]
  fn steps_into_the_directory_when_the_terminal_has_no_option_for_it() {
    let Ok(occupant) = occupant("/home/ada/notes", &["nvim"]);

    assert_eq!(
      restore(&["xterm"], &occupant),
      comes_back_through_shell(&["xterm", "-e",], Some("/home/ada/notes"), &["nvim"])
    );
  }

  #[test]
  fn replaces_the_options_it_sets_and_keeps_the_rest() {
    let Ok(occupant) = occupant("/home/console-test", &["nvim", "new.md"]);

    assert_eq!(
      restore(
        &[
          "foot",
          "--font=Mono:size=12",
          "--working-directory=/home/ada",
          "-e",
          "nvim",
          "old.md"
        ],
        &occupant
      ),
      comes_back_through_shell(
        &[
          "foot",
          "--font=Mono:size=12",
          "--working-directory=/home/console-test",
          "-e",
        ],
        None,
        &["nvim", "new.md"]
      )
    );
  }

  #[test]
  fn reads_a_directory_option_that_stands_apart_from_its_value() {
    let Ok(occupant) = occupant("/home/console-test", &[]);

    assert_eq!(
      restore(
        &[
          "alacritty",
          "--working-directory",
          "/home/ada",
          "--title",
          "x"
        ],
        &occupant
      ),
      comes_back_as(&[
        "alacritty",
        "--title",
        "x",
        "--working-directory",
        "/home/console-test"
      ])
    );
  }

  #[test]
  fn puts_a_subcommand_first_and_a_command_last() {
    let Ok(occupant) = occupant("/home/console-test", &["btop"]);

    assert_eq!(
      restore(&["wezterm", "start", "--cwd", "/home/ada"], &occupant),
      comes_back_through_shell(
        &["wezterm", "start", "--cwd", "/home/console-test", "--",],
        None,
        &["btop"]
      )
    );
  }

  #[test]
  fn drops_the_command_a_terminal_carries_without_an_option() {
    let Ok(occupant) = occupant("/home/console-test", &["nvim", "new.md"]);

    assert_eq!(
      restore(
        &["kitty", "--directory", "/home/ada", "nvim", "old.md"],
        &occupant
      ),
      comes_back_through_shell(
        &["kitty", "--directory", "/home/console-test",],
        None,
        &["nvim", "new.md"]
      )
    );
  }

  #[test]
  fn leaves_alone_a_window_that_is_not_a_terminal_it_knows() {
    let Ok(occupant) = occupant("/home/ada", &["nvim"]);

    assert_eq!(restore(&["librewolf"], &occupant), Ok(None));
  }

  #[test]
  fn leaves_alone_a_terminal_whose_tree_said_nothing() {
    assert_eq!(restore(&["foot"], &Occupant::default()), Ok(None));
  }

  #[test]
  fn refuses_to_start_a_shell_or_a_half_finished_upgrade_again() {
    assert_eq!(resumable("nvim"), Ok(Resumable::Yes));
    assert_eq!(resumable("claude"), Ok(Resumable::Yes));
    assert_eq!(resumable("zsh"), Ok(Resumable::No));
    assert_eq!(resumable("sudo"), Ok(Resumable::No));
    assert_eq!(resumable("pacman"), Ok(Resumable::No));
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
