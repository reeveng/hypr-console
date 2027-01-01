//! Saving gates the whole operation. Once saved, each consumer gets its own
//! attempt. The panel owns the two tasks and reports their eventual answers.

use crate::{Borders, FollowUp, Themes};
use console_core_color::palette::ThemeSettings;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_notifications_client::Application;
use console_panel_user_interface::page::Showing;
use console_program_contract::{Answer, ExitStatus, Notification};
use std::io;

pub(crate) const SETTINGS: Application = Application("Settings");

#[derive(Debug, PartialEq, Eq)]
enum Palette {
  Applied,
  Incomplete,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Saved {
  palette: Palette,
  borders: Borders,
}

impl Borders {
  pub fn warning(self) -> Result<Option<&'static str>, Never> {
    Ok(match self {
      Self::Applied => None,
      Self::Unavailable => Some("Could not load the window border colors."),
      Self::Deferred => Some("Window borders will update when Console reloads."),
    })
  }
}

impl Saved {
  pub(crate) fn report(&self, showing: &dyn Showing, note: &str) -> Result<(), Never> {
    let Ok(body) = self.borders.warning();
    let summary = match (&self.palette, body) {
      (Palette::Incomplete, Some(_) | None) => {
        "Theme saved, but some application colors could not be updated"
      }
      (Palette::Applied, Some(_)) => "Theme saved",
      (Palette::Applied, None) => note,
    };
    showing.notify(SETTINGS, summary, body)
  }
}

impl FollowUp {
  fn reply(self, answer: &Answer) -> Result<Option<Notification>, Never> {
    let body = match (self, answer.status) {
      (Self::PackWeb | Self::RestartServices, ExitStatus::Success) => return Ok(None),
      (Self::PackWeb, ExitStatus::Failure(_) | ExitStatus::Interrupt) => {
        "Could not update the browser theme."
      }
      (Self::RestartServices, ExitStatus::Failure(_) | ExitStatus::Interrupt) => {
        "Could not request a restart of the desktop services."
      }
    };
    Ok(Some(Notification {
      summary: "Theme saved".to_owned(),
      body: Some(body.to_owned()),
    }))
  }

  #[must_use = "this effect does nothing until it is run"]
  fn submit<P: Themes>(self, showing: &dyn Showing) -> impl Effect<(), io::Error, P> {
    move |provider: &mut P| {
      let Ok(task) = provider.task(self);
      let Ok(attributed) = task.from_application(SETTINGS);
      let Ok(reporting) = attributed.then(move |answer| self.reply(answer));
      showing.run(reporting);
      Ok(())
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn save<P: Themes>(
  change: impl FnOnce(&mut ThemeSettings) -> Result<(), Never>,
) -> impl Effect<(), io::Error, P> {
  move |provider: &mut P| {
    let Ok(mut settings) = provider.theme();
    let Ok(()) = change(&mut settings);
    provider.save(&settings)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn apply_saved<P: Themes>(showing: &dyn Showing) -> impl Effect<Saved, io::Error, P> {
  move |provider: &mut P| {
    let palette = match provider.wear() {
      Ok(()) => Palette::Applied,
      Err(fault) => {
        console_core_logging::warn!("settings-panel: wearing the theme: {fault}");
        Palette::Incomplete
      }
    };
    let Ok(borders) = provider.borders();
    showing.refresh();
    Ok(Saved { palette, borders })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn update<P: Themes>(
  showing: &dyn Showing,
  change: impl FnOnce(&mut ThemeSettings) -> Result<(), Never>,
) -> impl Effect<Saved, io::Error, P> {
  save(change)
    .and_then(move |()| apply_saved(showing))
    .and_then(move |saved| {
      FollowUp::PackWeb
        .submit(showing)
        .zip(FollowUp::RestartServices.submit(showing))
        .map(move |((), ())| saved)
    })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_application_settings_controls::Linux;
  use console_core_color::palette::Theme;
  use console_operating_system_palette::wear::WearError;
  use console_panel_user_interface::page::Nowhere;
  use console_panel_user_interface::tasks::Task;
  use std::collections::BTreeMap;

  #[derive(Default)]
  enum Failure {
    #[default]
    None,
    Save,
    PaletteAndBorders,
  }

  #[derive(Default)]
  struct Desktop {
    failure: Failure,
    calls: Vec<&'static str>,
  }

  impl Themes for Desktop {
    fn theme(&mut self) -> Result<ThemeSettings, Never> {
      self.calls.push("load");
      let mut current = ThemeSettings::default();
      let Ok(()) = ocean(&mut current);
      Ok(current)
    }

    fn save(&mut self, settings: &ThemeSettings) -> io::Result<()> {
      assert_eq!(settings.base, Theme::Ocean);
      self.calls.push("save");

      match self.failure {
        Failure::Save => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        Failure::None | Failure::PaletteAndBorders => Ok(()),
      }
    }

    fn unsaved(&mut self, _: &io::Error) -> Result<(), Never> {
      self.calls.push("report");
      Ok(())
    }

    fn wear(&mut self) -> Result<(), WearError> {
      self.calls.push("wear");

      match self.failure {
        Failure::PaletteAndBorders => Err(WearError::NoRegion(std::path::PathBuf::from("test"))),
        Failure::None | Failure::Save => Ok(()),
      }
    }

    fn borders(&mut self) -> Result<Borders, Never> {
      self.calls.push("borders");
      Ok(match self.failure {
        Failure::PaletteAndBorders => Borders::Deferred,
        Failure::None | Failure::Save => Borders::Applied,
      })
    }

    fn task(&mut self, work: FollowUp) -> Result<Task, Never> {
      self.calls.push(match work {
        FollowUp::PackWeb => "pack",
        FollowUp::RestartServices => "restart",
      });
      Linux.task(work)
    }

    fn colors(&mut self, _: &ThemeSettings) -> Result<BTreeMap<String, String>, Never> {
      Ok(BTreeMap::new())
    }
  }

  fn ocean(settings: &mut ThemeSettings) -> Result<(), Never> {
    settings.base = Theme::Ocean;
    Ok(())
  }

  #[test]
  fn reapplying_the_current_theme_repairs_every_consumer() -> io::Result<()> {
    let mut desktop = Desktop::default();
    let saved = update(&Nowhere, ocean).run(&mut desktop)?;
    assert_eq!(saved.palette, Palette::Applied);
    assert_eq!(saved.borders, Borders::Applied);
    assert_eq!(
      desktop.calls,
      ["load", "save", "wear", "borders", "pack", "restart"]
    );
    Ok(())
  }

  #[test]
  fn each_follow_up_reports_its_own_failure_or_interruption() {
    for work in [FollowUp::PackWeb, FollowUp::RestartServices] {
      let Ok(task) = Linux.task(work);
      let mut answer = Answer {
        job: None,
        command: task.command,
        output: String::new(),
        error_output: String::new(),
        status: ExitStatus::Success,
      };
      assert_eq!(work.reply(&answer), Ok(None));

      for status in [ExitStatus::Failure(Some(1)), ExitStatus::Interrupt] {
        answer.status = status;
        let Ok(note) = work.reply(&answer);
        let body = note.and_then(|notice| notice.body);
        let expected = match work {
          FollowUp::PackWeb => "Could not update the browser theme.",
          FollowUp::RestartServices => "Could not request a restart of the desktop services.",
        };
        assert_eq!(body.as_deref(), Some(expected));
      }
    }
  }

  #[test]
  fn a_failed_save_stops_before_any_consumer_runs() {
    let mut desktop = Desktop {
      failure: Failure::Save,
      ..Desktop::default()
    };
    let work = update(&Nowhere, ocean);
    assert_eq!(desktop.calls.first(), None);
    assert_eq!(
      work.run(&mut desktop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(desktop.calls, ["load", "save"]);
  }

  #[test]
  fn both_problems_survive_and_both_tasks_are_requested() -> io::Result<()> {
    let mut desktop = Desktop {
      failure: Failure::PaletteAndBorders,
      ..Desktop::default()
    };
    let saved = update(&Nowhere, ocean).run(&mut desktop)?;
    assert_eq!(saved.palette, Palette::Incomplete);
    assert_eq!(saved.borders, Borders::Deferred);
    assert_eq!(
      desktop.calls,
      ["load", "save", "wear", "borders", "pack", "restart"]
    );
    Ok(())
  }
}
