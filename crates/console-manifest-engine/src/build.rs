//! The programs the device compiles for itself.
//!
//! Nothing compiled is kept in this repository. The source is here, `rust` is
//! in the manifest like any other package, and `console apply` builds before it
//! installs. So the manifest stays the whole truth about the machine and the
//! public copy of this repository is source and nothing else.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, filesystem};
use console_device_internal_programs::EXECUTABLE_DIRECTORY;
use console_core_never::Never;
use console_core_words::Words;

use crate::{manifest::BuildName, unapplied::Unapplied, up_to_date::UpToDate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Programs {
  Compile,
  Prebuilt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum State {
  #[words(name = "ok")]
  Ok,
  #[words(name = "differs")]
  Differs,
  #[words(name = "missing")]
  NotFound,
  #[words(name = "not built")]
  Unbuilt,
}

impl State {
  pub fn up_to_date(self) -> Result<UpToDate, Never> {
    Ok(match self {
      State::Ok => UpToDate::Yes,
      State::Differs | State::NotFound | State::Unbuilt => UpToDate::No,
    })
  }
}

pub fn built_path(root: &Path, name: BuildName<'_>) -> Result<PathBuf, Never> {
  Ok(root.join("target/release").join(name))
}

pub fn live(name: BuildName<'_>) -> Result<String, Never> {
  let Ok(text) = name.as_str();

  Ok(format!("{EXECUTABLE_DIRECTORY}/{text}"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn verify_prebuilt<'name, Dependency: filesystem::FileSystem>(
  root: &Path,
  names: impl IntoIterator<Item = BuildName<'name>>,
) -> impl Effect<(), Unapplied, Dependency> {
  move |files: &mut Dependency| {
    for name in names {
      let Ok(path) = built_path(root, name);
      let checked = filesystem::link_metadata(&path)
        .run(files)
        .map_err(|fault| Unapplied::Read(path.clone(), fault))?;

      match (checked.is_file(), checked.permissions().mode() & 0o111) {
        (true, 1..) => {}
        _ => return Err(Unapplied::NotAnExecutable(path)),
      }
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn state<Dependency: filesystem::FileSystem>(
  root: &Path,
  name: BuildName<'_>,
) -> impl Effect<State, Never, Dependency> {
  move |files: &mut Dependency| {
    let Ok(made) = built_path(root, name);
    let Ok(installed) = live(name);
    let built = filesystem::read(made).run(files);
    let current = filesystem::read(installed).run(files);

    Ok(match (built, current) {
      (Err(_not_built), _) => State::Unbuilt,
      (Ok(_), Err(_not_installed)) => State::NotFound,
      (Ok(compiled), Ok(there)) => match UpToDate::contents(&compiled, &there) {
        Ok(UpToDate::Yes) => State::Ok,
        Ok(UpToDate::No) => State::Differs,
      },
    })
  }
}

pub fn how<'a>(names: impl IntoIterator<Item = BuildName<'a>>) -> Result<Vec<String>, Never> {
  let Ok(compositor) = console_device_internal_programs::InternalProgram::CompositorService.name();
  let mut arguments = vec![
    "build".to_owned(),
    "--release".to_owned(),
    "--locked".to_owned(),
  ];
  for name in names {
    let Ok(text) = name.as_str();
    if text == compositor {
      arguments.extend([
        "--features".to_owned(),
        "console-compositor-wayland-service/vulkan".to_owned(),
      ]);
    }
    arguments.extend(["--bin".to_owned(), text.to_owned()]);
  }
  Ok(arguments)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_program_is_installed_where_everything_not_from_a_package_lives()
  -> Result<(), crate::unapplied::Unapplied> {
    let program = BuildName::parse("console-panel")?;

    assert_eq!(
      live(program),
      Ok("/usr/local/bin/console-panel".to_string())
    );

    Ok(())
  }

  #[test]
  fn the_desktop_compositor_build_includes_the_gpu_renderer()
  -> Result<(), crate::unapplied::Unapplied> {
    let compositor = BuildName::parse("console-compositor-service")?;
    let Ok(arguments) = how([compositor]);
    assert_eq!(
      arguments,
      [
        "build",
        "--release",
        "--locked",
        "--features",
        "console-compositor-wayland-service/vulkan",
        "--bin",
        "console-compositor-service"
      ]
    );
    Ok(())
  }

  #[test]
  fn cargo_is_asked_once_for_every_program() -> Result<(), crate::unapplied::Unapplied> {
    let panel = BuildName::parse("console-panel")?;
    let buttons = BuildName::parse("console-buttons")?;
    let Ok(how) = how([panel, buttons]);

    assert_eq!(
      how,
      [
        "build",
        "--release",
        "--locked",
        "--bin",
        "console-panel",
        "--bin",
        "console-buttons",
      ]
    );

    Ok(())
  }

  #[test]
  fn nothing_built_is_not_the_same_as_nothing_installed() {
    let Ok(settled) = State::Unbuilt.up_to_date();
    let Ok(name) = State::Unbuilt.name();

    assert_ne!(State::Unbuilt, State::NotFound);
    assert_eq!(settled, UpToDate::No);
    assert_eq!(name, "not built");
  }

  #[test]
  fn a_program_nothing_has_compiled_is_unbuilt_whatever_the_machine_holds()
  -> Result<(), crate::unapplied::Unapplied> {
    let nowhere = Path::new("/nonexistent-tree");
    let program = BuildName::parse("console-panel")?;

    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(state(nowhere, program)),
      Ok(State::Unbuilt)
    );

    Ok(())
  }
}
