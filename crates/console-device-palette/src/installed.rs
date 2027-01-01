//! Prefer a palette from the running executable's installation. An explicit theme
//! can also use the system installation or the bundled palette as its base.

use std::collections::BTreeMap;

use console_core_color::palette::{self, ThemeSettings, Wearing, WearingError};
use console_core_never::Never;

use crate::{BUNDLED, Installation, Sources};

pub(super) fn preferred(
  sources: &mut impl Sources,
  configured: Option<&ThemeSettings>,
) -> Result<Option<BTreeMap<String, String>>, Never> {
  let defaults = ThemeSettings::default();
  let settings = match configured {
    Some(saved) => saved,
    None => &defaults,
  };
  let staged = sources.installed(Installation::AlongsideExecutable);
  let Ok(staged_colors) = with_settings(staged, settings);

  match staged_colors {
    Some(colors) => return Ok(Some(colors)),
    None => {}
  }

  match configured {
    Some(saved) => {
      let system = sources.installed(Installation::System);
      let Ok(system_colors) = with_settings(system, saved);

      match system_colors {
        Some(colors) => Ok(Some(colors)),
        None => usable(palette::with_theme(BUNDLED, saved).map(Some)),
      }
    }
    None => Ok(None),
  }
}

fn with_settings(
  installed: Result<Option<String>, WearingError>,
  settings: &ThemeSettings,
) -> Result<Option<BTreeMap<String, String>>, Never> {
  let colors = installed.and_then(|base| {
    base
      .map(|text| palette::with_theme(&text, settings))
      .transpose()
  });

  usable(colors)
}

fn usable(
  read: Result<Option<BTreeMap<String, String>>, WearingError>,
) -> Result<Option<BTreeMap<String, String>>, Never> {
  let validated = read.and_then(|installed| {
    installed
      .map(|colors| Wearing::out_of(&colors).map(|_| colors))
      .transpose()
      .map_err(WearingError::Palette)
  });

  Ok(match validated {
    Ok(colors) => colors,
    Err(fault) => {
      console_core_logging::debug!("Loading a Console palette: {fault}");
      None
    }
  })
}
