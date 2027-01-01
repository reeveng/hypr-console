//! Group just the interactive runner and its future children. QEMU, its
//! vCPU and the viewer share one fair CPU weight. Builds run beforehand.
//! The user manager removes the scope when the last process exits.
use super::{Duration, Never, Stdio, command_status};
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_waiting::{Schedule, clock::LiveClock, until_some};
use std::process::Command;

fn request(pid: u32) -> Result<Command, Never> {
  let Ok(mut command) = console_bus_freedesktop::cli::command([
    "--user",
    "--quiet",
    "--timeout=1s",
    "call",
    "org.freedesktop.systemd1",
    "/org/freedesktop/systemd1",
    "org.freedesktop.systemd1.Manager",
    "StartTransientUnit",
    "ssa(sv)a(sa(sv))",
    &format!("consoleos-ui-{pid}.scope"),
    "fail",
    "2",
    "CPUWeight",
    "t",
    "400",
    "PIDs",
    "au",
    "1",
    &pid.to_string(),
    "0",
  ]);
  command
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  Ok(command)
}

#[doc = "StartTransientUnit only acknowledges queueing. Wait for the move before QEMU inherits the runner's cgroup."]
fn joined(pid: u32) -> Result<Option<()>, Never> {
  let suffix = format!("/consoleos-ui-{pid}.scope");
  let path = format!("/proc/{pid}/cgroup");
  let Ok(schedule) = Schedule::asking_every(Duration::from_millis(250), Duration::from_millis(2));
  LiveClock::run(until_some(schedule, || {
    let read = console_operating_system_atomic_writes::filesystem::read_text(&path);
    let groups = super::LocalFiles::run(read);
    Ok(
      groups
        .is_ok_and(|text| text.lines().any(|line| line.ends_with(&suffix)))
        .then_some(()),
    )
  }))
}

pub(super) fn interactive() -> Result<(), Never> {
  let Ok(preference) = LocalPlaces.variable_text("CONSOLEOS_SCHEDULING");

  match preference.as_deref() {
    Some("inherit") => {
      println!("ConsoleOS using inherited CPU scheduling");
      Ok(())
    }
    Some(_) | None => request_scope(),
  }
}

fn request_scope() -> Result<(), Never> {
  let pid = std::process::id();
  let Ok(mut command) = request(pid);
  let result =
    console_operating_system_processes::Effect::run(command_status(Duration::from_secs(2)), &mut command);

  match result.map(|status| status.code()) {
    Ok(Some(0)) => match joined(pid) {
      Ok(Some(())) => println!("ConsoleOS interactive CPU weight 400"),
      Ok(None) => println!("ConsoleOS could not verify CPU scope membership"),
    },
    Ok(Some(_) | None) => {
      println!("ConsoleOS user scope unavailable, using inherited CPU scheduling")
    }
    Err(fault) => {
      println!("ConsoleOS using inherited CPU scheduling after scope request failed: {fault}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn isolate_only_the_runner_without_replacing_an_existing_scope() {
    let Ok(command) = request(512);
    let args: Vec<_> = command.get_args().flat_map(|arg| arg.to_str()).collect();
    assert!(args.starts_with(&["--user", "--quiet", "--timeout=1s", "call"]));
    assert!(args.ends_with(&[
      "consoleos-ui-512.scope",
      "fail",
      "2",
      "CPUWeight",
      "t",
      "400",
      "PIDs",
      "au",
      "1",
      "512",
      "0"
    ]));
  }
}
