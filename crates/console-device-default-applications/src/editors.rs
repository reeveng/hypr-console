//! Editors for file types handled by the Files and Settings panels.
//!
//! Krita also advertises formats through separate desktop entries for its import filters.

use std::path::{Path, PathBuf};

use console_device_applications::DesktopFiles;
use console_device_applications::entry::{DesktopEntry, Worth};
use console_core_content_types::MimeType;
use console_operating_system_atomic_writes::{Effect, filesystem};
pub use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Installed, Programs};
use console_core_never::Never;
use console_core_schema::{Equivalence, Identity, Schema, Text};
pub use console_device_preferences::LocalDefaults;
use console_device_preferences::{Preference, Store};

use crate::DesktopPreferences;

const KRITA: &str = "org.kde.krita.desktop";
const KATE: &str = "org.kde.kate.desktop";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidEditor;

fn desktop_id(id: &str) -> Result<(), InvalidEditor> {
  let stem = id.strip_suffix(".desktop").ok_or(InvalidEditor)?;
  let Ok(trimmed) = Identity::SCHEMA.equivalent(&id, &id.trim());

  match (trimmed, stem.find(['/', '\0', '\n', '\r'])) {
    (Equivalence::Equal, None) => Ok(()),
    (Equivalence::Different, _) | (_, Some(_)) => Err(InvalidEditor),
  }
}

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
    Ok(match (family, subtype.rsplit_once('+')) {
      ("image", _) => Some(Self::Pictures),
      ("text", _) | (_, Some((_, "json" | "xml"))) => Some(Self::Text),
      _ => None,
    })
  }

  pub fn preference(self) -> Result<Preference<Text<InvalidEditor>>, Never> {
    let (key, shipped) = match self {
      Self::Pictures => ("picture-editor", KRITA),
      Self::WebPages => ("web-page-editor", KATE),
      Self::Text => ("text-editor", KATE),
    };
    Ok(Preference {
      key,
      schema: Text(desktop_id),
      fallback: shipped.to_owned(),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn preferred<'applications, SettingsStore: Store>(
    self,
    mime: &MimeType,
    applications: &'applications [Application],
  ) -> impl Effect<Option<&'applications Application>, Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let preference = self.preference()?;
      let chosen = preference.current().run(settings)?;
      self.preferred_from(mime, applications, Some(&chosen))
    }
  }

  fn preferred_from<'a>(
    self,
    mime: &MimeType,
    applications: &'a [Application],
    saved: Option<&String>,
  ) -> Result<Option<&'a Application>, Never> {
    let Ok(preference) = self.preference();
    let candidates = [saved, Some(&preference.fallback)];

    for id in candidates.into_iter().flatten() {
      'apps: for app in applications {
        match preference.schema.equivalent(&app.id, id) {
          Ok(Equivalence::Equal) => {}
          Ok(Equivalence::Different) | Err(InvalidEditor) => continue 'apps,
        }

        let Ok(support) = app.edits(self, mime);

        match support {
          Support::Yes => return Ok(Some(app)),
          Support::No => continue 'apps,
        }
      }
    }

    Ok(None)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn choose<SettingsStore: Store>(
    self,
    application: &str,
  ) -> impl Effect<(), Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let Ok(preference) = self.preference();
      preference.choose_encoded(application).run(settings)
    }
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
        console_device_external_programs::installed(program).run(programs)
      }
      (Some(_), None) => Ok(Installed::Yes),
    }
  }

  fn entry_classes(
    id: &str,
    entry: &DesktopEntry<'_>,
    launchable: Installed,
  ) -> Result<Vec<String>, Never> {
    let terminal = entry.terminal.map(str::to_ascii_lowercase);

    match (launchable, terminal.as_deref()) {
      (Installed::No, _) | (_, Some("true")) => return Ok(Vec::new()),
      (Installed::Yes, _) => {}
    }

    let class = id.strip_suffix(".desktop");
    let startup = match entry.startup_wm_class {
      None | Some("") => None,
      Some(name) => {
        let Ok(duplicate) = Identity::SCHEMA.equivalent(&Some(name), &class);

        match duplicate {
          Equivalence::Equal => None,
          Equivalence::Different => Some(name),
        }
      }
    };

    Ok(
      class
        .into_iter()
        .chain(startup)
        .map(str::to_owned)
        .collect(),
    )
  }

  #[must_use]
  pub fn window_classes(&self) -> Result<&[String], Never> {
    Ok(&self.window_classes)
  }

  pub fn opens(&self, mime: &MimeType) -> Result<Support, Never> {
    let Ok(found) = Identity::SCHEMA.first_in(&self.opens, mime).run(&mut ());

    Ok(match found {
      Some(_) => Support::Yes,
      None => Support::No,
    })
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
    let Ok(format) = Identity::SCHEMA
      .first_in(KRITA_PICTURES, &mime.as_ref())
      .run(&mut ());

    match (self.id.as_str(), format, opens) {
      (KRITA, Some(_), _) => return Ok(Support::Yes),
      (_, _, Support::No) => return Ok(Support::No),
      (_, _, Support::Yes) => {}
    }

    let mut graphics = Support::No;

    for category in self.categories.split(';') {
      match category {
        "Viewer" => return Ok(Support::No),
        "RasterGraphics" | "VectorGraphics" | "Photography" => graphics = Support::Yes,
        _ => {}
      }
    }

    Ok(graphics)
  }

  fn edits_text(&self, opens: Support) -> Result<Support, Never> {
    let editor = self
      .categories
      .split(';')
      .find_map(|category| match category {
        "TextEditor" | "IDE" => Some(()),
        _ => None,
      });

    match (editor, opens) {
      (None, _) => return Ok(Support::No),
      (Some(()), Support::Yes) => return Ok(Support::Yes),
      (Some(()), Support::No) => {}
    }

    let Ok(plain) = self.opens(&MimeType::PLAIN_TEXT);

    match plain {
      Support::Yes => Ok(Support::Yes),
      Support::No => self.opens(&MimeType::TEXT_WILDCARD),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed<Services: DesktopPreferences>() -> impl Effect<Vec<Application>, Never, Services>
{
  |services: &mut Services| installed_with(services)
}

fn installed_with(services: &mut impl DesktopPreferences) -> Result<Vec<Application>, Never> {
  let roots = console_device_locations::applications().run(services.places())?;
  let paths = console_device_applications::entry::files(&roots).run(services.desktop_files())?;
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
      .flat_map(|app| {
        let Ok(support) = app.edits(kind, mime);

        match support {
          Support::Yes => Some(app),
          Support::No => None,
        }
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::Codec;

  #[test]
  fn editor_ids_are_file_names_and_preserve_installed_names() {
    let Ok(preference) = Kind::Text.preference();
    let schema = preference.schema;
    let id = String::from("My Editor.desktop");
    assert_eq!(schema.decode(&id), Ok(id.clone()));
    assert_eq!(schema.encode(&id), Ok(id));

    for invalid in ["", "editor", "folder/app.desktop", "one\ntwo.desktop"] {
      assert_eq!(schema.decode(invalid), Err(InvalidEditor));
      assert_eq!(schema.encode(&invalid.to_owned()), Err(InvalidEditor));
    }
  }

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
    let chosen = |mime, saved: Option<&str>| {
      let id = saved.map(str::to_owned);
      let Ok(preferred) = Kind::Pictures.preferred_from(mime, &applications, id.as_ref());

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
  fn a_duplicate_id_can_supply_a_usable_editor_and_distinct_window_classes()
  -> Result<(), FixtureError> {
    let first = app((KATE, "Categories=Viewer;\nStartupWMClass=org.kde.kate\n"))?;
    let second = app((
      KATE,
      "Categories=IDE;\nMimeType=text/*;\nStartupWMClass=Kate\n",
    ))?;
    let terminal = app(("cli.desktop", "Terminal=TrUe\nStartupWMClass=Console\n"))?;
    assert_eq!(first.window_classes, ["org.kde.kate"]);
    assert_eq!(second.window_classes, ["org.kde.kate", "Kate"]);
    assert!(terminal.window_classes.is_empty());
    let applications = [first, second];
    let Ok(preferred) = Kind::Text.preferred_from(&MimeType::PLAIN_TEXT, &applications, None);
    assert_eq!(preferred, applications.last());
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
