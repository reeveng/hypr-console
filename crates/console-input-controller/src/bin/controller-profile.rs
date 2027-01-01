//! Switch the Legion Go controller between desktop and gamepad behavior.
//!
//! Everything it decides is in `console_input_controller::profile`, where sixty
//! seconds of waiting for a bus can be pressed in no time at all. What is here
//! is what that program cannot say: how many touchpads this machine has and
//! what the driver called them, and whether there is a pad on this machine at
//! all. The second is read off the kernel's own list of devices and handed in
//! as a word, because a list that cannot be read is not a machine without a
//! pad -- so a kernel that says nothing is taken to have one, and the wait
//! happens as it always did.

use std::path::PathBuf;
use std::process::ExitCode;

use console_core_arguments::read_with;
use console_core_computer_concepts::Membership;
use console_core_never::Never;
use console_input_controller::profile::{
  Buzz, COMMAND, Profile, ProfileEffect, ProfileName, Switch,
};
use console_input_gamepad::devices::Has;
use console_input_gamepad::front;
use console_operating_system::program_runtime::{Clock, Interpreter};
use console_program_contract::Event;

const HID: &str = "/sys/bus/hid/devices";

struct Buzzing;

impl Interpreter for Buzzing {
  type Event = Never;
  type Effect = ProfileEffect;
  type Error = Never;

  fn interpret(
    &mut self,
    acts: &ProfileEffect,
    _clock: &Clock,
  ) -> Result<Vec<Event<Never>>, Never> {
    match acts {
      ProfileEffect::Buzzing(buzz) => {
        let Ok(()) = buzzed(*buzz);
      }
    }

    Ok(Vec::new())
  }
}

fn buzzed(buzz: Buzz) -> Result<(), Never> {
  let Ok(written) = buzz.written();

  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(HID),
  ) {
    Ok(devices) => buzzed_devices(devices, written),
    Err(_no_hid_devices) => Ok(()),
  }
}

fn buzzed_devices(
  devices: console_operating_system_atomic_writes::filesystem::ReadDir,
  written: &str,
) -> Result<(), Never> {
  for device in devices.flatten() {
    let Ok(()) = one_touchpad(&device, written);
  }

  Ok(())
}

fn one_touchpad(
  device: &console_operating_system_atomic_writes::filesystem::DirectoryEntry,
  written: &str,
) -> Result<(), Never> {
  let at: PathBuf = device.path().join("touchpad/vibration_enabled");
  let opened = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_kernel_attribute(&at),
  );

  match opened {
    Ok(knob) => wrote(knob, written, &at),
    Err(fault) => report_open(&at, fault),
  }
}

fn wrote(mut knob: std::fs::File, written: &str, at: &PathBuf) -> Result<(), Never> {
  match std::io::Write::write_all(&mut knob, written.as_bytes()) {
    Ok(()) => {}
    Err(fault) => eprintln!("controller-profile: {}: {fault}", at.display()),
  }

  Ok(())
}

fn report_open(at: &PathBuf, fault: std::io::Error) -> Result<(), Never> {
  use std::io::ErrorKind;
  let absent = [ErrorKind::NotFound, ErrorKind::IsADirectory];

  match Membership::from(absent.contains(&fault.kind())) {
    Membership::Included => Ok(()),
    Membership::Excluded => {
      eprintln!("controller-profile: {}: {fault}", at.display());
      Ok(())
    }
  }
}

fn listed() -> Result<String, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(front::DEVICES),
    ) {
      Ok(said) => said,

      Err(fault) => {
        eprintln!("controller-profile: {}: {fault}", front::DEVICES);
        String::new()
      }
    },
  )
}

fn pad() -> Result<Has, Never> {
  let Ok(listed) = listed();
  let Ok(pad) = front::pad(&listed);

  Ok(match pad {
    Some(Has::No) => Has::No,
    Some(Has::Yes) | None => Has::Yes,
  })
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let line = match read_with::<ProfileName, String>(&COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(pad) = pad();
  let Ok(switch) = console_device_preferences::LocalDefaults::run(Switch::of(&line, pad));
  use console_operating_system::Effect;

  let Ok(code) =
    console_operating_system::program_runtime::run::<Profile, Buzzing>(COMMAND.name, &switch)
      .provide(Buzzing)
      .run(&mut ());

  code
}
