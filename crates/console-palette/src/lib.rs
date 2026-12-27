//! Resolve palettes from an installed Console theme, desktop appearance, or bundled colors.

use std::collections::BTreeMap;
use std::io;

use console_core_color::palette::{
  self, Appearance, PaletteError, ThemeSettings, Wearing, WearingError,
};
use console_core_effect::portable::Effect;
use console_core_never::Never;

const BUNDLED: &str = include_str!("../../../files/usr/local/lib/console/palette.sh");

#[derive(Clone, Copy)]
pub enum Installation {
  AlongsideExecutable,
  System,
}

pub trait Sources {
  fn installed(&mut self, location: Installation) -> Result<Option<String>, WearingError>;

  fn configured(&mut self) -> Result<Option<ThemeSettings>, Never>;

  fn save(&mut self, settings: &ThemeSettings) -> io::Result<()>;

  fn desktop(&mut self) -> Result<Appearance, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn preferred<Dependency: Sources>()
-> impl Effect<BTreeMap<String, String>, PaletteError, Dependency> {
  |sources: &mut Dependency| {
    let Ok(colors) = resolve(sources);

    Wearing::out_of(&colors)?;
    Ok(colors)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn current<Dependency: Sources>() -> impl Effect<Wearing, PaletteError, Dependency> {
  |sources: &mut Dependency| {
    let Ok(colors) = resolve(sources);
    Wearing::out_of(&colors)
  }
}

#[doc = "Resolve only local settings. The resident host must leave desktop portal"]
#[doc = "requests to the drawing worker when there is no installed Console palette."]
#[must_use = "this effect does nothing until it is run"]
pub fn local_colors<Dependency: Sources>()
-> impl Effect<Option<Wearing>, PaletteError, Dependency> {
  |sources: &mut Dependency| {
    let Ok(configured) = sources.configured();
    let Ok(colors) = installed::preferred(sources, configured.as_ref());
    colors.as_ref().map(Wearing::out_of).transpose()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn current_settings<Dependency: Sources>() -> impl Effect<ThemeSettings, Never, Dependency> {
  |sources: &mut Dependency| {
    let Ok(settings) = sources.configured();
    Ok(match settings {
      Some(configured) => configured,
      None => ThemeSettings::default(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save_settings<Dependency: Sources>(
  settings: &ThemeSettings,
) -> impl Effect<(), io::Error, Dependency> {
  move |sources: &mut Dependency| sources.save(settings)
}

#[must_use = "this effect does nothing until it is run"]
pub fn spent<Dependency: Sources>()
-> impl Effect<BTreeMap<String, String>, WearingError, Dependency> {
  |sources: &mut Dependency| {
    let Ok(theme) = current_settings().run(sources);
    spent_with(&theme).run(sources)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn spent_with<Dependency: Sources>(
  theme: &ThemeSettings,
) -> impl Effect<BTreeMap<String, String>, WearingError, Dependency> {
  move |sources: &mut Dependency| {
    let installed = sources.installed(Installation::AlongsideExecutable)?;
    let base = installed.ok_or(WearingError::UnsupportedInstallation)?;
    palette::with_theme(&base, theme)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn worn<Dependency: Sources>() -> impl Effect<Wearing, WearingError, Dependency> {
  |sources: &mut Dependency| {
    let held = spent().run(sources)?;
    Wearing::out_of(&held).map_err(WearingError::Palette)
  }
}

fn resolve(sources: &mut impl Sources) -> Result<BTreeMap<String, String>, Never> {
  let Ok(configured) = sources.configured();
  let Ok(installed) = installed::preferred(sources, configured.as_ref());

  match installed {
    Some(colors) => Ok(colors),
    None => {
      let Ok(appearance) = sources.desktop();

      match appearance.colors(BUNDLED) {
        Ok(colors) => Ok(colors),
        Err(fault) => {
          console_core_logging::warn!("Applying the user's desktop appearance: {fault}");
          palette::read(BUNDLED)
        }
      }
    }
  }
}

mod installed;

pub fn bundled_colors() -> Result<BTreeMap<String, String>, Never> {
  palette::read(BUNDLED)
}

pub fn bundled_with(settings: &ThemeSettings) -> Result<BTreeMap<String, String>, WearingError> {
  palette::with_theme(BUNDLED, settings)
}

pub fn bundled() -> Result<Wearing, PaletteError> {
  let Ok(colors) = bundled_colors();
  Wearing::out_of(&colors)
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use console_core_color::palette::{ColorScheme, Theme, ThemeSettings};
  use console_core_color::{Ansi, Clears, Floor, Ground, Rgba};

  struct Desktop {
    configured: Option<ThemeSettings>,
    installed: Option<String>,
    system: Option<String>,
    appearance: Appearance,
    desktop_reads: u32,
  }

  impl Sources for Desktop {
    fn installed(&mut self, location: Installation) -> Result<Option<String>, WearingError> {
      Ok(match location {
        Installation::AlongsideExecutable => self.installed.clone(),
        Installation::System => self.system.clone(),
      })
    }

    fn configured(&mut self) -> Result<Option<ThemeSettings>, Never> {
      Ok(self.configured.clone())
    }

    fn save(&mut self, settings: &ThemeSettings) -> io::Result<()> {
      self.configured = Some(settings.clone());
      Ok(())
    }

    fn desktop(&mut self) -> Result<Appearance, Never> {
      self.desktop_reads = self.desktop_reads.within_limits_add(1);
      Ok(self.appearance)
    }
  }

  #[test]
  fn an_explicit_console_theme_takes_precedence() -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = ThemeSettings::default();
    settings.base = Theme::Forest;
    let configured = palette::with_theme(BUNDLED, &settings)?;
    let mut sources = Desktop {
      configured: Some(settings),
      installed: None,
      system: None,
      appearance: Appearance {
        scheme: ColorScheme::Light,
        accent: None,
      },
      desktop_reads: 0,
    };

    let resolved = preferred().run(&mut sources)?;
    assert_eq!(resolved, configured);
    assert_eq!(sources.desktop_reads, 0);
    Ok(())
  }

  #[test]
  fn an_installed_base_is_preferred_and_only_explicit_settings_use_the_system_base()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut sources = Desktop {
      configured: None,
      installed: Some(format!("{BUNDLED}\nmarker=123456\n")),
      system: Some(format!("{BUNDLED}\nmarker=654321\n")),
      appearance: Appearance::default(),
      desktop_reads: 0,
    };

    let local = local_colors().run(&mut sources)?;
    let active = current().run(&mut sources)?;
    assert_eq!(local, Some(active));
    let installed = preferred().run(&mut sources)?;
    assert_eq!(installed.get("marker").map(String::as_str), Some("123456"));
    assert_eq!(sources.desktop_reads, 0);

    sources.installed = None;
    let uninstalled = local_colors().run(&mut sources)?;
    assert!(uninstalled.is_none());
    assert_eq!(sources.desktop_reads, 0);
    let desktop = preferred().run(&mut sources)?;
    assert!(!desktop.contains_key("marker"));
    assert_eq!(sources.desktop_reads, 1);

    save_settings(&ThemeSettings::default()).run(&mut sources)?;
    let system = preferred().run(&mut sources)?;
    assert_eq!(system.get("marker").map(String::as_str), Some("654321"));
    assert_eq!(sources.desktop_reads, 1);

    Ok(())
  }

  #[test]
  fn the_desktop_mode_and_accent_produce_readable_role_colors()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(original) = palette::read(BUNDLED);
    let accent = Rgba::of("2084ff")?;
    let mut sources = Desktop {
      configured: None,
      installed: None,
      system: None,
      appearance: Appearance::default(),
      desktop_reads: 0,
    };

    let unspecified = preferred().run(&mut sources)?;
    assert_eq!(unspecified, original);
    sources.appearance.accent = Some(accent);
    let dark = preferred().run(&mut sources)?;
    assert_eq!(dark.get("panel"), original.get("panel"));
    assert_ne!(dark.get("pink"), original.get("pink"));

    sources.appearance.scheme = ColorScheme::Light;
    let light = preferred().run(&mut sources)?;
    let wearing = Wearing::out_of(&light)?;
    assert!(wearing.panel.lightness > wearing.text.lightness);
    assert_eq!(light.len(), original.len());
    assert_eq!(sources.desktop_reads, 3);

    for (ink, background, ratio, lightness_contrast) in [
      ("text", "panel", 10.0, 90.0),
      ("text", "fill", 7.0, 0.0),
      ("pink", "panel", 7.0, 75.0),
      ("night", "pink", 7.0, 75.0),
    ] {
      let foreground = light.get(ink).ok_or("missing foreground")?;
      let ground = light.get(background).ok_or("missing background")?;
      let floor = Floor {
        ratio,
        lightness_contrast,
      };
      assert_eq!(
        floor.cleared_by(Ansi(foreground), Ground(ground)),
        Ok(Clears::Yes)
      );
    }

    Ok(())
  }
}
