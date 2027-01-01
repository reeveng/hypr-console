//! The command that would start a window's program again.
//!
//! Four questions in order, and the first that names something this machine can
//! run wins: what the process was started with, what its executable is called,
//! what the window called itself when it opened, and what it titled itself. The
//! first is the only one that carries arguments, and it is the only one that is
//! ever right about a program started with any; the others are there because a
//! process can be gone, or wrapped, or have rewritten its own command line into
//! something no shell would take back.
//!
//! A browser can be starting or have failed to publish a checkpoint. Only
//! its own session report has checked which addresses can be saved.
//!
//! ## Nothing is asked of `which`
//!
//! The fork this came from ran `which` once per candidate per window, which is a
//! process spawned to read a variable this program already has. `PATH` is a list
//! of directories and the question is whether one of them holds a file someone
//! can run, so that is what is asked. It also keeps a name out of
//! [`console_device_external_programs::Program`] that would not have belonged
//! there: that list is the programs *this desktop* runs and did not write, and
//! the names here come from other people's windows.
//!
//! ## A command line keeps its words
//!
//! `foot --title=Two Words` is two arguments, and flattening it into a string
//! first hands the shell that reopens the window three. So the vector stays a
//! vector until the last moment, and each word is quoted on its own. The other
//! way round, an Electron program rewrites its own command line as a single
//! argument with the spaces still in it, and quoting that whole names a program
//! that does not exist -- so a lone argument carrying spaces is read back as the
//! words it used to be.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_locations::session::LocalSessions;
use console_operating_system::processes::{CommandLine, ProcessId};
use std::borrow::Cow;
use std::collections::HashMap;

use console_compositor::Window;

use crate::ProcessFailure;
use crate::Unresumed;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Effect, Installed, Programs, installed};
use console_core_never::Never;

pub fn on_path(command: &str) -> Result<Installed, Never> {
  on_path_with(command, &mut LocalPrograms)
}

fn on_path_with(command: &str, programs: &mut impl Programs) -> Result<Installed, Never> {
  match command.split_whitespace().next() {
    Some(binary) => installed(binary.trim_matches('\'')).run(programs),
    None => Ok(Installed::No),
  }
}

pub use console_device_external_programs::shell::quote_word;

fn renamed_command(command: &str) -> Result<Option<(&'static str, &str)>, Never> {
  let (binary, arguments) = match command
    .find(char::is_whitespace)
    .and_then(|end| command.split_at_checked(end))
  {
    Some(parts) => parts,
    None => (command, ""),
  };
  let executable = binary.trim_matches('\'');
  let name = match executable.strip_prefix("/usr/local/bin/") {
    Some(named) => named,
    None => executable,
  };
  let Ok(renamed) = console_device_locations::session::renamed(name);

  Ok(renamed.map(|program| (program, arguments)))
}

fn terminal_command(command: &str) -> Result<Option<Vec<String>>, Never> {
  let Ok(words) = console_device_applications::words::split(command);
  let parsed_words = match words {
    Some(parsed) => parsed,
    None => {
      let first = command
        .split_whitespace()
        .next()
        .into_iter()
        .map(|word| word.trim_matches(['\'', '"']).to_owned());
      first.collect()
    }
  };
  crate::terminal::restore(&parsed_words, &crate::terminal::Occupant::default())
}

pub(crate) fn launch_command<'command>(
  command: &'command str,
  programs: &mut impl Programs,
) -> Result<Cow<'command, str>, Never> {
  let Ok(terminal) = terminal_command(command);

  match terminal {
    Some(prompt) => {
      let Ok(safe) = command_from_argv(&prompt);
      return Ok(Cow::Owned(safe));
    }
    None => {}
  }

  launch_renamed(command, programs)
}

fn launch_renamed<'command>(
  command: &'command str,
  programs: &mut impl Programs,
) -> Result<Cow<'command, str>, Never> {
  let Ok(renamed) = renamed_command(command);

  Ok(match renamed {
    Some((name, arguments)) => match on_path_with(name, programs) {
      Ok(Installed::Yes) => Cow::Owned(format!("{name}{arguments}")),
      Ok(Installed::No) => Cow::Borrowed(command),
    },
    None => Cow::Borrowed(command),
  })
}

fn separate_words(arguments: &[String]) -> Result<Vec<String>, Never> {
  Ok(match arguments {
    [only] => match only.split_whitespace().nth(1) {
      Some(_second_word) => only.split_whitespace().map(str::to_string).collect(),
      None => arguments.to_vec(),
    },
    every => every.to_vec(),
  })
}

fn command_from_argv(arguments: &[String]) -> Result<String, Never> {
  let Ok(words) = separate_words(arguments);

  let (first, rest) = match words.split_first() {
    Some(split) => split,
    None => return Ok(String::new()),
  };

  let binary = match first.rsplit('/').next() {
    Some(binary) => binary.to_string(),
    None => first.to_string(),
  };

  Ok(
    std::iter::once(binary)
      .chain(rest.iter().cloned())
      .map(|word| {
        let Ok(quoted) = quote_word(&word);

        quoted
      })
      .collect::<Vec<String>>()
      .join(" "),
  )
}

fn unreported(arguments: Vec<String>) -> Result<Vec<String>, Never> {
  let executable = match arguments.first().and_then(|first| first.rsplit('/').next()) {
    Some(name) => name,
    None => return Ok(arguments),
  };
  let Ok(application) = console_device_locations::session::application(executable);

  match application {
    Some("console-browser-window") => {
      let private = arguments
        .iter()
        .skip(1)
        .take_while(|word| *word != "--")
        .find(|word| *word == "--private");
      Ok(
        std::iter::once(executable.to_owned())
          .chain(private.cloned())
          .collect(),
      )
    }
    Some(_) | None => Ok(arguments),
  }
}

fn reported(arguments: &[String], pid: i32) -> Result<Option<Vec<String>>, Never> {
  let executable = match arguments.first().and_then(|first| first.rsplit('/').next()) {
    Some(executable) => executable,
    None => return Ok(None),
  };
  let Ok(known) = console_device_locations::session::application(executable);

  match (known, u32::try_from(pid)) {
    (Some(application), Ok(process)) => {
      let Ok(saved) = LocalSessions::run(console_device_locations::session::arguments(
        process,
        application,
      ));

      Ok(saved.map(|rest| std::iter::once(executable.to_owned()).chain(rest).collect()))
    }
    (None, _) => Ok(None),
    (Some(_), Err(_outside_integer_range)) => Ok(None),
  }
}

fn from_its_command_line(window: &Window) -> Result<String, Unresumed> {
  let source = format!("process {} command line", window.pid);
  let said = LocalFiles::run(ProcessId::from(window.pid).command_line())
    .map_err(|fault| Unresumed::Process(ProcessFailure::Unsaid(source.clone(), fault)))?;
  let arguments = match said {
    CommandLine::Arguments(words) => words,
    CommandLine::Empty => return Err(Unresumed::Process(ProcessFailure::SaidNothing(source))),
  };

  let Ok(pid) = console_core_number_conversion::fitted::<i64, i32>(window.pid);
  let Ok(restored) = crate::terminal::restore_command(&arguments, pid);
  let arguments_2 = match restored.or_else(|| {
    let Ok(report) = reported(&arguments, pid);
    report
  }) {
    Some(restored_2) => restored_2,
    None => {
      let Ok(fallback) = unreported(arguments);
      fallback
    }
  };

  let Ok(command) = command_from_argv(&arguments_2);

  Ok(command)
}

fn from_its_executable(window: &Window) -> Result<String, Unresumed> {
  let at = format!("process {} executable", window.pid);
  let target = LocalFiles::run(ProcessId::from(window.pid).executable())
    .map_err(|fault| Unresumed::Process(ProcessFailure::Unsaid(at.clone(), fault)))?;

  match target.file_name() {
    Some(named) => match named.to_str() {
      Some(text) => Ok(text.to_string()),
      None => Err(Unresumed::Process(ProcessFailure::Unsaid(
        at,
        std::io::Error::new(
          std::io::ErrorKind::InvalidData,
          "the executable name is not UTF-8",
        ),
      ))),
    },
    None => Err(Unresumed::Process(ProcessFailure::Untitled(at))),
  }
}

fn from_what_it_called_itself(window: &Window) -> Result<String, Unresumed> {
  Ok(window.first_class.to_lowercase())
}

fn from_what_it_titled_itself(window: &Window) -> Result<String, Unresumed> {
  Ok(window.first_title.to_lowercase())
}

type Describe = fn(&Window) -> Result<String, Unresumed>;

const ASKING: [Describe; 4] = [
  from_its_command_line,
  from_its_executable,
  from_what_it_called_itself,
  from_what_it_titled_itself,
];

pub fn from_desktop_files() -> Result<HashMap<String, String>, Never> {
  let found =
    console_device_applications::found::LocalDiscovery::run(console_device_applications::found::quickly())?;

  Ok(
    found
      .applications
      .into_iter()
      .map(|(name, application)| (name, application.command))
      .collect(),
  )
}

fn installed_command(
  command: String,
  known: &HashMap<String, String>,
) -> Result<Option<String>, Never> {
  let Ok(available) = on_path(&command);

  Ok(match available {
    Installed::Yes => Some(command),
    Installed::No => known.get(&command).cloned(),
  })
}

pub fn what_starts_it(
  window: &Window,
  known: &HashMap<String, String>,
) -> Result<String, Unresumed> {
  for asking in ASKING {
    let command = match asking(window) {
      Ok(command) => command,
      Err(_that_one_could_not_say) => continue,
    };

    let Ok(installed) = installed_command(command, known);

    match installed {
      Some(said) => return Ok(said),
      None => {}
    }
  }

  from_its_command_line(window)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unreported_browser_keeps_no_launch_address() {
    for (binary, flag) in [
      ("/usr/bin/console-application-browser", "--private"),
      ("console-browser-window", "--resume-window"),
    ] {
      let input = vec![
        binary.to_owned(),
        flag.to_owned(),
        "https://local/?token=secret".to_owned(),
      ];
      let Ok(words) = unreported(input);
      let Ok(command) = command_from_argv(&words);
      let expected = match flag {
        "--private" => "console-application-browser --private",
        _ => "console-browser-window",
      };
      assert_eq!(command, expected);
    }

    let other = vec!["/usr/bin/editor".to_owned(), "file.txt".to_owned()];
    assert_eq!(unreported(other.clone()), Ok(other));
  }

  fn command(words: &[&str]) -> Result<String, Never> {
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();

    command_from_argv(&arguments)
  }

  #[test]
  fn older_terminal_records_cannot_run_saved_programs_again() {
    for (saved, expected) in [
      (
        "alacritty --working-directory '/some folder' -e sh -c 'run job'",
        "alacritty --working-directory '/some folder'",
      ),
      ("kitty --directory /code deploy", "kitty --directory /code"),
      ("foot -e bash -i -c 'old script' bash '' rm file", "foot"),
      ("foot -e deploy && echo 'unfinished", "foot"),
      (
        "/nix/store/.kitty-wrapped --directory /code deploy",
        ".kitty-wrapped --directory /code",
      ),
      ("firefox --new-window", "firefox --new-window"),
    ] {
      let Ok(reopened) = launch_command(saved, &mut LocalPrograms);
      assert_eq!(reopened, expected);
    }
  }

  #[test]
  fn a_saved_application_command_keeps_its_arguments_when_renamed() {
    assert_eq!(
      renamed_command("books --resume 'My Book.pdf'"),
      Ok(Some((
        "console-application-books",
        " --resume 'My Book.pdf'"
      )))
    );
    assert_eq!(
      renamed_command("/usr/local/bin/viewer '/home/reader/Some Photo.png'"),
      Ok(Some((
        "console-application-media-viewer",
        " '/home/reader/Some Photo.png'"
      )))
    );
    assert_eq!(
      renamed_command("calculator"),
      Ok(Some(("console-application-calculator", "")))
    );
    assert_eq!(renamed_command("/opt/viewer photo.png"), Ok(None));
    assert_eq!(renamed_command("books-catalog"), Ok(None));
  }

  #[test]
  fn a_program_comes_back_by_its_name_rather_than_by_where_it_was_installed() {
    assert_eq!(command(&["/usr/bin/firefox"]), Ok("firefox".to_string()));
    assert_eq!(command(&["code"]), Ok("code".to_string()));
    assert_eq!(
      command(&["/usr/bin/firefox", "--new-window"]),
      Ok("firefox --new-window".to_string())
    );
    assert_eq!(
      command(&["/nix/store/.firefox-wrapped"]),
      Ok(".firefox-wrapped".to_string())
    );
  }

  #[test]
  fn keeps_an_argument_that_carries_a_space() {
    assert_eq!(
      command(&["/usr/bin/foot", "--title=Two Words"]),
      Ok("foot '--title=Two Words'".to_string())
    );
    assert_eq!(
      command(&["foot", "-e", "sh", "-c", "sleep 900"]),
      Ok("foot -e sh -c 'sleep 900'".to_string())
    );
  }

  #[test]
  fn reads_back_the_words_of_a_command_line_a_program_flattened() {
    assert_eq!(
      command(&["/usr/lib/signal-desktop/signal-desktop --"]),
      Ok("signal-desktop --".to_string())
    );
  }

  #[test]
  fn quotes_a_word_that_would_otherwise_be_shell_syntax() {
    assert_eq!(quote_word("plain"), Ok("plain".to_string()));
    assert_eq!(
      quote_word("--working-directory=/home/ada"),
      Ok("--working-directory=/home/ada".to_string())
    );
    assert_eq!(quote_word("a b"), Ok("'a b'".to_string()));
    assert_eq!(quote_word("$HOME"), Ok("'$HOME'".to_string()));
    assert_eq!(quote_word("it's"), Ok(r"'it'\''s'".to_string()));
    assert_eq!(quote_word(""), Ok("''".to_string()));
  }

  #[test]
  fn a_command_line_with_nothing_in_it_names_nothing() {
    assert_eq!(command_from_argv(&[]), Ok(String::new()));
  }

  #[test]
  fn a_program_this_machine_has_is_told_apart_from_one_it_does_not() {
    assert_eq!(on_path("sh"), Ok(Installed::Yes));
    assert_eq!(
      on_path("definitely_not_a_real_command_123456"),
      Ok(Installed::No)
    );
    assert_eq!(on_path(""), Ok(Installed::No));
  }

  #[test]
  fn the_first_word_is_what_is_looked_for_rather_than_the_whole_line() {
    assert_eq!(on_path("sh -c 'echo hello'"), Ok(Installed::Yes));
  }
}
