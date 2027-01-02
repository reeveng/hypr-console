//! Public window and panel destinations. Links use stable route names. Only the local
//! invocation converts a settings route into the title its panel expects.

use crate::running::{open_application, words_of};
use crate::settings::SettingsTab;
use console_core_never::Never;
use console_device_internal_programs::InternalProgram;
pub use console_program_contract::applications::links::{InvalidLink, Link, Route};
use console_program_contract::{Command, Executable};

#[derive(Clone, Copy, Debug, Eq, PartialEq, console_core_words::Words)]
#[schema(word)]
enum Application {
  #[words(word = "notes")]
  Notes,
  #[words(word = "files")]
  Files,
  #[words(word = "books")]
  Books,
  #[words(word = "downloads")]
  Downloads,
  #[words(word = "music")]
  Music,
  #[words(word = "notifications")]
  Notifications,
  #[words(word = "calendar")]
  Calendar,
  #[words(word = "settings")]
  Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
  Notes,
  Files,
  Books,
  Downloads,
  MusicLibrary,
  Music,
  Notifications,
  Calendar,
  Settings(SettingsTab),
}

impl Destination {
  pub fn link(self) -> Result<Link, InvalidLink> {
    let (application, route) = match self {
      Self::Notes => (Application::Notes, "open"),
      Self::Files => (Application::Files, "open"),
      Self::Books => (Application::Books, "open"),
      Self::Downloads => (Application::Downloads, "open"),
      Self::MusicLibrary => (Application::Music, "library"),
      Self::Music => (Application::Music, "open"),
      Self::Notifications => (Application::Notifications, "open"),
      Self::Calendar => (Application::Calendar, "open"),
      Self::Settings(tab) => {
        let Ok(route) = tab.word();

        (Application::Settings, route)
      }
    };
    let Ok(name) = application.word();

    Link::new(name, Route(route))
  }

  pub fn parse(text: &str) -> Result<Self, InvalidLink> {
    let link = Link::parse(text)?;

    Self::resolve(&link)
  }

  pub fn resolve(link: &Link) -> Result<Self, InvalidLink> {
    let Ok(name) = link.application();
    let Ok(route) = link.route();
    let Ok(known) = Application::from_word(name);
    let application = known.ok_or(InvalidLink)?;

    match (application, route) {
      (Application::Notes, "open") => Ok(Self::Notes),
      (Application::Files, "open") => Ok(Self::Files),
      (Application::Books, "open") => Ok(Self::Books),
      (Application::Downloads, "open") => Ok(Self::Downloads),
      (Application::Music, "library") => Ok(Self::MusicLibrary),
      (Application::Music, "open") => Ok(Self::Music),
      (Application::Notifications, "open") => Ok(Self::Notifications),
      (Application::Calendar, "open") => Ok(Self::Calendar),
      (Application::Settings, _) => {
        let Ok(tab) = SettingsTab::from_word(route);

        tab.map(Self::Settings).ok_or(InvalidLink)
      }
      (
        Application::Notes
        | Application::Files
        | Application::Books
        | Application::Downloads
        | Application::Music
        | Application::Notifications
        | Application::Calendar,
        _,
      ) => Err(InvalidLink),
    }
  }

  pub fn invocation(self) -> Result<(InternalProgram, Vec<String>), Never> {
    Ok(match self {
      Self::Notes => (InternalProgram::Notes, Vec::new()),
      Self::Files => (InternalProgram::Files, Vec::new()),
      Self::Books => (InternalProgram::Books, Vec::new()),
      Self::Downloads => (InternalProgram::Downloads, Vec::new()),
      Self::MusicLibrary => (InternalProgram::Music, Vec::new()),
      Self::Music => (InternalProgram::MusicPanel, Vec::new()),
      Self::Notifications => (InternalProgram::NotificationsPanel, Vec::new()),
      Self::Calendar => (InternalProgram::CalendarPanel, Vec::new()),
      Self::Settings(tab) => {
        let Ok(title) = tab.title();

        (InternalProgram::SettingsPanel, vec![title])
      }
    })
  }

  pub fn command(self) -> Result<Command, Never> {
    let Ok((program, arguments)) = self.invocation();

    Ok(Command {
      program: Executable::Internal(program),
      arguments,
    })
  }
}

#[doc = "Resolve a public link to its internal command."]
pub fn command(link: &Link) -> Result<Command, InvalidLink> {
  let destination = Destination::resolve(link)?;
  let Ok(command) = destination.command();

  Ok(command)
}

#[doc = "Submit a known link through the desktop launcher. Success does not confirm visibility."]
pub fn open(link: &Link) -> Result<(), InvalidLink> {
  let request = command(link)?;
  let Ok(arguments) = words_of(&request);
  let Ok(()) = open_application(&arguments);

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::handoff::{Placement, placement_for};

  #[test]
  fn window_links_use_regular_applications_without_panel_arguments() -> Result<(), InvalidLink> {
    for (destination, text, program) in [
      (
        Destination::Notes,
        "console://notes/open",
        InternalProgram::Notes,
      ),
      (
        Destination::Files,
        "console://files/open",
        InternalProgram::Files,
      ),
      (
        Destination::Books,
        "console://books/open",
        InternalProgram::Books,
      ),
      (
        Destination::Downloads,
        "console://downloads/open",
        InternalProgram::Downloads,
      ),
      (
        Destination::MusicLibrary,
        "console://music/library",
        InternalProgram::Music,
      ),
    ] {
      let link = destination.link()?;
      let resolved = Destination::parse(text)?;
      let actual = command(&link)?;
      let Ok(expected) = Command::internal(program, &[]);

      assert_eq!(link.to_string(), text);
      assert_eq!(resolved, destination);
      assert_eq!(actual, expected);
      assert_eq!(placement_for(program, &actual.arguments), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn open_links_keep_the_panel_and_its_placement() -> Result<(), InvalidLink> {
    for (destination, text, program, placement) in [
      (
        Destination::Music,
        "console://music/open",
        InternalProgram::MusicPanel,
        Placement::Resident,
      ),
      (
        Destination::Calendar,
        "console://calendar/open",
        InternalProgram::CalendarPanel,
        Placement::Resident,
      ),
      (
        Destination::Notifications,
        "console://notifications/open",
        InternalProgram::NotificationsPanel,
        Placement::OwnProcess,
      ),
    ] {
      let link = destination.link()?;
      let resolved = Destination::parse(text)?;
      let actual = command(&link)?;
      let Ok(expected) = Command::internal(program, &[]);

      assert_eq!(link.to_string(), text);
      assert_eq!(resolved, destination);
      assert_eq!(actual, expected);
      assert_eq!(
        placement_for(program, &actual.arguments),
        Ok(Some(placement))
      );
    }

    Ok(())
  }

  #[test]
  fn settings_routes_use_stable_words_and_open_the_named_tab() -> Result<(), InvalidLink> {
    for tab in SettingsTab::EVERY {
      let destination = Destination::Settings(tab);
      let link = destination.link()?;
      let Ok(word) = tab.word();
      let Ok(title) = tab.title();
      let resolved = Destination::parse(&link.to_string())?;
      let actual = command(&link)?;
      let Ok(expected) = Command::internal(InternalProgram::SettingsPanel, &[&title]);

      assert_eq!(link.to_string(), format!("console://settings/{word}"));
      assert_eq!(resolved, destination);
      assert_eq!(actual, expected);
      assert_eq!(
        placement_for(InternalProgram::SettingsPanel, &actual.arguments),
        Ok(Some(Placement::OwnProcess))
      );
    }

    assert_eq!(
      Destination::parse("console://settings/power"),
      Ok(Destination::Settings(SettingsTab::Battery))
    );
    assert_eq!(
      Destination::parse("console://settings/sound"),
      Ok(Destination::Settings(SettingsTab::Sound))
    );

    Ok(())
  }

  #[test]
  fn only_known_routes_produce_commands() -> Result<(), InvalidLink> {
    for text in [
      "console://unknown/open",
      "console://notes/open/42",
      "console://files/delete",
      "console://books/library",
      "console://downloads/clear",
      "console://music/unknown",
      "console://calendar/delete",
      "console://settings/unknown",
      "console://settings/sound/extra",
      "console://launcher/open",
    ] {
      let link = Link::parse(text)?;

      assert_eq!(command(&link), Err(InvalidLink));
      assert_eq!(open(&link), Err(InvalidLink));
    }

    for text in [
      "console://settings/--help",
      "console://music/open/",
      "file:///etc",
    ] {
      assert_eq!(Destination::parse(text), Err(InvalidLink));
    }

    Ok(())
  }
}
