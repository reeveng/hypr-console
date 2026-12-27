//! Whether the front of this machine has the buttons the desktop binds.
//! Everything else the engine checks is drift: the machine has wandered from
//! the manifest and `console apply` walks it back. This is not that. A device
//! without a right paddle is not going to grow one, so what is found here is
//! never counted as drift and never fails an apply -- it is said, once, in the
//! report and in a notification, and the setup screen is what settles it.  The
//! deciding is all in `console_input_gamepad`, which can be asked without a
//! machine. What is here is the machine: the bus, the kernel's list of devices,
//! and the table in someone's home.

use console_core_iteration::reject::*;
use console_core_atomic_writes::LocalFiles;
use std::path::Path;

use console_core_never::Never;
use console_input_bindings::bound::{Binding, Input, Played};
use console_input_bindings::moved::{Tasks, path_in};
use console_input_controller::actions::Table;
use console_input_gamepad::devices::Has;
use console_input_gamepad::front::{
  DEVICES, Front, Read, capabilities_command, load_profile_command, one_said,
  profile_path_command,
};
use console_input_gamepad::router::{FILE, PROFILES, Router};
use console_input_gamepad::vocabulary::button_name;

use crate::machine;
use crate::up_to_date::UpToDate;

enum ProfileLocation {
  Shared,
  DeviceSpecific,
}

impl From<bool> for ProfileLocation {
  fn from(shared: bool) -> Self {
    match shared {
      true => Self::Shared,
      false => Self::DeviceSpecific,
    }
  }
}

#[derive(Clone, Copy)]
pub enum CapabilitiesReport {
  Response,
  Unavailable,
}

impl From<bool> for CapabilitiesReport {
  fn from(answered: bool) -> Self {
    match answered {
      true => Self::Response,
      false => Self::Unavailable,
    }
  }
}

#[derive(Clone, Copy)]
pub enum RouterFile {
  Present,
  Absent,
}

pub struct Standing {
  pub missing: Vec<String>,
  pub capabilities: CapabilitiesReport,
  pub touchscreen: Option<Has>,
  pub router: RouterFile,
  pub moved: u32,
}

impl Standing {
  pub fn up_to_date(&self) -> Result<UpToDate, Never> {
    Ok(match self.missing.len() {
      0 => UpToDate::Yes,
      1.. => UpToDate::No,
    })
  }

  pub fn summary(&self) -> Result<String, Never> {
    Ok(match self.missing.len() {
      1 => "One thing this desktop does is on a button this device has not got".to_string(),
      many => format!("{many} things this desktop does are on buttons this device has not got"),
    })
  }

  pub fn body(&self) -> Result<String, Never> {
    Ok(format!(
      "{}.\nSettings, Buttons is where they are moved.",
      self.missing.join("\n")
    ))
  }
}

pub fn check_buttons(_root: &Path, home: &str) -> Result<Standing, Never> {
  let devices = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(DEVICES),
  ) {
    Ok(said) => said,

    Err(fault) => {
      eprintln!("console: {DEVICES}: what this machine can be pressed with: {fault}");
      String::new()
    }
  };

  let Ok(asking) = capabilities_command();
  let Ok(asked) = machine::LocalCommands::run(machine::run(&asking));
  let Ok(front) = Front::of(Read {
    said: &asked.out,
    devices: &devices,
  });
  let Ok(at) = path_in(Path::new(home));
  let router = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(&at),
  ) {
    Ok(_router_file) => RouterFile::Present,
    Err(_router_unavailable) => RouterFile::Absent,
  };
  let Ok(said) = read(home);
  let Ok(table) = Table::of(&said);
  let Ok(every) = table.every();

  let mut missing: Vec<String> = Vec::new();

  for (job, bound) in every {
    let played: Vec<&Binding> = bound
      .iter()
      .reject(|one| one.on != Input::Pad)
      .reject(|one| {
        let Ok(played) = one.played();

        played != Played::ByAPress
      })
      .collect();

    let anywhere = played.iter().any(|one| {
      let Ok(here) = here(&front, one);

      here == Has::Yes
    });

    match ProfileLocation::from(played.is_empty() || anywhere) {
      ProfileLocation::Shared => continue,
      ProfileLocation::DeviceSpecific => {}
    }

    let where_ = played
      .iter()
      .map(|one| {
        let Ok(said_2) = describe(one);

        said_2
      })
      .collect::<Vec<String>>()
      .join(" or ");
    let Ok(says) = job.action.says();

    missing.push(format!("{says}, on {where_}"));
  }

  let Ok(moved) = console_core_number_conversion::fitted::<_, u32>(said.moved.len());

  Ok(Standing {
    missing,
    capabilities: CapabilitiesReport::from(front.capabilities.is_some()),
    touchscreen: front.touchscreen,
    router,
    moved,
  })
}

fn describe(binding: &Binding) -> Result<String, Never> {
  let mut words: Vec<&str> = binding.held.iter().map(String::as_str).collect();

  words.push(&binding.pressed);

  Ok(words.join(" + "))
}

fn here(front: &Front, binding: &Binding) -> Result<Has, Never> {
  let mut wanted: Vec<&str> = binding.held.iter().map(String::as_str).collect();

  wanted.push(&binding.pressed);

  for button in wanted {
    let Ok(trigger) = console_input_gamepad::vocabulary::is_trigger(button);

    match trigger {
      console_input_gamepad::vocabulary::Names::ATrigger => continue,
      console_input_gamepad::vocabulary::Names::AButton => {}
    }

    let sends = match button_name(button) {
      Ok(named) => {
        let Ok(can) = front.can_send(named);

        can == Has::Yes
      }
      Err(_not_a_button_name) => false,
    };

    match Has::from(sends) {
      Has::Yes => {}
      Has::No => return Ok(Has::No),
    }
  }

  Ok(Has::Yes)
}

pub fn wrote_router() -> Result<Option<String>, Never> {
  let Ok(asking) = capabilities_command();
  let Ok(asked) = machine::LocalCommands::run(machine::run(&asking));
  let Ok(front) = Front::of(Read {
    said: &asked.out,
    devices: "",
  });

  let capabilities = match front.capabilities {
    Some(capabilities) => capabilities,
    None => return Ok(None),
  };

  let Ok(router) = Router::of(&capabilities);

  match router.without.len() {
    1.. => {
      println!(
        "this device sends buttons this desktop has no word for, so nothing can be put on them: {}",
        router.without.join(", ")
      );
    }
    0 => {}
  }

  let live = format!("{PROFILES}{FILE}");

  let Ok(yaml) = router.yaml();

  Ok(
    match LocalFiles::run(console_core_atomic_writes::whole(
      std::path::Path::new(&live),
      yaml.as_bytes(),
    )) {
      Ok(()) => Some(live),
      Err(fault) => {
        eprintln!("{live}: {fault}");
        None
      }
    },
  )
}

pub fn again(worn: Option<String>, still_here: impl Fn(&str) -> bool) -> Result<String, Never> {
  Ok(match worn.reject(|path| !still_here(path)) {
    Some(path) => path,
    None => format!("{PROFILES}{FILE}"),
  })
}

pub fn wear_again() -> Result<(), Never> {
  let Ok(wearing) = profile_path_command();
  let Ok(worn) = machine::LocalCommands::run(machine::run(&wearing));
  let Ok(one) = one_said(&worn.out);
  let Ok(path) = again(one, |path| {
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::metadata(
      path,
    ))
    .is_ok_and(|metadata| metadata.is_file())
  });
  let Ok(asking) = load_profile_command(&path);
  let arguments: Vec<&str> = asking.iter().map(String::as_str).collect();

  println!("the pad is reading {path} again");

  let Ok(_) = machine::LocalCommands::run(machine::run(&arguments));

  Ok(())
}

pub fn read(home: &str) -> Result<Tasks, Never> {
  let Ok(at) = path_in(Path::new(home));

  let said = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(&at),
  ) {
    Ok(said) => said,
    Err(_unreadable) => return Tasks::none(),
  };

  match Tasks::read(&said) {
    Ok(jobs) => Ok(jobs),
    Err(fault) => {
      eprintln!("{}: {fault}", at.display());

      Tasks::none()
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_pad_reads_the_profile_it_is_wearing_again() {
    let worn = format!("{PROFILES}{FILE}");

    assert_eq!(again(Some(worn.clone()), |_| true), Ok(worn));
  }

  #[test]
  fn a_profile_the_tree_no_longer_writes_is_not_handed_back() {
    let gone = format!("{PROFILES}desktop.yaml");

    assert_eq!(
      again(Some(gone), |_| false),
      Ok(format!("{PROFILES}{FILE}"))
    );
  }

  #[test]
  fn a_pad_that_says_nothing_is_given_the_router() {
    assert_eq!(again(None, |_| true), Ok(format!("{PROFILES}{FILE}")));
  }
}
