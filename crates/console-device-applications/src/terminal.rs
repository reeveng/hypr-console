//! Choose an explicitly preferred XDG terminal and prepare its launch command.

use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Program, provide};
use console_core_initialization_files::{Key, Under, field};
use console_core_never::Never;

use crate::entry::{self, DesktopEntry};
use crate::{launch, words};

const PREFERENCES: &str = "xdg-terminals.list";
const DESKTOP_ENTRY: Under<'_> = Under("Desktop Entry");
const DIRECTORY: Key<'_> = Key("X-TerminalArgDir");
const ALACRITTY_DIRECTORY: &str = "--working-directory";

struct ApplicationId<'a>(&'a str);

struct PreferenceName(String);

impl PreferenceName {
  fn for_desktop(desktop: &str) -> Result<Option<Self>, Never> {
    let valid = desktop.as_bytes().first().is_some_and(|_| {
      desktop
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.'))
    });

    Ok(valid.then(|| Self(format!("{}-{PREFERENCES}", desktop.to_ascii_lowercase()))))
  }
}

impl AsRef<Path> for PreferenceName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub struct Terminal {
  executable: PathBuf,
  arguments: Vec<String>,
  directory_flag: Option<String>,
  application_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matches {
  Yes,
  No,
}

impl From<bool> for Matches {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Terminal {
  pub fn preferred() -> Result<Self, Never> {
    let Ok(configuration) = LocalPlaces::run(console_device_locations::configuration());
    let Ok(shared) = LocalPlaces::run(console_device_locations::shared_data());
    let Ok(user) = LocalPlaces::run(console_device_locations::Base::Share.user());
    let data: Vec<_> = user.into_iter().chain(shared.iter().cloned()).collect();
    let Ok(applications) = console_device_locations::applications_under(&data);
    let Ok(desktop) = LocalPlaces::run(console_device_locations::current_desktop());
    let Ok(preference_names) = preference_names(desktop.as_deref());
    let directories = configuration
      .into_iter()
      .chain(shared.into_iter().map(|at| at.join("xdg-terminal-exec")));
    let Ok(terminal) = preferred_in(directories, &preference_names, &applications);

    match terminal {
      Some(selected) => Ok(selected),
      None => Self::alacritty(),
    }
  }

  fn alacritty() -> Result<Self, Never> {
    let Ok(program) = Program::Alacritty.name();

    Ok(Self {
      executable: PathBuf::from(program),
      arguments: Vec::new(),
      directory_flag: Some(ALACRITTY_DIRECTORY.to_owned()),
      application_id: None,
    })
  }

  pub fn command(&self, directory: Option<&Path>) -> Result<Command, Never> {
    let Ok(mut command) = console_device_external_programs::command_for(&self.executable);
    command.args(&self.arguments);

    match directory {
      Some(at) => {
        let Ok(()) = self.command_current_dir(&mut command, at);
      }
      None => {}
    }

    Ok(command)
  }

  fn command_current_dir(&self, command: &mut Command, at: &Path) -> Result<(), Never> {
    command.current_dir(at);

    match self.directory_flag.as_deref() {
      Some(flag) => match flag.as_bytes().last() {
        Some(b'=') => {
          let mut argument = OsString::from(flag);
          argument.push(at);
          command.arg(argument);
        }
        Some(_) | None => {
          command.arg(flag).arg(at);
        }
      },
      None => {}
    }

    Ok(())
  }

  pub fn matches(&self, executable: &Path, class: &str) -> Result<Matches, Never> {
    let same = match Matches::from(executable.file_name() == self.executable.file_name()) {
      Matches::Yes => true,
      Matches::No => self
        .application_id
        .as_ref()
        .is_some_and(|id| id.eq_ignore_ascii_case(class)),
    };

    Ok(Matches::from(same))
  }
}

fn preference_names(desktop: Option<&str>) -> Result<Vec<PreferenceName>, Never> {
  Ok(
    desktop
      .into_iter()
      .flat_map(|names| names.split(':'))
      .flat_map(|name| {
        let Ok(preference) = PreferenceName::for_desktop(name);

        preference
      })
      .chain(std::iter::once(PreferenceName(PREFERENCES.to_owned())))
      .collect(),
  )
}

fn preferred_in(
  directories: impl IntoIterator<Item = PathBuf>,
  preference_names: &[PreferenceName],
  applications: &[PathBuf],
) -> Result<Option<Terminal>, Never> {
  let paths = directories
    .into_iter()
    .flat_map(|at| preference_names.iter().map(move |name| at.join(name)));

  Ok(
    paths
      .flat_map(|at| {
        let Ok(said) = read(&at);

        said
      })
      .find_map(|list| {
        list.lines().find_map(|line| {
          let Ok(terminal) = configured(line.trim(), applications);

          terminal
        })
      }),
  )
}

fn read(path: &Path) -> Result<Option<String>, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(path),
    ) {
      Ok(said) => Some(said),
      Err(fault) => {
        match PreferenceRead::from(fault.kind() == ErrorKind::NotFound) {
          PreferenceRead::Absent => {}
          PreferenceRead::Failed => {
            console_core_logging::debug!("reading {}: {fault}", path.display())
          }
        }

        None
      }
    },
  )
}

enum PreferenceRead {
  Absent,
  Failed,
}

impl From<bool> for PreferenceRead {
  fn from(missing: bool) -> Self {
    match missing {
      true => Self::Absent,
      false => Self::Failed,
    }
  }
}

fn configured(preference: &str, roots: &[PathBuf]) -> Result<Option<Terminal>, Never> {
  let Ok((desktop, action)) = configured_desktop(preference);
  let id = match desktop
    .strip_suffix(".desktop")
    .reject(|id| id.is_empty())
    .reject(|id| id.starts_with(['#', '+', '-']))
    .reject(|id| id.contains('/'))
  {
    Some(id) => ApplicationId(id),
    None => return Ok(None),
  };
  configured_with_desktop(roots, desktop, action, id)
}

fn configured_desktop(preference: &str) -> Result<(&str, Option<&str>), Never> {
  Ok(match preference.split_once(':') {
    Some((id, action)) => (id, Some(action)),
    None => (preference, None),
  })
}

fn configured_with_desktop(
  roots: &[PathBuf],
  desktop: &str,
  action: Option<&str>,
  id: ApplicationId<'_>,
) -> Result<Option<Terminal>, Never> {
  let at = match roots.iter().find_map(|root| {
    let Ok(at) = find(root, desktop);

    at
  }) {
    Some(at) => at,
    None => return Ok(None),
  };
  let Ok(contents) = read(&at);
  let said = match contents {
    Some(said) => said,
    None => return Ok(None),
  };

  from_entry(&said, id, action)
}

fn find(root: &PathBuf, desktop: &str) -> Result<Option<PathBuf>, Never> {
  let Ok(direct) = console_operating_system_atomic_writes::LocalFiles::run(launch::find_desktop_file(
    desktop,
    std::slice::from_ref(root),
  ));

  match (direct, desktop.contains('-').then_some(())) {
    (Some(at), _) => Ok(Some(at)),
    (None, None) => Ok(None),
    (None, Some(())) => {
      let Ok(entries) = crate::LocalDesktopFiles::run(entry::under(root));

      Ok(entries.into_iter().find_map(|at| {
        let relative = match at.strip_prefix(root) {
          Ok(relative) => relative,
          Err(_entry_outside_root) => return None,
        };
        let matches = relative
          .to_str()
          .is_some_and(|name| name.replace('/', "-") == desktop);

        matches.then_some(at)
      }))
    }
  }
}

enum TerminalEntry {
  Usable,
  Skipped,
}

impl From<bool> for TerminalEntry {
  fn from(usable: bool) -> Self {
    match usable {
      true => Self::Usable,
      false => Self::Skipped,
    }
  }
}

fn from_entry(
  said: &str,
  id: ApplicationId<'_>,
  action: Option<&str>,
) -> Result<Option<Terminal>, Never> {
  let Ok(entry) = DesktopEntry::read(said);
  let usable = match (entry.kind, entry.hidden) {
    (Some("Application"), Some("true")) => false,
    (Some("Application"), _) => entry.categories.is_some_and(|categories| {
      categories
        .split(';')
        .any(|category| category == "TerminalEmulator")
    }),
    _ => false,
  };

  match TerminalEntry::from(usable) {
    TerminalEntry::Usable => {}
    TerminalEntry::Skipped => return Ok(None),
  }

  from_command_for(said, &id, action, entry)
}

fn from_command_for(
  said: &str,
  id: &ApplicationId<'_>,
  action: Option<&str>,
  entry: DesktopEntry<'_>,
) -> Result<Option<Terminal>, Never> {
  let command = match action {
    Some(action_id) => {
      let Ok(actions) = field(said, DESKTOP_ENTRY, Key("Actions"));

      let action_name = match actions
        .into_iter()
        .flat_map(|ids| ids.split(';'))
        .find(|name| *name == action_id)
      {
        Some(name) => name,
        None => return Ok(None),
      };

      let group = format!("Desktop Action {action_name}");
      let Ok(exec) = field(said, Under(&group), Key("Exec"));

      exec
    }
    None => entry.command,
  };
  let Ok(directory_flag) = field(said, DESKTOP_ENTRY, DIRECTORY);
  let Ok(standard_flag) = field(said, DESKTOP_ENTRY, Key("TerminalArgDir"));

  command_for(
    id.0,
    command,
    entry.try_exec,
    directory_flag.or(standard_flag),
  )
}

fn working_directory_flag<'a>(
  program: &str,
  flag: Option<&'a str>,
) -> Result<Option<&'a str>, Never> {
  let Ok(alacritty) = Program::Alacritty.name();

  Ok(match flag.reject(|value| value.is_empty()) {
    Some(explicit) => Some(explicit),
    None => {
      (Path::new(program).file_name() == Some(alacritty.as_ref())).then_some(ALACRITTY_DIRECTORY)
    }
  })
}

fn command_for(
  id: &str,
  command: Option<&str>,
  try_exec: Option<&str>,
  directory_flag: Option<&str>,
) -> Result<Option<Terminal>, Never> {
  Ok(command.and_then(|exec| {
    let Ok(stripped) = words::without_field_codes(exec);
    let Ok(parsed) = words::split(&stripped);
    let (program, arguments) = parsed.as_deref().and_then(<[String]>::split_first)?;
    let Ok(directory) = working_directory_flag(program, directory_flag);

    match try_exec
      .map(|required| LocalPrograms::run(provide(required)))
      .transpose()
    {
      Ok(_) => {}
      Err(fault) => {
        console_core_logging::debug!("terminal {id}: {fault}");
        return None;
      }
    }

    match LocalPrograms::run(provide(program)) {
      Ok(executable) => Some(Terminal {
        executable,
        arguments: arguments.to_vec(),
        directory_flag: directory.map(str::to_owned),
        application_id: Some(id.to_owned()),
      }),
      Err(fault) => {
        console_core_logging::debug!("terminal {id}: {fault}");
        None
      }
    }
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_preferred_desktop_action_keeps_its_arguments_and_directory() -> Result<(), String> {
    let entry = "[Desktop Entry]
Type=Application
Categories=System;TerminalEmulator;
Exec=/bin/sh --ordinary
Actions=New;
X-TerminalArgDir=--directory=
[Desktop Action New]
Exec=/bin/sh --new-window %U
";
    let Ok(terminal) = from_entry(entry, ApplicationId("org.example.Terminal"), Some("New"));
    let selected = terminal.ok_or("the configured terminal was unavailable")?;
    let directory = Path::new("/home/ada/project files");
    let Ok(command) = selected.command(Some(directory));

    assert_eq!(command.get_current_dir(), Some(directory));
    assert_eq!(
      command.get_args().collect::<Vec<_>>(),
      ["--new-window", "--directory=/home/ada/project files"],
    );
    assert_eq!(
      selected.matches(Path::new("terminal-server"), "org.example.Terminal"),
      Ok(Matches::Yes),
    );
    Ok(())
  }

  #[test]
  fn an_entry_without_a_directory_flag_inherits_the_working_directory() -> Result<(), String> {
    let entry = "[Desktop Entry]
Type=Application
Categories=TerminalEmulator;
Exec=/bin/sh
";
    let Ok(terminal) = from_entry(entry, ApplicationId("org.example.Terminal"), None);
    let selected = terminal.ok_or("the configured terminal was unavailable")?;
    let directory = Path::new("/home/ada/project files");
    let Ok(command) = selected.command(Some(directory));
    let Ok(usual) = selected.command(None);

    assert_eq!(command.get_current_dir(), Some(directory));
    assert_eq!(command.get_args().next(), None);
    assert_eq!(usual.get_current_dir(), None);
    Ok(())
  }
}
