//! Installed mise tool versions and the registry used for standalone installs.

use console_core_iteration::reject::*;
use std::io;
use std::process::{Command, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, Installed, Program, Programs, installed};
use console_core_never::Never;

use crate::ToolService;

#[must_use = "this effect does nothing until it is run"]
pub fn availability<Tools: ToolService>() -> impl Effect<Installed, Never, Tools> {
  move |tools: &mut Tools| {
    let Ok(name) = Program::Mise.name();

    installed(name).run(tools.programs())
  }
}

fn standalone(tools: &mut impl ToolService) -> io::Result<Command> {
  let mut command = Program::Mise.provide().run(tools.programs())?;
  let home = tools.home()?;
  command
    .current_dir(home)
    .env("NO_COLOR", "1")
    .env("MISE_AUTO_INSTALL", "0")
    .env("MISE_SELF_UPDATE_AUTO", "0")
    .env("MISE_SYSTEM_DEPS", "warn")
    .stdin(Stdio::null());

  Ok(command)
}

fn invoke(arguments: &[&str], tools: &mut impl ToolService) -> io::Result<String> {
  let mut mise = standalone(tools)?;
  let output = tools.programs().capture(mise.args(arguments))?;

  console_device_external_programs::checked_text("mise", output)
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed_versions<Tools: ToolService>()
-> impl Effect<Vec<(String, String)>, io::Error, Tools> {
  move |tools: &mut Tools| {
    let text = invoke(
      &["ls", "--installed", "--no-header", "--no-truncate"],
      tools,
    )?;

    Ok(
      text
        .lines()
        .flat_map(|line| {
          let mut columns = line.split_whitespace();
          let name = columns.next()?;
          let version = columns.next()?;
          Some((name, version))
        })
        .reject(|(_, version)| *version == "system")
        .reject(|(_, version)| version.starts_with("path:"))
        .map(|(name, version)| (name.to_owned(), version.to_owned()))
        .collect(),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn registry<Tools: ToolService>() -> impl Effect<Vec<String>, io::Error, Tools> {
  move |tools: &mut Tools| {
    let text = invoke(&["registry", "--hide-aliased"], tools)?;

    Ok(
      text
        .lines()
        .flat_map(|line| line.split_whitespace().next().map(str::to_owned))
        .collect(),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn install<Tools: ToolService>(tool: &str) -> impl Effect<(), io::Error, Tools> {
  move |tools: &mut Tools| {
    let spec = format!("{tool}@latest");
    let _diagnostics = invoke(&["install", "--", &spec], tools)?;

    Ok(())
  }
}

pub struct Version<'a>(pub &'a str);

#[must_use = "this effect does nothing until it is run"]
pub fn installed_size<Tools: ToolService>(
  tool: &str,
  Version(version): Version<'_>,
) -> impl Effect<u64, io::Error, Tools> {
  move |tools: &mut Tools| {
    let spec = format!("{tool}@{version}");
    let location = invoke(&["where", "--", &spec], tools)?;
    let directory = std::path::Path::new(location.trim());

    (directory.is_absolute())
      .then_some(())
      .ok_or_else(|| io::Error::other("mise did not report an absolute install directory"))?;

    let mut usage = Program::Du.provide().run(tools.programs())?;
    let response = tools.programs().capture(
      usage
        .args(["--summarize", "--block-size=1", "--dereference-args", "--"])
        .arg(directory),
    )?;

    match response.status.code() {
      Some(0) => {
        let text = std::str::from_utf8(&response.stdout).map_err(io::Error::other)?;
        let (size, _) = text
          .split_once('\t')
          .ok_or_else(|| io::Error::other("du did not report a size"))?;
        size.parse::<u64>().map_err(io::Error::other)
      }
      Some(_) | None => {
        let diagnostic = std::str::from_utf8(&response.stderr).map_err(io::Error::other)?;
        Err(io::Error::other(format!(
          "du exited with {}. {}",
          response.status,
          diagnostic.trim()
        )))
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn remove<Tools: ToolService>(
  tool: &str,
  Version(version): Version<'_>,
) -> impl Effect<(), io::Error, Tools> {
  move |tools: &mut Tools| {
    let spec = format!("{tool}@{version}");
    let _diagnostics = invoke(&["uninstall", "--", &spec], tools)?;

    Ok(())
  }
}
