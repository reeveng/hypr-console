//! Editors for file types handled by the Files and Settings panels.
//!
//! Krita also advertises formats through separate desktop entries for its import filters.

use std::path::{Path, PathBuf};

use console_applications::DesktopFiles;
use console_applications::entry::{DesktopEntry, Worth};
use console_content_types::MimeType;
use console_core_atomic_writes::{Effect, filesystem};
pub use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{Installed, Programs};
use console_core_never::Never;
pub use console_defaults::LocalDefaults;
use console_defaults::{Setting, Store};

use crate::DesktopPreferences;

const KRITA: &str = "org.kde.krita.desktop";
const KATE: &str = "org.kde.kate.desktop";

const KRITA_PICTURES: &[&str] = &[
  "application/x-krita",
  "image/avif",
  "image/gif",
  "image/heic",
  "image/heif",
  "image/jpeg",
  "image/png",
  "image/tiff",
  "image/webp",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
  Pictures,
  WebPages,
  Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Support {
  Yes,
  No,
}

impl From<bool> for Support {
  fn from(supported: bool) -> Self {
    match supported {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Kind {
  pub fn of(mime: &MimeType) -> Result<Option<Self>, Never> {
    let Ok((family, subtype)) = mime.parts();

    Ok(match mime.as_ref() {
      "text/html" | "application/xhtml+xml" => Some(Self::WebPages),
      "application/x-krita" | "application/x-photoshop" | "application/x-gimp-image" => {
        Some(Self::Pictures)
      }
      "application/javascript"
      | "application/json"
      | "application/json5"
      | "application/toml"
      | "application/typescript"
      | "application/xml"
      | "application/yaml"
      | "application/x-shellscript" => Some(Self::Text),
      _ => match (
        family == "image",
        family == "text" || subtype.ends_with("+json") || subtype.ends_with("+xml"),
      ) {
        (true, _) => Some(Self::Pictures),
        (false, true) => Some(Self::Text),
        (false, false) => None,
      },
    })
  }

  fn key(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Pictures => "picture-editor",
      Self::WebPages => "web-page-editor",
      Self::Text => "text-editor",
    })
  }

  fn shipped(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Pictures => KRITA,
      Self::Text | Self::WebPages => KATE,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn preferred<'applications, SettingsStore: Store>(
    self,
    mime: &MimeType,
    applications: &'applications [Application],
  ) -> impl Effect<Option<&'applications Application>, Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let key = self.key()?;
      let saved = console_defaults::setting(key).run(settings)?;

      self.preferred_from(mime, applications, saved.as_deref())
    }
  }

  fn preferred_from<'a>(
    self,
    mime: &MimeType,
    applications: &'a [Application],
    saved: Option<&str>,
  ) -> Result<Option<&'a Application>, Never> {
    let shipped = self.shipped()?;

    Ok([saved, Some(shipped)].into_iter().flatten().find_map(|id| {
      applications.iter().filter(|app| app.id == id).find(|app| {
        let Ok(support) = app.edits(self, mime);

        support == Support::Yes
      })
    }))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn choose<SettingsStore: Store>(
    self,
    application: &str,
  ) -> impl Effect<(), Never, SettingsStore> {
    let Ok(key) = self.key();

    console_defaults::set(Setting {
      key,
      value: application,
    })
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Application {
  pub id: String,
  pub says: String,
  pub path: PathBuf,
  opens: Vec<MimeType>,
  categories: String,
  launchable: Installed,
  window_classes: Vec<String>,
}

enum WindowClassSource {
  DesktopEntry,
  None,
}

impl From<bool> for WindowClassSource {
  fn from(use_entry: bool) -> Self {
    match use_entry {
      true => Self::DesktopEntry,
      false => Self::None,
    }
  }
}

impl Application {
  #[must_use = "this effect does nothing until it is run"]
  pub fn read<Dependency: Programs>(
    path: &Path,
    held: &str,
  ) -> impl Effect<Option<Self>, Never, Dependency> {
    move |programs: &mut Dependency| Self::read_desktop(path, held, programs)
  }

  fn read_desktop(
    path: &Path,
    held: &str,
    programs: &mut impl Programs,
  ) -> Result<Option<Self>, Never> {
    let id = match path.file_name().and_then(|name| name.to_str()) {
      Some(id) => id,
      None => return Ok(None),
    };
    let entry = DesktopEntry::read(held)?;
    let worth = entry.worth()?;

    match worth {
      Worth::Drawing => {}
      Worth::Skipping => return Ok(None),
    }

    let name = entry.says()?;
    let says = match name {
      Some(says) => says,
      None => return Ok(None),
    };
    let opens = entry.opens()?;
    let launchable = match (entry.command, entry.try_exec) {
      (None | Some(""), _) => Installed::No,
      (Some(_), Some(program)) => {
        let Ok(available) = console_core_external_programs::installed(program).run(programs);

        available
      }
      (Some(_), None) => Installed::Yes,
    };
    let mut window_classes = Vec::new();

    let uses_entry = launchable == Installed::Yes
      && !entry
        .terminal
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));

    match WindowClassSource::from(uses_entry) {
      WindowClassSource::DesktopEntry => {
        match id.strip_suffix(".desktop") {
          Some(class) => {
            window_classes.push(class.to_owned());
          }
          ::core::option::Option::None => {}
        }

        let startup_class = entry.startup_wm_class.filter(|class| {
          !class.is_empty()
            && !window_classes
              .iter()
              .any(|known_class| known_class == class)
        });

        match startup_class {
          Some(class) => window_classes.push(class.to_owned()),
          None => {}
        }
      }
      WindowClassSource::None => {}
    }

    Ok(Some(Self {
      id: id.to_string(),
      says: says.to_string(),
      path: path.to_path_buf(),
      opens,
      categories: match entry.categories {
        Some(categories) => categories.to_string(),
        None => String::new(),
      },
      launchable,
      window_classes,
    }))
  }

  #[must_use]
  pub fn window_classes(&self) -> Result<&[String], Never> {
    Ok(&self.window_classes)
  }

  pub fn opens(&self, mime: &MimeType) -> Result<Support, Never> {
    Ok(Support::from(self.opens.contains(mime)))
  }

  pub fn edits(&self, kind: Kind, mime: &MimeType) -> Result<Support, Never> {
    match self.launchable {
      Installed::Yes => {}
      Installed::No => return Ok(Support::No),
    }

    let Ok(opens) = self.opens(mime);
    let categories = || self.categories.split(';');

    let suitable = match kind {
      Kind::Pictures => {
        (self.id == KRITA && KRITA_PICTURES.contains(&mime.as_ref()))
          || (opens == Support::Yes
            && categories().any(|category| {
              matches!(
                category,
                "RasterGraphics" | "VectorGraphics" | "Photography"
              )
            })
            && !categories().any(|category| category == "Viewer"))
      }
      Kind::WebPages | Kind::Text => {
        categories().any(|category| matches!(category, "TextEditor" | "IDE"))
          && (opens == Support::Yes
            || self
              .opens
              .iter()
              .any(|claim| *claim == MimeType::PLAIN_TEXT || *claim == MimeType::TEXT_WILDCARD))
      }
    };

    Ok(Support::from(suitable))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed<Services: DesktopPreferences>() -> impl Effect<Vec<Application>, Never, Services>
{
  |services: &mut Services| installed_with(services)
}

fn installed_with(services: &mut impl DesktopPreferences) -> Result<Vec<Application>, Never> {
  let roots = console_core_places::applications().run(services.places())?;
  let paths = console_applications::entry::files(&roots).run(services.desktop_files())?;
  let mut apps = Vec::new();

  for path in &paths {
    let (files, _directories) = services.desktop_files().files_and_directories();
    let held = match filesystem::read_text(path).run(files) {
      Ok(held) => held,
      Err(_unreadable_desktop_entry) => continue,
    };
    let Ok(app) = Application::read(path, &held).run(services.programs());

    apps.extend(app);
  }

  apps.sort_by_key(|app| app.says.to_lowercase());

  Ok(apps)
}

#[must_use = "this effect does nothing until it is run"]
pub fn choices<Services: DesktopPreferences>(
  mime: &MimeType,
) -> impl Effect<Vec<Application>, Never, Services> {
  move |services: &mut Services| choices_with(mime, services)
}

fn choices_with(
  mime: &MimeType,
  services: &mut impl DesktopPreferences,
) -> Result<Vec<Application>, Never> {
  let editor_kind = Kind::of(mime)?;
  let kind = match editor_kind {
    Some(kind) => kind,
    None => return Ok(Vec::new()),
  };
  let applications = installed().run(services)?;

  Ok(
    applications
      .into_iter()
      .filter(|app| {
        let Ok(support) = app.edits(kind, mime);

        support == Support::Yes
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Debug)]
  enum FixtureError {
    NotAnApplication,
  }

  fn app((id, fields): (&str, &str)) -> Result<Application, FixtureError> {
    let held = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=editor %f\n{fields}");
    let Ok(app) = LocalPrograms::run(Application::read(Path::new(id), &held));

    app.ok_or(FixtureError::NotAnApplication)
  }

  #[test]
  fn pictures_use_the_shipped_editor_when_the_saved_one_cannot_edit_this_format()
  -> Result<(), FixtureError> {
    let krita = app((
      KRITA,
      "Categories=Graphics;\nMimeType=application/x-krita;\n",
    ))?;
    let png = app((
      "png.desktop",
      "Categories=RasterGraphics;\nMimeType=image/png;\n",
    ))?;
    let viewer = app((
      "viewer.desktop",
      "Categories=Viewer;RasterGraphics;\nMimeType=image/png;\n",
    ))?;
    let applications = [krita, png, viewer];
    let chosen = |mime, saved| {
      let Ok(preferred) = Kind::Pictures.preferred_from(mime, &applications, saved);

      preferred.map(|app| app.id.as_str())
    };

    assert_eq!(chosen(&MimeType::PNG, None), Some(KRITA));
    assert_eq!(
      chosen(&MimeType::PNG, Some("png.desktop")),
      Some("png.desktop")
    );
    assert_eq!(chosen(&MimeType::JPEG, Some("png.desktop")), Some(KRITA));
    assert_eq!(chosen(&MimeType::PNG, Some("removed.desktop")), Some(KRITA));
    assert_eq!(chosen(&MimeType::PNG, Some("viewer.desktop")), Some(KRITA));

    Ok(())
  }

  #[test]
  fn a_plain_text_editor_can_edit_html_and_code() -> Result<(), FixtureError> {
    let kate = app((
      KATE,
      "Categories=Development;TextEditor;\nMimeType=text/plain;\n",
    ))?;
    let browser = app((
      "browser.desktop",
      "Categories=WebBrowser;\nMimeType=text/html;\n",
    ))?;
    let applications = [kate, browser];

    for (mime, kind) in [
      ("text/html", Kind::WebPages),
      ("application/xhtml+xml", Kind::WebPages),
      ("text/rust", Kind::Text),
    ] {
      let Ok(detected) = MimeType::parse(mime);
      let typed = detected.ok_or(FixtureError::NotAnApplication)?;

      assert_eq!(Kind::of(&typed), Ok(Some(kind)));

      let Ok(preferred) = kind.preferred_from(&typed, &applications, None);

      assert_eq!(preferred.map(|app| app.id.as_str()), Some(KATE));
    }

    Ok(())
  }
}
