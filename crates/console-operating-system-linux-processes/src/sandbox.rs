//! Build the namespace before executing app code. No host home, runtime
//! directory, session bus, display, agent sockets or inherited environment.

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
        command.args([
          "--unshare-user",
          "--disable-userns",
          "--setenv",
          "TERM",
          "xterm-256color",
        ]);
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
          "/etc/passwd",
          "/etc/group",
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
