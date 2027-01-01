//! A queued install names one catalogue source. The key must survive a restart
//! without losing the full Nix attribute path or the Flatpak scope and branch.

use super::{PackageServices, Profile, Source};
use crate::flatpak::{self, Installation, Reference};
use crate::user::Installable;
use crate::{system, tools};
use console_device_external_programs::Installed;
use console_core_never::Never;
use console_core_schema::{Effect, Equivalence, Identity, Schema, Text, first_by_key};
use std::cmp::Ordering;
use std::io;

pub struct InstallationKey;

fn field(value: &str) -> io::Result<()> {
  match (value.chars().next(), value.find(char::is_control)) {
    (None | Some('-'), _) | (_, Some(_)) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
    (Some(_), None) => Ok(()),
  }
}

impl Schema for InstallationKey {
  type Value = Source;
  type Encoded = str;
  type Error = io::Error;
  type Requirements = ();
  type Description = ();

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, source: &Source) -> io::Result<()> {
    let component = Text(field);

    match source {
      Source::Nix(item) => {
        let Ok(path) = item.attribute_path();
        component.validate_str(path)?;
        let Ok(restored) = Installable::from_attribute_path(path);
        let Ok(valid) = Identity::SCHEMA.when_equivalent(item, &restored, || ());
        valid.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
      }
      Source::Pacman(name)
      | Source::Aur(name)
      | Source::Mise {
        tool: name,
        version: None,
      } => {
        component.validate_str(name)?;
        Ok(())
      }
      Source::Mise {
        version: Some(_), ..
      } => Err(io::Error::from(io::ErrorKind::InvalidInput)),
      Source::Flatpak(reference) => {
        component.validate_str(&reference.id)?;
        component.validate_str(&reference.branch)?;
        component.validate_str(&reference.remote)?;
        Ok(())
      }
    }
  }

  fn equivalence_of_valid(&self, left: &Source, right: &Source) -> Result<Equivalence, Never> {
    self.equivalence_from_order(left, right)
  }

  fn order_of_valid(&self, left: &Source, right: &Source) -> Result<Ordering, Never> {
    match (left, right) {
      (Source::Nix(first), Source::Nix(second)) => {
        let Ok(a) = first.attribute_path();
        let Ok(b) = second.attribute_path();
        Identity::SCHEMA.compare(&a, &b)
      }
      _ => Ok(left.cmp(right)),
    }
  }

  fn read(&self, key: &str, _: &mut ()) -> io::Result<Source> {
    let fields = key.split('\t').collect::<Vec<_>>();

    match fields.as_slice() {
      ["flatpak", scope, id, branch, remote] => {
        let installation = match *scope {
          "user" => Installation::User,
          "system" => Installation::System,
          _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
        };
        Ok(Source::Flatpak(Reference {
          installation,
          id: (*id).to_owned(),
          branch: (*branch).to_owned(),
          remote: (*remote).to_owned(),
        }))
      }
      [manager, name] => decode_package([manager, name]),
      _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
    }
  }

  fn write(&self, source: &Source, _: &mut ()) -> io::Result<String> {
    Ok(match source {
      Source::Nix(item) => {
        let Ok(path) = item.attribute_path();
        format!("nix\t{path}")
      }
      Source::Pacman(name) => format!("pacman\t{name}"),
      Source::Aur(name) => format!("aur\t{name}"),
      Source::Mise { tool, .. } => format!("mise\t{tool}"),
      Source::Flatpak(reference) => {
        let Ok(key) = flatpak_key(reference);
        key
      }
    })
  }
}

fn flatpak_key(reference: &Reference) -> Result<String, Never> {
  let scope = match reference.installation {
    Installation::User => "user",
    Installation::System => "system",
  };
  Ok(format!(
    "flatpak\t{scope}\t{}\t{}\t{}",
    reference.id, reference.branch, reference.remote
  ))
}

fn decode_package([manager, name]: [&str; 2]) -> io::Result<Source> {
  Ok(match manager {
    "nix" => {
      let Ok(item) = Installable::from_attribute_path(name);
      Source::Nix(item)
    }
    "pacman" => Source::Pacman(name.to_owned()),
    "aur" => Source::Aur(name.to_owned()),
    "mise" => Source::Mise {
      tool: name.to_owned(),
      version: None,
    },
    _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  })
}

impl Source {
  #[must_use = "run against the current inventory before resuming an installation"]
  pub fn installed<Services: PackageServices>(
    &self,
    profile: &Profile,
  ) -> impl Effect<Installed, io::Error, Services> {
    move |services: &mut Services| {
      let found = match self {
        Self::Nix(item) => {
          let rows = profile.list().run(services.nix())?;
          let Ok(row) =
            first_by_key(&rows, &item.attribute, |entry| &entry.attribute).run(&mut ());
          row.map(|_| ())
        }
        Self::Pacman(name) | Self::Aur(name) => {
          let versions = system::applications::installed_versions().run(services.pacman())?;
          versions.get(name).map(|_| ())
        }
        Self::Mise { tool, .. } => {
          let versions = tools::applications::installed_versions().run(services.mise())?;
          let Ok(version) = first_by_key(&versions, tool, |entry| &entry.0).run(&mut ());
          version.map(|_| ())
        }
        Self::Flatpak(app) => {
          let rows = flatpak::applications(app.installation, flatpak::Listing::Installed)
            .run(services.flatpak())?;
          let wanted = (&app.id, &app.branch);
          let Ok(row) = Identity::SCHEMA
            .first_by_key(&rows, &wanted, |row| {
              (&row.reference.id, &row.reference.branch)
            })
            .run(&mut ());
          row.map(|_| ())
        }
      };

      Ok(match found {
        Some(()) => Installed::Yes,
        None => Installed::No,
      })
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::Codec;

  #[test]
  fn queued_nix_jobs_keep_distinct_attribute_paths() -> io::Result<()> {
    let first = InstallationKey.decode("nix\tlegacyPackages.x86_64-linux.firefox")?;
    let second = InstallationKey.decode("nix\tlegacyPackages.aarch64-linux.firefox")?;
    let equality = InstallationKey.equivalent(&first, &second)?;
    let order = InstallationKey.compare(&first, &second)?;
    let agreement = console_core_schema::laws::order_agreement(&InstallationKey, &first, &second);
    assert!(matches!(agreement, Ok(())));
    assert_eq!(equality, Equivalence::Different);
    assert_eq!(order, Ordering::Greater);
    Ok(())
  }

  #[test]
  fn invalid_fields_and_lossy_versions_are_rejected_before_queueing() {
    for source in [
      Source::Pacman("app\tother".to_owned()),
      Source::Aur("-flag".to_owned()),
      Source::Mise {
        tool: "node".to_owned(),
        version: Some("18".to_owned()),
      },
    ] {
      assert!(
        matches!(InstallationKey.encode(&source), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
      );
    }
  }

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
      let source = InstallationKey.decode(descriptor)?;
      let encoded = InstallationKey.encode(&source)?;
      assert_eq!(encoded, descriptor);
    }

    for invalid in [
      "remove\tmpv",
      "pacman\t--help",
      "shell\tx",
      "mise\t",
      "aur\tentry\nextra",
      "flatpak\tuser\tapp\t\tflathub",
      "flatpak\tunknown\tapp\tstable\tflathub",
      "nix\tone\ttwo",
    ] {
      assert!(
        matches!(InstallationKey.decode(invalid), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
      );
    }

    Ok(())
  }
}
