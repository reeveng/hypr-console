//! A small desktop-first catalogue alongside Nixpkgs search.

use console_core_iteration::reject::*;

pub use console_package_manager::catalogue::{Package, Source};
use console_package_manager::user::Installable;

#[derive(Clone, Copy)]
pub struct Featured {
  pub attribute: &'static str,
  pub title: &'static str,
  pub description: &'static str,
}

impl Featured {
  #[must_use]
  fn package(self) -> core::result::Result<Package, core::convert::Infallible> {
    let Ok(installable) = Installable::nixpkgs(self.attribute);
    Ok(Package {
      source: Source::Nix(installable),
      title: self.title.to_owned(),
      description: self.description.to_owned(),
      version: String::new(),
    })
  }
}

const FEATURED: &[Featured] = &[
  Featured {
    attribute: "obs-studio",
    title: "OBS Studio",
    description: "Record your screen, mix video sources, and stream live.",
  },
  Featured {
    attribute: "vlc",
    title: "VLC",
    description: "Play videos, music, and discs in almost any format.",
  },
  Featured {
    attribute: "krita",
    title: "Krita",
    description: "Paint, sketch, and animate with digital brushes.",
  },
  Featured {
    attribute: "firefox",
    title: "Firefox",
    description: "Browse the web with a privacy-focused browser.",
  },
  Featured {
    attribute: "audacity",
    title: "Audacity",
    description: "Record and edit audio, from voice notes to podcasts.",
  },
  Featured {
    attribute: "inkscape",
    title: "Inkscape",
    description: "Draw and edit vector artwork for any screen size.",
  },
  Featured {
    attribute: "libreoffice",
    title: "LibreOffice",
    description: "Write documents, build spreadsheets, and make presentations.",
  },
  Featured {
    attribute: "gimp",
    title: "GIMP",
    description: "Retouch photos and edit images with layers.",
  },
  Featured {
    attribute: "thunderbird",
    title: "Thunderbird",
    description: "Manage your email and calendars in one place.",
  },
  Featured {
    attribute: "git",
    title: "Git",
    description: "Track file changes and collaborate on code.",
  },
  Featured {
    attribute: "ripgrep",
    title: "ripgrep",
    description: "Search the contents of files from your terminal.",
  },
  Featured {
    attribute: "jq",
    title: "jq",
    description: "Read and transform JSON data in your terminal.",
  },
];

#[must_use]
pub fn featured() -> Result<Vec<Package>, core::convert::Infallible> {
  Ok(
    FEATURED
      .iter()
      .map(|item| {
        let Ok(explicit_value) = item.package();
        explicit_value
      })
      .collect(),
  )
}

#[must_use]
pub fn suggested(query: &str) -> core::result::Result<Vec<Package>, core::convert::Infallible> {
  let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
  let Ok(packages) = featured();

  Ok(
    packages
      .into_iter()
      .reject(|item| {
        let Ok(selected) = matching(item, &terms);
        selected.is_none()
      })
      .collect(),
  )
}

pub fn matching<'a>(
  package: &'a Package,
  terms: &[String],
) -> Result<Option<&'a Package>, core::convert::Infallible> {
  match terms {
    [] => return Ok(Some(package)),
    [_, ..] => {}
  }

  let Ok(name) = package.source.name();
  let searchable = format!("{name} {} {}", package.title, package.description).to_lowercase();
  Ok(
    terms
      .iter()
      .all(|word| searchable.contains(word.as_str()))
      .then_some(package),
  )
}

#[must_use]
pub fn present(mut package: Package) -> Result<Package, core::convert::Infallible> {
  let feature = match &package.source {
    Source::Nix(item) => FEATURED.iter().find(|row| row.attribute == item.attribute),
    Source::Pacman(_) | Source::Aur(_) | Source::Flatpak(_) | Source::Mise { .. } => None,
  };

  match feature {
    Some(item) => {
      package.title = item.title.to_owned();
      package.description = item.description.to_owned();
    }
    None => {}
  }

  Ok(package)
}
