//! What mode a file under `files/` is installed with, from where it goes and
//! how it begins. Nothing declares it: a path under a `bin` is run, a file
//! that opens with `#!` or an ELF header is run, and the rest is read. The
//! engine installs by this answer and the nested desktop stages by it, so it
//! is said once, here. Sudo expects its policy files to be mode 0440.

use console_core_never::Never;

enum SudoPolicy {
  PolicyFile,
  OtherFile,
}

impl From<bool> for SudoPolicy {
  fn from(policy_file: bool) -> Self {
    match policy_file {
      true => Self::PolicyFile,
      false => Self::OtherFile,
    }
  }
}

enum ExecutablePath {
  OnPath,
  Elsewhere,
}

impl From<bool> for ExecutablePath {
  fn from(on_path: bool) -> Self {
    match on_path {
      true => Self::OnPath,
      false => Self::Elsewhere,
    }
  }
}

pub fn of(live: &str, head: &[u8]) -> Result<u32, Never> {
  match SudoPolicy::from(live == "/etc/sudoers" || live.starts_with("/etc/sudoers.d/")) {
    SudoPolicy::PolicyFile => {
      return Ok(0o440);
    }
    SudoPolicy::OtherFile => {}
  }

  of_continued(live, head)
}

fn of_continued(live: &str, head: &[u8], ) -> Result<u32, Never> {
  Ok(
    match ExecutablePath::from(live.contains("/bin/") || live.contains("/sbin/")) {
      ExecutablePath::OnPath => 0o755,
      ExecutablePath::Elsewhere => match head {
        [b'#', b'!', ..] => 0o755,
        [0x7f, b'E', b'L', b'F', ..] => 0o755,
        _ => 0o644,
      },
    },
  )
}

#[cfg(test)]
mod tests {
  #[test]
  fn anything_in_a_bin_directory_is_meant_to_be_run() {
    assert_eq!(super::of("/usr/local/bin/console", b"any"), Ok(0o755));
    assert_eq!(super::of("/usr/sbin/thing", b""), Ok(0o755));
  }

  #[test]
  fn a_script_and_a_compiled_program_are_both_meant_to_be_run() {
    assert_eq!(super::of("/etc/thing", b"#!/bin/sh"), Ok(0o755));
    assert_eq!(super::of("/etc/thing", b"\x7fELF\x02"), Ok(0o755));
  }

  #[test]
  fn a_compiled_program_is_read_past_its_first_two_bytes() {
    assert_eq!(super::of("/etc/thing", b"\x7fELF"), Ok(0o755));
    assert_eq!(super::of("/etc/thing", b"\x7fEL"), Ok(0o644));
  }

  #[test]
  fn everything_else_is_only_read() {
    assert_eq!(
      super::of("/etc/systemd/user/console.target", b"[Uni"),
      Ok(0o644)
    );
    assert_eq!(
      super::of("/home/@user@/.config/kdeglobals", b"[Col"),
      Ok(0o644)
    );
  }

  #[test]
  fn sudo_policy_uses_sudos_permissions() {
    assert_eq!(
      super::of("/etc/sudoers.d/console-update-pattern", b"# rule"),
      Ok(0o440)
    );
  }
}
