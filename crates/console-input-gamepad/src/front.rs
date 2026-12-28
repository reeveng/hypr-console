//! What the front of this machine actually is, asked of the machine.
//!
//! `wanted` is what the desktop binds. This is the other half: what the thing
//! in someone's hands can actually send. The two are compared at install
//! time, and where they differ the answer is a notification rather than a failure --
//! a desktop that refuses to install on a device missing one paddle is worse
//! than one that installs and says which promise it cannot keep.
//!
//! InputPlumber is the only thing that can answer. Half of what this device
//! sends never appears in `/dev/input` at all: the paddles, the Legion buttons
//! and the button with a keyboard on it are read off hidraw by the driver
//! `50-legion_go.yaml` selects, and it selects it by the DMI of this machine.
//! So enumerating input devices would say a Legion Go has no paddles, which is
//! both wrong and the exact mistake this module exists to avoid. The composite
//! device is asked instead, and it answers in the same words the profiles are
//! written in:
//!
//! ```text
//! as 41 "Gamepad:Button:South" "Gamepad:Button:LeftPaddle1" "Gyroscope:Center" ...
//! ```
//!
//! There is one question the other way round, and `pad` is it: whether this
//! machine has a pad at all. The bus cannot answer that one, because a machine
//! with no pad has no composite device for InputPlumber to build and nothing
//! for a caller to ask -- so a program that asks anyway waits out its whole
//! patience for an answer that was never coming. The kernel's list says it
//! before any bus is up, by the bits udev reads for the same word:
//! `BTN_JOYSTICK` through `BTN_THUMBR`, which is `0x120` to `0x13f` and so the
//! top half of the fifth word of a key bitmap counted from the low end. That is
//! a question about whether a thing is there rather than about what it can
//! send, which is why it is not the mistake above.
//!
//! Nothing here opens a bus or reads a file. What was said is handed in, so
//! every rule can be asked of a machine that is not in the room -- including
//! the machine this desktop has never run on, which is the one that matters.

use console_bus::cli;
use console_bus::messages::{Message, Value, Whom};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_program_contract::Command;

use crate::devices::Has;
use std::collections::BTreeSet;

pub const BUS: &str = "org.shadowblip.InputPlumber";
pub const OBJECT: &str = "/org/shadowblip/InputPlumber/CompositeDevice0";
pub const INTERFACE: &str = "org.shadowblip.Input.CompositeDevice";
const SEND_CHORD: &str = "SendButtonChord";
const SOURCE_DEVICES: &str = "SourceDevicePaths";

fn property(property: &str) -> Result<[&str; 6], Never> {
  Ok(["--system", "get-property", BUS, OBJECT, INTERFACE, property])
}

fn bus_call(method: &str) -> Result<[&str; 6], Never> {
  Ok(["--system", "call", BUS, OBJECT, INTERFACE, method])
}

fn property_command(property_name: &'static str) -> Result<Vec<&'static str>, Never> {
  let Ok(words) = property(property_name);

  cli::arguments(words)
}

pub fn capabilities_command() -> Result<Vec<&'static str>, Never> {
  property_command("Capabilities")
}

pub fn profile_path_command() -> Result<Vec<&'static str>, Never> {
  property_command("ProfilePath")
}

pub fn profile_name_command() -> Result<Vec<&'static str>, Never> {
  property_command("ProfileName")
}

pub fn profile_name() -> Result<Command, Never> {
  let Ok(words) = property("ProfileName");

  cli::effect(&words)
}

fn load_profile_arguments(path: &str) -> Result<[&str; 8], Never> {
  let Ok([scope, call, bus, object, interface, method]) = bus_call("LoadProfilePath");

  Ok([scope, call, bus, object, interface, method, "s", path])
}

pub fn load_profile_command(path: &str) -> Result<Vec<String>, Never> {
  let Ok(words) = load_profile_arguments(path);

  cli::owned_arguments(words)
}

pub fn load_profile(path: &str) -> Result<Command, Never> {
  let Ok(words) = load_profile_arguments(path);

  cli::effect(&words)
}

fn chord_words(capabilities: &[impl AsRef<str>]) -> Result<Vec<String>, Never> {
  let Ok(call) = bus_call(SEND_CHORD);

  Ok(
    call
      .into_iter()
      .map(str::to_owned)
      .chain(["as".to_owned(), capabilities.len().to_string()])
      .chain(capabilities.iter().map(|name| name.as_ref().to_owned()))
      .collect(),
  )
}

pub fn chord_arguments(capabilities: &[impl AsRef<str>]) -> Result<Vec<String>, Never> {
  let Ok(words) = chord_words(capabilities);

  cli::owned_arguments(words)
}

pub fn chord_command(capabilities: &[impl AsRef<str>]) -> Result<std::process::Command, Never> {
  let Ok(words) = chord_words(capabilities);

  cli::command(words)
}

pub fn chord_message(capabilities: &[impl AsRef<str>]) -> Result<Message, Never> {
  let Ok(request) = Message::call(&Whom {
    to: BUS,
    at: OBJECT,
    on: INTERFACE,
    calling: SEND_CHORD,
  });
  let words = capabilities
    .iter()
    .map(|name| Value::Word(name.as_ref().to_owned()))
    .collect();
  request.carrying("as", vec![Value::List(words)])
}

pub fn event_arguments() -> Result<Vec<String>, Never> {
  let Ok([scope, call, bus, object, interface, method]) = bus_call("SendEvent");

  cli::owned_arguments([scope, call, bus, object, interface, method, "sv"])
}

pub fn composite_devices() -> Result<std::process::Command, Never> {
  cli::command(["--system", "--list", "tree", BUS])
}

pub fn source_devices(object: &str) -> Result<std::process::Command, Never> {
  cli::command([
    "--system",
    "--json=short",
    "get-property",
    BUS,
    object,
    INTERFACE,
    SOURCE_DEVICES,
  ])
}

pub fn source_device_paths(object: &str) -> Result<Message, Never> {
  let Ok(request) = Message::call(&Whom {
    to: BUS,
    at: object,
    on: "org.freedesktop.DBus.Properties",
    calling: "Get",
  });
  request.carrying(
    "ss",
    vec![
      Value::Word(INTERFACE.to_owned()),
      Value::Word(SOURCE_DEVICES.to_owned()),
    ],
  )
}

pub fn quoted_string(said: &str) -> Result<Option<&str>, Never> {
  let quoted = said
    .split_once('"')
    .and_then(|(_, rest)| rest.split_once('"'))
    .map(|(value, _)| value);

  Ok(quoted)
}

pub fn one_said(said: &str) -> Result<Option<String>, Never> {
  let Ok(quoted) = quoted_string(said);

  Ok(quoted.reject(|value| value.is_empty()).map(str::to_owned))
}

pub const DEVICES: &str = "/proc/bus/input/devices";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
  pub capabilities: Option<BTreeSet<String>>,
  pub touchscreen: Option<Has>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read<'a> {
  pub said: &'a str,
  pub devices: &'a str,
}

impl Front {
  pub fn of(read: Read<'_>) -> Result<Self, Never> {
    let capabilities = capabilities(read.said)?;

    let touchscreen = touchscreen(read.devices)?;

    Ok(Front {
      capabilities,
      touchscreen,
    })
  }

  pub fn can_send(&self, button: &str) -> Result<Has, Never> {
    let has = match &self.capabilities {
      Some(has) => has,
      None => return Ok(Has::Yes),
    };

    let capability = crate::vocabulary::capability_of(button)?;

    Ok(Has::from(has.contains(&capability)))
  }

  pub fn missing_buttons<'a>(&self, buttons: &[&'a str]) -> Result<Vec<&'a str>, Never> {
    match Capabilities::from(self.capabilities.is_some()) {
      Capabilities::Available => {}
      Capabilities::Unreported => return Ok(Vec::new()),
    }

    self.missing_buttons_button(buttons)
  }

  fn missing_buttons_button<'a>(&self, buttons: &[&'a str]) -> Result<Vec<&'a str>, Never> {
    let mut missing = Vec::new();

    for button in buttons.iter().copied() {
      let has = self.can_send(button)?;

      match has {
        Has::No => missing.push(button),
        Has::Yes => {}
      }
    }

    Ok(missing)
  }

  pub fn spare(&self, bound: &[&str]) -> Result<Vec<String>, Never> {
    let has = match &self.capabilities {
      Some(has) => has,
      None => return Ok(Vec::new()),
    };

    let mut taken: BTreeSet<String> = BTreeSet::new();

    for button in bound {
      let capability = crate::vocabulary::capability_of(button)?;

      taken.insert(capability);
    }

    Ok(
      has
        .iter()
        .reject(|said| !said.starts_with(crate::vocabulary::BUTTON))
        .reject(|said| taken.contains(said.as_str()))
        .cloned()
        .collect(),
    )
  }
}

pub fn capabilities(said: &str) -> Result<Option<BTreeSet<String>>, Never> {
  let found: BTreeSet<String> = said
    .split('"')
    .skip(1)
    .step_by(2)
    .reject(|said_2| said_2.trim().is_empty())
    .map(str::to_string)
    .collect();

  Ok(match found.len() {
    0 => None,
    1.. => Some(found),
  })
}

enum Probe {
  Readable,
  ReadError,
}

pub fn touchscreen(devices: &str) -> Result<Option<Has>, Never> {
  match devices.trim() {
    "" => return Ok(None),
    _listed => {}
  }

  let mut probe = Probe::Readable;

  for line in devices.lines() {
    let Ok(properties) = properties(line);

    match properties {
      Properties::Bits(bits) => match bits & DIRECT {
        DIRECT => return Ok(Some(Has::Yes)),
        _elsewhere => {}
      },
      Properties::ReadFailed => probe = Probe::ReadError,
      Properties::Elsewhere => {}
    }
  }

  absent_device(probe)
}

fn absent_device(probe: Probe) -> Result<Option<Has>, Never> {
  Ok(match probe {
    Probe::ReadError => None,
    Probe::Readable => Some(Has::No),
  })
}

const DIRECT: u64 = 1 << 1;

pub fn pad(devices: &str) -> Result<Option<Has>, Never> {
  match devices.trim() {
    "" => return Ok(None),
    _listed => {}
  }

  let mut probe = Probe::Readable;

  for line in devices.lines() {
    let Ok(buttons) = buttons(line);

    match buttons {
      Buttons::Bits(bits) => match bits & PAD {
        0 => {}
        _gamepad => return Ok(Some(Has::Yes)),
      },
      Buttons::ReadFailed => probe = Probe::ReadError,
      Buttons::Below | Buttons::Elsewhere => {}
    }
  }

  absent_device(probe)
}

const PAD: u64 = 0xffff_ffff_0000_0000;

const WORD: u32 = 4;

enum Buttons {
  Elsewhere,
  ReadFailed,
  Below,
  Bits(u64),
}

fn buttons(line: &str) -> Result<Buttons, Never> {
  let bitmap = match line.strip_prefix("B: KEY=") {
    Some(bitmap) => bitmap,
    None => return Ok(Buttons::Elsewhere),
  };

  let Ok(word_at) = console_core_number_conversion::index(WORD);

  let word = match bitmap.split_whitespace().rev().nth(word_at) {
    Some(word) => word,
    None => return Ok(Buttons::Below),
  };

  buttons_with_word(word)
}

fn buttons_with_word(word: &str) -> Result<Buttons, Never> {
  Ok(match u64::from_str_radix(word, 16) {
    Ok(bits) => Buttons::Bits(bits),
    Err(_not_hex) => Buttons::ReadFailed,
  })
}

enum Properties {
  Elsewhere,
  ReadFailed,
  Bits(u64),
}

fn properties(line: &str) -> Result<Properties, Never> {
  let hex = match line.strip_prefix("B: PROP=") {
    Some(hex) => hex,
    None => return Ok(Properties::Elsewhere),
  };

  Ok(match u64::from_str_radix(hex.trim(), 16) {
    Ok(bits) => Properties::Bits(bits),
    Err(_not_hex) => Properties::ReadFailed,
  })
}

enum Capabilities {
  Available,
  Unreported,
}

impl From<bool> for Capabilities {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Available,
      false => Self::Unreported,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const SAID: &str = r#"as 41 "Gamepad:Trigger:RightTouchpadForce" "Gyroscope:Center" "Gamepad:Button:DPadLeft" "Gamepad:Button:LeftPaddle1" "Gamepad:Button:QuickAccess" "Gamepad:Button:South" "Gamepad:Axis:LeftStick" "Gamepad:Button:RightPaddle3""#;

  const LISTED: &str = "\
N: Name=\"NVTK0603:00 0603:F001\"
P: Phys=i2c-NVTK0603:00
H: Handlers=event8 mouse2
B: PROP=2
B: EV=1b
B: ABS=673800001000003

N: Name=\"  Legion Controller  Touchpad\"
P: Phys=usb-0000:c2:00.3-3/input1
H: Handlers=event7 mouse1
B: PROP=0
B: EV=1b
B: ABS=10000000003
";

  #[test]
  fn a_chord_sends_the_capability_list_as_dbus_strings() {
    let keys = ["Gamepad:Button:South", "Gamepad:Button:East"];
    let Ok(request) = chord_message(&keys);

    assert_eq!(request.destination.as_deref(), Some(BUS));
    assert_eq!(request.path.as_deref(), Some(OBJECT));
    assert_eq!(request.interface.as_deref(), Some(INTERFACE));
    assert_eq!(request.member.as_deref(), Some(SEND_CHORD));
    assert_eq!(request.shape, "as");
    assert_eq!(
      request.values,
      [Value::List(
        keys.map(|key| Value::Word(key.to_owned())).to_vec()
      )]
    );
  }

  #[test]
  fn what_the_machine_said_is_read_as_what_it_has() -> Result<(), &'static str> {
    let Ok(front) = Front::of(Read {
      said: SAID,
      devices: LISTED,
    });
    let has = front.capabilities.ok_or("it answered nothing")?;

    assert!(has.contains("Gamepad:Button:LeftPaddle1"));
    assert!(has.contains("Gamepad:Axis:LeftStick"));
    assert_eq!(has.len(), 8);

    Ok(())
  }

  #[test]
  fn a_button_this_machine_cannot_send_is_the_one_that_comes_back() {
    let Ok(front) = Front::of(Read {
      said: SAID,
      devices: LISTED,
    });
    assert_eq!(
      front.missing_buttons(&["South", "RightPaddle1"]),
      Ok(vec!["RightPaddle1"])
    );
    assert_eq!(front.can_send("South"), Ok(Has::Yes));
    assert_eq!(front.can_send("RightPaddle1"), Ok(Has::No));
  }

  #[test]
  fn a_machine_that_could_not_be_asked_is_missing_nothing() {
    let Ok(quiet) = Front::of(Read {
      said: "",
      devices: "",
    });
    assert_eq!(quiet.capabilities, None);
    assert_eq!(quiet.touchscreen, None);
    assert_eq!(quiet.missing_buttons(&["South"]), Ok(Vec::new()));
    assert_eq!(quiet.spare(&[]), Ok(Vec::new()));
    assert_eq!(
      quiet.can_send("RightPaddle1"),
      Ok(Has::Yes),
      "a machine that said nothing has every button"
    );
  }

  #[test]
  fn a_button_nothing_is_bound_to_is_one_the_setup_screen_can_offer() {
    let Ok(front) = Front::of(Read {
      said: SAID,
      devices: LISTED,
    });
    let Ok(spare) = front.spare(&["South"]);
    assert!(
      spare.contains(&"Gamepad:Button:RightPaddle3".to_string()),
      "{spare:?}"
    );
    assert!(
      !spare.contains(&"Gamepad:Button:South".to_string()),
      "{spare:?}"
    );
    assert!(
      spare.iter().all(|said| said.starts_with("Gamepad:Button:")),
      "{spare:?}"
    );
  }

  #[test]
  fn a_screen_you_can_touch_is_told_from_a_touchpad_by_the_one_bit() {
    assert_eq!(touchscreen(LISTED), Ok(Some(Has::Yes)));
    let no_screen: String = LISTED
      .lines()
      .map(|line| line.replace("PROP=2", "PROP=0"))
      .collect::<Vec<_>>()
      .join("\n");
    assert_eq!(touchscreen(&no_screen), Ok(Some(Has::No)));
  }

  #[test]
  fn a_kernel_that_said_nothing_is_not_a_machine_without_a_screen() {
    assert_eq!(touchscreen(""), Ok(None));
  }

  const A_PAD: &str = "\
N: Name=\"Microsoft X-Box One Elite 2 pad\"
P: Phys=
H: Handlers=event14 js0
B: PROP=0
B: EV=20000b
B: KEY=ff 0 0 0 0 0 0 7cdb000000000000 0 8000000000 0 0
B: ABS=3003f
";

  #[test]
  fn a_machine_with_a_pad_is_told_from_one_without_by_the_buttons_only_a_pad_has() {
    assert_eq!(pad(A_PAD), Ok(Some(Has::Yes)));
    assert_eq!(pad(LISTED), Ok(Some(Has::No)));
  }

  #[test]
  fn a_keyboard_is_not_a_pad_however_many_keys_it_has() {
    let keys = "B: KEY=402000007 ff803078f800d001 feffffdfffcfffff fffffffffffffffe";

    assert_eq!(pad(keys), Ok(Some(Has::No)));
  }

  #[test]
  fn a_kernel_that_said_nothing_is_not_a_machine_without_a_pad() {
    assert_eq!(pad(""), Ok(None));
    assert_eq!(pad("B: KEY=nonsense 0 0 0 0"), Ok(None));
  }

  #[test]
  fn the_profile_the_pad_is_wearing_is_read_out_of_what_the_bus_said() {
    assert_eq!(
      one_said("s \"/etc/inputplumber/profiles/desktop.yaml\""),
      Ok(Some("/etc/inputplumber/profiles/desktop.yaml".to_string()))
    );
    assert_eq!(one_said(""), Ok(None));
    assert_eq!(one_said("s \"\""), Ok(None));
  }

  #[test]
  fn a_profile_is_read_again_by_the_path_it_is_at() {
    let Ok(asked) = load_profile_command("/etc/inputplumber/profiles/tabs.yaml");
    assert_eq!(asked.first().map(String::as_str), Some("busctl"));
    assert!(asked.contains(&"LoadProfilePath".to_string()));
    assert_eq!(
      asked.last().map(String::as_str),
      Some("/etc/inputplumber/profiles/tabs.yaml")
    );
  }

  #[test]
  fn the_question_is_the_one_the_daemon_answers() {
    let Ok(asking) = capabilities_command();

    assert_eq!(asking.first(), Some(&"busctl"));
    assert!(asking.contains(&"--system"));
    assert!(asking.contains(&"Capabilities"));
  }
}
