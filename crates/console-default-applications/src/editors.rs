//! Editors for file types handled by the Files and Settings panels.
//!
//! Krita also advertises formats through separate desktop entries for its import filters.

use console_core_iteration::reject::*;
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
      _ => return Self::by_family(mime),
    })
  }

  fn by_family(mime: &MimeType) -> Result<Option<Self>, Never> {
    let Ok((family, subtype)) = mime.parts();
    Ok(
      match (
        family == "image",
        family == "text" || subtype.ends_with("+json") || subtype.ends_with("+xml"),
      ) {
        (true, _) => Some(Self::Pictures),
        (false, true) => Some(Self::Text),
        (false, false) => None,
      },
    )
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
      applications.iter().reject(|app| app.id != id).find(|app| {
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
    let Ok(entry) = DesktopEntry::read(held);
    let Ok(worth) = entry.worth();
    let Ok(name) = entry.says();
    let says = match (worth, name) {
      (Worth::Drawing, Some(label)) => label.to_owned(),
      (Worth::Skipping, _) | (Worth::Drawing, None) => return Ok(None),
    };
    let Ok(opens) = entry.opens();
    let Ok(launchable) = Self::launchable(&entry, programs);
    let Ok(window_classes) = Self::entry_classes(id, &entry, launchable);
    Ok(Some(Self {
      id: id.to_owned(),
      says,
      path: path.to_path_buf(),
      opens,
      categories: String::from_iter(entry.categories),
      launchable,
      window_classes,
    }))
  }

  fn launchable(
    entry: &DesktopEntry<'_>,
    programs: &mut impl Programs,
  ) -> Result<Installed, Never> {
    match (entry.command, entry.try_exec) {
      (None | Some(""), _) => Ok(Installed::No),
      (Some(_), Some(program)) => {
        console_core_external_programs::installed(program).run(programs)
      }
      (Some(_), None) => Ok(Installed::Yes),
    }
  }

  fn entry_classes(
    id: &str,
    entry: &DesktopEntry<'_>,
    launchable: Installed,
  ) -> Result<Vec<String>, Never> {
    let uses_entry = launchable == Installed::Yes
      && !entry
        .terminal
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));

    match WindowClassSource::from(uses_entry) {
      WindowClassSource::DesktopEntry => {
        let class = id.strip_suffix(".desktop");
        let startup = entry
          .startup_wm_class
          .reject(|name| name.is_empty())
          .reject(|name| Some(*name) == class);
        Ok(
          class
            .into_iter()
            .chain(startup)
            .map(str::to_owned)
            .collect(),
        )
      }
      WindowClassSource::None => Ok(Vec::new()),
    }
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

    match kind {
      Kind::Pictures => self.edits_picture(mime, opens),
      Kind::WebPages | Kind::Text => self.edits_text(opens),
    }
  }

  fn edits_picture(&self, mime: &MimeType, opens: Support) -> Result<Support, Never> {
    let krita = self.id == KRITA && KRITA_PICTURES.contains(&mime.as_ref());
    let mut categories = self.categories.split(';');
    let graphics = categories.clone().any(|category| {
      matches!(
        category,
        "RasterGraphics" | "VectorGraphics" | "Photography"
      )
    });
    let viewer = categories.any(|category| category == "Viewer");
    Ok(match Support::from(krita) {
      Support::Yes => Support::Yes,
      Support::No => match Support::from(opens == Support::Yes) {
        Support::Yes => match Support::from(graphics) {
          Support::Yes => Support::from(!viewer),
          Support::No => Support::No,
        },
        Support::No => Support::No,
      },
    })
  }

  fn edits_text(&self, opens: Support) -> Result<Support, Never> {
    let editor = self
      .categories
      .split(';')
      .any(|entry| matches!(entry, "TextEditor" | "IDE"));
    let plain = self
      .opens
      .iter()
      .any(|claim| [MimeType::PLAIN_TEXT, MimeType::TEXT_WILDCARD].contains(claim));
    Ok(match Support::from(editor) {
      Support::Yes => match Support::from(opens == Support::Yes) {
        Support::Yes => Support::Yes,
        Support::No => Support::from(plain),
      },
      Support::No => Support::No,
    })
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
      .reject(|app| {
        let Ok(support) = app.edits(kind, mime);

        support != Support::Yes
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
