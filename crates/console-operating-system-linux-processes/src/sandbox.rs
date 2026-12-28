//! Build the namespace before executing app code. No host home, runtime
//! directory, session bus, display, agent sockets or inherited environment.
//! Offline commands keep per-process files and descriptor links while hiding host hardware and boot identity.

use console_core_external_programs::Program;
use console_core_never::Never;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Isolation {
  Offline,
  Browser,
}

impl Isolation {
  pub fn command(self) -> Result<Command, Never> {
    let Ok(mut command) = Program::Bubblewrap.command_from(Path::new("/usr/bin"));

    #[cfg_attr(
      dylint_lib = "explicit085_no_shared_temporary",
      expect(
        explicit085_no_shared_temporary,
        reason = "These are private tmpfs mount points in the new bubblewrap namespace. No host files are opened here."
      )
    )]
    command.env_clear().current_dir("/").args([
      "--unshare-all",
      "--new-session",
      "--die-with-parent",
      "--cap-drop",
      "ALL",
      "--clearenv",
      "--setenv",
      console_core_places::HOME,
      "/home/app",
      "--setenv",
      "PATH",
      "/usr/bin:/bin",
      "--setenv",
      "LANG",
      "C.UTF-8",
      "--setenv",
      "TZ",
      "UTC",
      "--dir",
      "/home/app",
      "--proc",
      "/proc",
      "--dev",
      "/dev",
      "--tmpfs",
      "/tmp",
      "--tmpfs",
      "/dev/shm",
      "--ro-bind",
      "/usr",
      "/usr",
    ]);

    for path in [
      "/bin",
      "/lib",
      "/lib64",
      "/sbin",
      "/nix/store",
      "/etc/ld.so.cache",
    ] {
      command.args(["--ro-bind-try", path, path]);
    }

    match self {
      Self::Offline => {
        let Ok(()) = restrict_host_identity(&mut command);
      }
      Self::Browser => {
        command.args(["--share-net", "--chdir", "/home/app"]);

        for path in [
          "/etc/resolv.conf",
          "/etc/hosts",
          "/etc/nsswitch.conf",
          "/etc/ssl/certs",
          "/etc/ca-certificates",
          "/etc/fonts",
          "/etc/pki/tls/certs",
          "/usr/share/fonts",
          "/var/cache/fontconfig",
        ] {
          command.args(["--ro-bind-try", path, path]);
        }
      }
    }

    Ok(command)
  }
}

fn restrict_host_identity(command: &mut Command) -> Result<(), Never> {
  command.args(["--hostname", "app"]);

  for path in [
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/devices",
    "/proc/partitions",
    "/proc/diskstats",
    "/proc/modules",
    "/proc/stat",
    "/proc/uptime",
    "/proc/version",
    "/proc/sys/kernel/random/boot_id",
  ] {
    command.args(["--ro-bind", "/dev/null", path]);
  }

  for directory in ["/proc/bus", "/proc/driver"] {
    command.args(["--tmpfs", directory, "--remount-ro", directory]);
  }

  command.args([
    "--unshare-user",
    "--disable-userns",
    "--setenv",
    "TERM",
    "xterm-256color",
  ]);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn restricted_apps_hide_host_identifiers_even_before_network_is_granted() {
    let Ok(command) = Isolation::Offline.command();
    let args: Vec<_> = command.get_args().flat_map(|arg| arg.to_str()).collect();
    assert!(args.windows(2).any(|pair| pair == ["--hostname", "app"]));

    for path in [
      "/proc/cpuinfo",
      "/proc/meminfo",
      "/proc/sys/kernel/random/boot_id",
    ] {
      assert!(
        args
          .windows(3)
          .any(|mount| mount == ["--ro-bind", "/dev/null", path])
      );
    }

    assert!(!args.contains(&"--share-net"));
  }

  #[test]
  #[ignore = "requires Bubblewrap and unprivileged user namespaces"]
  fn restricted_procfs_hides_hardware_and_keeps_descriptor_access() -> std::io::Result<()> {
    use console_core_external_programs::{LocalPrograms, Programs};

    let Ok(mut command) = Isolation::Offline.command();
    command.args(["--", "/bin/sh", "-ec", r#"
      test -d /proc/self/fd
      test "$(cat /proc/sys/kernel/hostname)" = app
      for file in cpuinfo meminfo devices partitions diskstats modules stat uptime version sys/kernel/random/boot_id
      do
        test -z "$(cat "/proc/$file" 2>/dev/null || true)"
      done
      test ! -e /proc/bus/pci
      test ! -e /proc/driver/rtc
    "#]);
    let output = LocalPrograms.capture(&mut command)?;
    let stderr = String::from_utf8(output.stderr).map_err(std::io::Error::other)?;
    assert!(output.status.success(), "{}", stderr);
    Ok(())
  }

  #[test]
  fn renderers_cannot_read_host_account_databases_or_inherit_the_session() {
    let Ok(command) = Isolation::Browser.command();
    let args: Vec<_> = command.get_args().flat_map(|arg| arg.to_str()).collect();
    assert!(args.contains(&"--clearenv"));

    for private in [
      "/etc/passwd",
      "/etc/group",
      "/etc/machine-id",
      "/run/user",
      "/home",
    ] {
      assert!(!args.contains(&private));
    }

    assert!(args.contains(&"/etc/resolv.conf"));
  }
}
