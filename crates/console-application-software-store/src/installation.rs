//! Pin the selected catalogue identity. A restart consults that manager's
//! inventory before starting a transaction. Never replay a removal.
use std::io;

use console_core_external_programs::{Effect, Installed};
use console_operating_system::program_runtime::background_job::queue;
use console_package_manager::{
  catalogue::{LocalPackages, PackageServices},
  flatpak::{self, Installation, Reference},
  system, tools,
  user::{Installable, Profile},
};
use console_program_contract::background_job::Work;

use crate::{Package, Source, packages};

fn encode(source: &Source) -> io::Result<String> {
  let key = match source {
    Source::Nix(item) => {
      let Ok(path) = item.attribute_path();
      format!("nix\t{path}")
    }
    Source::Pacman(name) => format!("pacman\t{name}"),
    Source::Aur(name) => format!("aur\t{name}"),
    Source::Mise { tool, .. } => format!("mise\t{tool}"),
    Source::Flatpak(reference) => {
      let scope = match reference.installation {
        Installation::User => "user",
        Installation::System => "system",
      };
      format!(
        "flatpak\t{scope}\t{}\t{}\t{}",
        reference.id, reference.branch, reference.remote
      )
    }
  };
  let restored = decode(&key)?;
  (restored == *source)
    .then_some(key)
    .ok_or(io::Error::from(io::ErrorKind::InvalidInput))
}

fn decode(key: &str) -> io::Result<Source> {
  let fields = decode_fields(key)?;
  Ok(match fields.as_slice() {
    ["nix", path] => {
      let Ok(item) = Installable::from_attribute_path(path);
      Source::Nix(item)
    }
    ["pacman", name] => Source::Pacman((*name).to_owned()),
    ["aur", name] => Source::Aur((*name).to_owned()),
    ["mise", tool] => Source::Mise {
      tool: (*tool).to_owned(),
      version: None,
    },
    ["flatpak", scope, id, branch, remote] => {
      let installation = decode_installation(scope)?;
      Source::Flatpak(Reference {
        installation,
        id: (*id).to_owned(),
        branch: (*branch).to_owned(),
        remote: (*remote).to_owned(),
      })
    }
    _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  })
}

fn decode_fields(key: &str) -> io::Result<Vec<&str>> {
  let fields: Vec<_> = key.split('\t').collect();
  let valid = fields.iter().all(|part| match part.chars().next() {
    None | Some('-') => false,
    Some(_) => !part.contains(char::is_control),
  });
  valid.then_some(()).ok_or(io::ErrorKind::InvalidInput)?;
  Ok(fields)
}

fn decode_installation(scope: &&str) -> io::Result<Installation> {
  Ok(match *scope {
    "user" => Installation::User,
    "system" => Installation::System,
    _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  })
}

pub fn schedule(package: &Package) -> io::Result<()> {
  let key = encode(&package.source)?;
  queue::run_and_wait(&Work::Install {
    package: key,
    title: package.title.clone(),
  })
}

fn installed(
  source: &Source,
  profile: &Profile,
  services: &mut impl PackageServices,
) -> io::Result<Installed> {
  let found = match source {
    Source::Nix(item) => {
      let rows = profile.list().run(services.nix())?;
      rows.iter().any(|entry| entry.attribute == item.attribute)
    }
    Source::Pacman(name) | Source::Aur(name) => {
      let versions = system::applications::installed_versions().run(services.pacman())?;
      versions.contains_key(name)
    }
    Source::Mise { tool, .. } => {
      let versions = tools::applications::installed_versions().run(services.mise())?;
      versions.iter().any(|(name, _)| name == tool)
    }
    Source::Flatpak(app) => {
      let rows = flatpak::applications(app.installation, flatpak::Listing::Installed)
        .run(services.flatpak())?;
      rows
        .iter()
        .any(|row| (&row.reference.id, &row.reference.branch) == (&app.id, &app.branch))
    }
  };
  Ok(Installed::from(found))
}

pub fn perform(key: &str) -> io::Result<()> {
  let entry = queue::worker(key)?;
  let (identity, title) = match entry.work {
    Work::Install { package, title } => (package, title),
    Work::Artwork { .. }
    | Work::File { .. }
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
    | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
    | Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }) => {
      return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
  };
  perform_title(&identity, title)
}

fn perform_title(identity: &str, title: String) -> io::Result<()> {
  let source = decode(identity)?;
  let profile = packages::LocalPlaces::run(packages::profile())?;
  let current =
    LocalPackages::run(|services: &mut LocalPackages| installed(&source, &profile, services))?;

  match current {
    Installed::Yes => Ok(()),
    Installed::No => {
      let package = Package {
        source,
        title,
        description: String::new(),
        version: String::new(),
      };
      packages::sources::install(&package, &profile)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn installation_preserves_package_source_scope_and_branch() -> io::Result<()> {
    for descriptor in [
      "flatpak\tuser\torg.example.App\tstable\tflathub",
      "flatpak\tsystem\torg.example.App\tbeta\ttesting",
      "nix\tlegacyPackages.x86_64-linux.firefox",
      "pacman\tmpv",
      "aur\tapp-bin",
      "mise\tnode",
    ] {
      let source = decode(descriptor)?;
      let encoded = encode(&source)?;
      assert_eq!(encoded, descriptor);
    }

    for invalid in [
      "remove\tmpv",
      "pacman\t--help",
      "shell\tx",
      "mise\t",
      "nix\tone\ttwo",
    ] {
      assert!(
        matches!(decode(invalid), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
      );
    }

    Ok(())
  }
}
