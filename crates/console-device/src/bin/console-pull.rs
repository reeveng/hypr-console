//! Take what was changed on the device back into this checkout.
//!
//! The device is named by `CONSOLE_HOST`, which `console-device-name` reads and
//! nothing else does. `pulling` may not read it because it is a
//! `console_core_state_machine::Machine` and a value arriving through the side of
//! one is a value no transcript can put a different answer in -- which is the
//! same reason `console-deploy` and `console-migrate` read it here too.

use std::process::ExitCode;

use console_device::pulling::{Named, Pull};
use console_operating_system_linux::program_runtime::Pure;

fn main() -> ExitCode {
  let host = match console_device_name::LocalDeviceName::run(console_device_name::device()) {
    Ok(host) => host,
    Err(fault) => {
      eprintln!("{fault}");

      return ExitCode::FAILURE;
    }
  };

  let Ok(named) = Named::of(Some(&host));
  let Ok(code) = console_operating_system_linux::Effect::run(
    console_operating_system_linux::program_runtime::run::<Pull, Pure>("console-pull", &named),
    &mut Pure,
  );

  code
}
