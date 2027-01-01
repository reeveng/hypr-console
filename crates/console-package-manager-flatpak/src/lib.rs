//! Applications in Flatpak's user and system installations and configured remotes.

#![forbid(unsafe_code)]

use std::io;
use std::process::{Command, Stdio};

use console_device_external_programs::ExternalCommand as _;
pub use console_device_external_programs::{Effect, LocalPrograms};
use console_device_external_programs::{Installed, Program, Programs, installed};
use console_core_never::Never;

#[must_use = "this effect does nothing until it is run"]
pub fn availability<ProgramService: Programs>() -> impl Effect<Installed, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    let Ok(name) = Program::Flatpak.name();

    installed(name).run(programs)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, console_core_words::Words)]
pub enum Installation {
  #[words(option = "--user")]
  User,
  #[words(option = "--system")]
  System,
}

impl Installation {
  pub fn interactive_flathub_install(self, application: &str) -> Result<Command, Never> {
    let Ok(mut command) = Program::Flatpak.command_from(std::path::Path::new("/usr/bin"));
    let Ok(scope) = self.option();
    command.args(["install", scope, "--", "flathub", application]);
    Ok(command)
  }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
  pub id: String,
  pub branch: String,
  pub remote: String,
  pub installation: Installation,
}

pub struct Application {
  pub reference: Reference,
  pub title: String,
  pub version: String,
}

#[derive(Clone, Copy)]
pub enum Listing {
  Installed,
  Available,
}

#[must_use = "this effect does nothing until it is run"]
pub fn applications<ProgramService: Programs>(
  installation: Installation,
  listing: Listing,
) -> impl Effect<Vec<Application>, io::Error, ProgramService> {
  move |programs: &mut ProgramService| {
    let columns = "--columns=application:f,branch:f,name:f,version:f,origin:f";
    let arguments: &[&str] = match listing {
      Listing::Installed => &["list", "--app", columns],
      Listing::Available => &["remote-ls", "--app", "--cached", columns],
    };
    let mut flatpak = Program::Flatpak.provide().run(programs)?;
    let Ok(scope) = installation.option();
    flatpak.args(arguments).arg(scope);
    let output = invoke(flatpak, programs)?;

    Ok(
      output
        .lines()
        .flat_map(|line| {
          let Ok(parsed) = application(line, installation);

          parsed
        })
        .collect(),
    )
  }
}

#[must_use]
fn application(line: &str, installation: Installation) -> Result<Option<Application>, Never> {
  let mut columns = line.split('\t').map(str::trim);
  let (id, branch, title, version, remote) = match (
    columns.next(),
    columns.next(),
    columns.next(),
    columns.next(),
    columns.next(),
  ) {
    (Some(id), Some(branch), Some(title), Some(version), Some(remote)) => {
      (id, branch, title, version, remote)
    }
    _ => return Ok(None),
  };

  Ok(match (id.split_once('.'), branch) {
    (None, _) | (Some(_), "") => None,
    (Some(_), _) => Some(Application {
      reference: Reference {
        id: id.to_owned(),
        branch: branch.to_owned(),
        remote: remote.to_owned(),
        installation,
      },
      title: match title {
        "" => id.to_owned(),
        _ => title.to_owned(),
      },
      version: version.to_owned(),
    }),
  })
}

fn invoke(mut command: Command, programs: &mut impl Programs) -> io::Result<String> {
  let output = programs.capture(command.env("LC_ALL", "C").stdin(Stdio::null()))?;

  console_device_external_programs::checked_text("Flatpak", output)
}

impl Reference {
  #[must_use = "this effect does nothing until it is run"]
  pub fn estimate<ProgramService: Programs>(
    &self,
  ) -> impl Effect<Option<PackageSizes>, io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let mut flatpak = Program::Flatpak.provide().run(programs)?;
      let Ok(scope) = self.installation.option();
      flatpak.args([
        "remote-ls",
        scope,
        "--app",
        "--cached",
        "--columns=ref:f,installed-size:f,download-size:f",
        "--",
        &self.remote,
      ]);
      let lines = invoke(flatpak, programs)?;
      let prefix = format!("app/{}/", self.id);
      let suffix = format!("/{}", self.branch);
      Ok(lines.lines().find_map(|line| {
        let mut columns = line.split('\t');
        let reference = columns.next()?;
        let size_column = columns.next()?;
        let download_column = columns.next()?;
        let installed = size_column.trim();
        let download = download_column.trim();

        (reference.strip_prefix(&prefix).is_some_and(|_| {
          matches!(
            (reference.ends_with(&suffix), installed.is_empty()),
            (true, false)
          )
        }))
        .then(|| PackageSizes {
          installed: installed.to_owned(),
          download: (!download.is_empty()).then(|| download.to_owned()),
        })
      }))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn installed_size<ProgramService: Programs>(
    &self,
  ) -> impl Effect<String, io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let mut flatpak = Program::Flatpak.provide().run(programs)?;
      let Ok(scope) = self.installation.option();
      flatpak.args(["info", scope, "--show-size", "--", &self.id, &self.branch]);
      let text = invoke(flatpak, programs)?;

      match text.trim() {
        "" => Err(io::Error::other(
          "Flatpak did not report the installed size",
        )),
        size => Ok(size.to_owned()),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn install<ProgramService: Programs>(&self) -> impl Effect<(), io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let mut flatpak = Program::Flatpak.provide().run(programs)?;
      let Ok(scope) = self.installation.option();
      let app = format!("app/{}//{}", self.id, self.branch);
      flatpak.args([
        "install",
        scope,
        "--noninteractive",
        "--",
        &self.remote,
        &app,
      ]);
      let _diagnostics = invoke(flatpak, programs)?;

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remove<ProgramService: Programs>(&self) -> impl Effect<(), io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let mut flatpak = Program::Flatpak.provide().run(programs)?;
      let Ok(scope) = self.installation.option();
      let app = format!("app/{}//{}", self.id, self.branch);
      flatpak.args(["uninstall", scope, "--noninteractive", "--", &app]);
      let _diagnostics = invoke(flatpak, programs)?;

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn launch<ProgramService: Programs>(
    &self,
  ) -> impl Effect<Command, io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let mut flatpak = Program::Flatpak.provide().run(programs)?;
      let Ok(scope) = self.installation.option();
      let branch = format!("--branch={}", self.branch);
      flatpak.args(["run", scope, &branch, "--", &self.id]);

      Ok(flatpak)
    }
  }
}

pub struct PackageSizes {
  pub installed: String,
  pub download: Option<String>,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn catalogue_rows_keep_the_remote_branch_and_installation() -> io::Result<()> {
    let row = "app.zen_browser.zen\tstable\tZen Browser\t1.24.2b\tflathub";
    let Ok(parsed) = application(row, Installation::User);
    let app = parsed.ok_or_else(|| io::Error::other("Expected a Flatpak application"))?;

    assert_eq!(app.title, "Zen Browser");
    assert_eq!(
      app.reference,
      Reference {
        id: String::from("app.zen_browser.zen"),
        branch: String::from("stable"),
        remote: String::from("flathub"),
        installation: Installation::User,
      }
    );

    Ok(())
  }
}
