//! Whether the front of this machine has the buttons the desktop binds.
//! Everything else the engine checks is drift: the machine has wandered from
//! the manifest and `console apply` walks it back. This is not that. A device
//! without a right paddle is not going to grow one, so what is found here is
//! never counted as drift and never fails an apply -- it is said, once, in the
//! report and in a notification, and the setup screen is what settles it.  The
//! deciding is all in `console_input_gamepad`, which can be asked without a
//! machine. What is here is the machine: the bus, the kernel's list of devices,
//! and the table in someone's home.

use console_operating_system_atomic_writes::LocalFiles;
use std::path::Path;

use console_core_never::Never;
use console_input_bindings::bound::{Binding, Input, Played, Shortcut};
use console_input_bindings::moved::{Tasks, path_in};
use console_input_actions::actions::Table;
use console_input_gamepad::devices::Has;
use console_input_gamepad::front::{
  DEVICES, Front, Read, capabilities_command, load_profile_command, one_said,
  profile_path_command,
};
use console_input_gamepad::router::{FILE, PROFILES, Router};

use crate::machine;
use crate::up_to_date::UpToDate;

#[derive(Clone, Copy)]
pub enum CapabilitiesReport {
  Response,
  Unavailable,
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
  let devices = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(DEVICES),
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
  check_front(home, &front)
}

fn check_front(home: &str, front: &Front) -> Result<Standing, Never> {
  let Ok(at) = path_in(Path::new(home));
  let router = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(&at),
  ) {
    Ok(_router_file) => RouterFile::Present,
    Err(_router_unavailable) => RouterFile::Absent,
  };
  let Ok(said) = read(home);
  let Ok(table) = Table::of(&said);
  let Ok(every) = table.every();

  let mut missing: Vec<String> = Vec::new();

  for (job, bound) in every {
    let Ok(unavailable) = unavailable_on_pad(front, bound);

    match unavailable {
      Some(buttons) => {
        let Ok(says) = job.action.says();
        missing.push(format!("{says}, on {buttons}"));
      }
      None => {}
    }
  }

  let Ok(moved) = console_core_number_conversion::fitted::<_, u32>(said.moved.len());

  Ok(Standing {
    missing,
    capabilities: match &front.capabilities {
      Some(_) => CapabilitiesReport::Response,
      None => CapabilitiesReport::Unavailable,
    },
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

fn unavailable_on_pad(front: &Front, bound: &[Binding]) -> Result<Option<String>, Never> {
  let Ok(pad) = Shortcut.for_input(bound, Input::Pad);
  let mut missing = Vec::new();

  for binding in pad {
    match binding.played() {
      Ok(Played::ByNothing) => continue,
      Ok(Played::ByAPress) => {}
    }

    match Shortcut.available_on(binding, front) {
      Ok(Has::Yes) => return Ok(None),
      Ok(Has::No) => missing.push(binding),
    }
  }

  match missing.as_slice() {
    [] => Ok(None),
    [_, ..] => {
      let Ok(names) = missing
        .into_iter()
        .map(describe)
        .collect::<Result<Vec<_>, Never>>();
      Ok(Some(names.join(" or ")))
    }
  }
}

pub fn wrote_router() -> Result<Option<String>, Never> {
  let Ok(asking) = capabilities_command();
  let Ok(asked) = machine::LocalCommands::run(machine::run(&asking));
  let Ok(front) = Front::of(Read {
    said: &asked.out,
    devices: "",
  });

  Ok(front.capabilities.and_then(|capabilities| {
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

    match LocalFiles::run(console_operating_system_atomic_writes::whole(
        std::path::Path::new(&live),
        yaml.as_bytes(),
      )) {
        Ok(()) => Some(live),
        Err(fault) => {
          eprintln!("{live}: {fault}");
          None
        }
      }
  }))
}

fn again(
  worn: Option<String>,
  check: impl FnOnce(&Path) -> Result<RouterFile, Never>,
) -> Result<String, Never> {
  let fallback = || format!("{PROFILES}{FILE}");
  Ok(match worn {
    Some(path) => {
      let Ok(profile) = check(Path::new(&path));

      match profile {
        RouterFile::Present => path,
        RouterFile::Absent => fallback(),
      }
    }
    None => fallback(),
  })
}

fn profile_at(path: &Path) -> Result<RouterFile, Never> {
  let metadata = LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(path));
  Ok(match metadata {
    Ok(entry) => match entry.is_file().then_some(entry) {
      Some(_) => RouterFile::Present,
      None => RouterFile::Absent,
    },
    Err(_unavailable) => RouterFile::Absent,
  })
}

pub fn wear_again() -> Result<(), Never> {
  let Ok(wearing) = profile_path_command();
  let Ok(worn) = machine::LocalCommands::run(machine::run(&wearing));
  let Ok(one) = one_said(&worn.out);
  let Ok(path) = again(one, profile_at);
  let Ok(asking) = load_profile_command(&path);
  let arguments: Vec<&str> = asking.iter().map(String::as_str).collect();

  println!("the pad is reading {path} again");

  let Ok(_) = machine::LocalCommands::run(machine::run(&arguments));

  Ok(())
}

pub fn read(home: &str) -> Result<Tasks, Never> {
  let Ok(at) = path_in(Path::new(home));

  let said = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&at),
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
  fn only_jobs_without_a_playable_pad_binding_need_a_warning() {
    let Ok(capability) = console_input_gamepad::vocabulary::capability_of("South");
    let front = Front {
      capabilities: Some([capability].into_iter().collect()),
      touchscreen: None,
    };
    let Ok(missing) = Binding::pad("right-paddle-bottom");
    let Ok(present) = Binding::chord(Input::Pad, &["l2"], "a");
    let Ok(typed) = Binding::chord(Input::Keyboard, &["super"], "i");
    let Ok(unbound) = Binding::unbound();
    assert_eq!(unavailable_on_pad(&front, &[typed, unbound]), Ok(None));
    assert_eq!(
      unavailable_on_pad(&front, std::slice::from_ref(&missing)),
      Ok(Some("right-paddle-bottom".to_owned()))
    );
    assert_eq!(unavailable_on_pad(&front, &[missing, present]), Ok(None));
  }

  #[test]
  fn the_pad_reads_the_profile_it_is_wearing_again() {
    let worn = format!("{PROFILES}custom.yaml");

    assert_eq!(
      again(Some(worn.clone()), |_| Ok(RouterFile::Present)),
      Ok(worn)
    );
  }

  #[test]
  fn a_profile_the_tree_no_longer_writes_is_not_handed_back() {
    let gone = format!("{PROFILES}desktop.yaml");

    assert_eq!(
      again(Some(gone), |_| Ok(RouterFile::Absent)),
      Ok(format!("{PROFILES}{FILE}"))
    );
  }

  #[test]
  fn a_pad_that_says_nothing_is_given_the_router() {
    assert_eq!(
      again(None, |_| Ok(RouterFile::Present)),
      Ok(format!("{PROFILES}{FILE}"))
    );
  }
}
