//! What the short-road radio was doing before the machine left for Steam.
//!
//! `/etc/bluetooth/main.conf` says the radio stays off until someone asks,
//! because a radio no one is listening to is a radio spending a battery, and
//! that once it has been asked for it stays on. Game Mode is the hole in that
//! sentence. Steam powers the adapter down a second after it comes up, and
//! coming back put nothing back: a keyboard someone was typing on, gone, with
//! nothing on the screen saying who took it. The journal says it plainly --
//! `btd_adv_monitor_power_down` one second after `steam`, and nothing after it
//! until someone reached for the tab.
//!
//! So what it was is written down on the way out and put back on the way in.
//! One way round only: a radio the person turned off before leaving is one
//! they turned off, and Steam's own power-down is not an answer worth keeping.
//! A radio someone turned on in Game Mode is theirs as well, and comes back
//! on.
//!
//! Under the runtime directory rather than the state directory, and that is
//! the whole of what keeps the policy. What is written there is gone at the
//! next boot, so a machine shut down from Game Mode comes up with the radio
//! off, the way a machine no one has asked yet is supposed to.
//!
//! The word `Powered` was bluez's and was spelled in three crates -- the
//! settings tab, the bar and this one, each reading `bluetoothctl` or `busctl`
//! for it a way of its own -- and this file said the fourth would be when it
//! moved. It moved: whether the radio is on is `console_bluetooth_client::objects`,
//! the one reading of what bluez knows, asked over the system bus, and
//! putting it back is bluez's own property set on each radio rather than
//! `bluetoothctl power on` run as a step. A program in the middle of a
//! property was a fault that came back as a line of text; what comes back now
//! is the bus that would not be reached or bluez's error by name.

pub use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Reader, Writer, filesystem};
use std::fmt;
use std::path::{Path, PathBuf};

use console_bluetooth_client::adapter::{self, Power};
use console_bluetooth_client::errors::Error;
use console_bluetooth_client::objects::{self, Objects};
pub use console_bus_freedesktop::connection::LocalBus;
use console_bus_freedesktop::connection::{Bus, ConnectionError, Connector, Effect};
use console_bus_freedesktop::properties::ObjectPath;
use console_core_never::Never;
use console_core_words::Words;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum Radio {
  #[words(word = "on")]
  On,
  #[words(word = "off")]
  Off,
}

pub const EVERY: [Radio; 2] = [Radio::On, Radio::Off];

pub const NAMED: &str = "radio";

impl Radio {
  pub fn of_word(word: &str) -> Result<Option<Radio>, Never> {
    Ok(EVERY.into_iter().find(|radio| {
      let Ok(said) = radio.word();

      said == word.trim()
    }))
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unkept {
  Unreached(ConnectionError),
  Unasked(Error),
  Unpowered { power: Power, why: Error },
  Read(String),
  Unwritten(String),
}

impl fmt::Display for Unkept {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unkept::Unreached(why) => write!(to, "bluez could not be reached on the system bus: {why}"),
      Unkept::Unasked(why) => write!(to, "bluez would not say whether the radio is on: {why}"),
      Unkept::Unpowered { power, why } => write_unpowered(to, *power, why),
      Unkept::Read(why) => write!(to, "what the radio was doing: {why}"),
      Unkept::Unwritten(why) => write!(to, "writing down what the radio is doing: {why}"),
    }
  }
}

fn write_unpowered(to: &mut fmt::Formatter<'_>, power: Power, why: &Error) -> fmt::Result {
  match power {
    Power::On => write!(to, "bluez would not turn the radio back on: {why}"),
    Power::Off => write!(to, "bluez would not turn the radio off: {why}"),
  }
}

impl std::error::Error for Unkept {}

pub fn shown(objects: &Objects) -> Result<Radio, Never> {
  let Ok(power) = objects.power();

  Ok(match power {
    Power::On => Radio::On,
    Power::Off => Radio::Off,
  })
}

pub fn putting_back(before: Option<Radio>, now: Radio) -> Result<Option<Power>, Never> {
  Ok(match (before, now) {
    (Some(Radio::On), Radio::Off) => Some(Power::On),
    (Some(Radio::On), Radio::On) | (Some(Radio::Off), _) | (None, _) => None,
  })
}

pub fn beside(runtime: &Path) -> Result<PathBuf, Never> {
  Ok(runtime.join(NAMED))
}

fn reached(connector: &mut impl Connector) -> Result<Bus, Unkept> {
  match Bus::system().run(connector) {
    Ok(bus) => Ok(bus),
    Err(why) => Err(Unkept::Unreached(why)),
  }
}

fn asked(bus: &mut Bus) -> Result<Objects, Unkept> {
  let Ok(asking) = objects::managed();

  let answer = match Bus::call(&asking).run(bus) {
    Ok(answer) => answer,
    Err(why) => return Err(Unkept::Unreached(why)),
  };

  match &answer.fault {
    Some(_refused) => {
      let Ok(refusal) = Error::of(&answer);

      Err(Unkept::Unasked(refusal))
    }
    None => {
      let Ok(read) = objects::read(&answer);

      Ok(read)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn query_radio<Dependency: Connector>() -> impl Effect<Radio, Unkept, Dependency> {
  |connector: &mut Dependency| {
    let mut bus = reached(connector)?;
    let read = asked(&mut bus)?;

    let Ok(radio) = shown(&read);
    Ok(radio)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn power_radio<Dependency: Connector>(power: Power) -> impl Effect<(), Unkept, Dependency> {
  move |connector: &mut Dependency| change_power(power, connector)
}

fn change_power(power: Power, connector: &mut impl Connector) -> Result<(), Unkept> {
  let mut bus = reached(connector)?;
  let read = asked(&mut bus)?;

  power_adapters(&mut bus, &read.adapters, power)
}

fn power_adapters(
  bus: &mut Bus,
  adapters: &[adapter::Adapter],
  power: Power,
) -> Result<(), Unkept> {
  for radio in adapters {
    let powered = power_one(bus, radio, power);

    let () = powered?;
  }

  Ok(())
}

fn power_one(bus: &mut Bus, radio: &adapter::Adapter, power: Power) -> Result<(), Unkept> {
  let Ok(powering) = adapter::power(ObjectPath(&radio.path), power);
  let called = Bus::call(&powering).run(bus);

  match called {
    Ok(answer) => match &answer.fault {
      Some(_refused) => {
        let Ok(why) = Error::of(&answer);

        Err(Unkept::Unpowered { power, why })
      }
      None => Ok(()),
    },
    Err(why) => Err(Unkept::Unreached(why)),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn remember<Dependency: FileSystem + Writer>(
  runtime: &Path,
  radio: Radio,
) -> impl Effect<(), Unkept, Dependency> {
  move |files: &mut Dependency| save(runtime, radio, files)
}

fn save(
  runtime: &Path,
  radio: Radio,
  files: &mut (impl FileSystem + Writer),
) -> Result<(), Unkept> {
  let Ok(at) = beside(runtime);
  let Ok(word) = radio.word();

  match filesystem::create_folders(runtime).run(files) {
    Ok(()) => {}
    Err(fault) => return Err(Unkept::Unwritten(fault.to_string())),
  }

  match console_operating_system_atomic_writes::whole(&at, word.as_bytes()).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => Err(Unkept::Unwritten(fault.to_string())),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load_saved<Dependency: Reader>(
  runtime: &Path,
) -> impl Effect<Option<Radio>, Unkept, Dependency> {
  move |files: &mut Dependency| read_saved(runtime, files)
}

fn read_saved(runtime: &Path, files: &mut impl Reader) -> Result<Option<Radio>, Unkept> {
  let Ok(at) = beside(runtime);
  let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);

  match held {
    console_operating_system_atomic_writes::Stored::Absent => Ok(None),
    console_operating_system_atomic_writes::Stored::Failed(why) => Err(Unkept::Read(why)),
    console_operating_system_atomic_writes::Stored::Text(said) => {
      let Ok(radio) = Radio::of_word(&said);

      Ok(radio)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn forget<Dependency: FileSystem>(runtime: &Path) -> impl Effect<(), Unkept, Dependency> {
  move |files: &mut Dependency| remove_saved(runtime, files)
}

fn remove_saved(runtime: &Path, files: &mut impl FileSystem) -> Result<(), Unkept> {
  let Ok(at) = beside(runtime);

  match filesystem::remove_file(&at).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(Unkept::Read(fault.to_string()))
      }
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use console_bluetooth_client::adapter::{Adapter, Discovery};

  fn radios(powers: &[Power]) -> Result<Objects, Never> {
    let adapters = (0_u8..)
      .zip(powers)
      .map(|(number, power)| Adapter {
        path: format!("/org/bluez/hci{number}"),
        power: *power,
        discovery: Discovery::NotSearching,
      })
      .collect();

    Ok(Objects {
      adapters,
      devices: Vec::new(),
    })
  }

  #[test]
  fn the_radio_is_on_when_bluez_says_a_radio_is_powered() {
    let Ok(on) = radios(&[Power::On]);
    let Ok(off) = radios(&[Power::Off]);
    let Ok(either) = radios(&[Power::Off, Power::On]);
    let Ok(none) = radios(&[]);

    assert_eq!(shown(&on), Ok(Radio::On));
    assert_eq!(shown(&off), Ok(Radio::Off));
    assert_eq!(
      shown(&either),
      Ok(Radio::On),
      "a second radio switched on is a radio on"
    );
    assert_eq!(
      shown(&none),
      Ok(Radio::Off),
      "a machine with no radio is not a radio that is on"
    );
  }

  #[test]
  fn a_radio_steam_turned_off_comes_back_and_one_someone_turned_off_does_not() {
    assert_eq!(
      putting_back(Some(Radio::On), Radio::Off),
      Ok(Some(Power::On))
    );
    assert_eq!(
      putting_back(Some(Radio::Off), Radio::Off),
      Ok(None),
      "they turned it off"
    );
    assert_eq!(
      putting_back(Some(Radio::Off), Radio::On),
      Ok(None),
      "they turned it on there"
    );
    assert_eq!(
      putting_back(Some(Radio::On), Radio::On),
      Ok(None),
      "nothing took it"
    );
    assert_eq!(
      putting_back(None, Radio::Off),
      Ok(None),
      "a login is not a return"
    );
  }

  #[test]
  fn what_was_written_down_is_what_comes_back() -> Result<(), Box<dyn std::error::Error>> {
    let held = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("radio"),
    )?;

    assert_eq!(
      LocalFiles::run(load_saved(&held)),
      Ok(None),
      "nothing has been left here"
    );

    LocalFiles::run(remember(&held, Radio::On))?;

    assert_eq!(LocalFiles::run(load_saved(&held)), Ok(Some(Radio::On)));

    LocalFiles::run(forget(&held))?;

    assert_eq!(LocalFiles::run(load_saved(&held)), Ok(None));

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &held,
    ))?;
    Ok(())
  }
}
