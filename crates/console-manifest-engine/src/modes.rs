//! What mode a file under `files/` is installed with, from where it goes and
//! how it begins. Nothing declares it: a path under a `bin` is run, a file
//! that opens with `#!` or an ELF header is run, and the rest is read. The
//! engine installs by this answer and the nested desktop stages by it, so it
//! is said once, here. Sudo expects its policy files to be mode 0440.

use console_core_never::Never;
use console_manifest_migrations::USER;
use std::path::Path;

pub fn owner_of(live: impl AsRef<Path>, user: &str) -> Result<String, Never> {
  for name in [USER, user] {
    let home = format!("/home/{name}/");
    let inside = match live.as_ref().strip_prefix(home) {
      Ok(inside) => inside,
      Err(_elsewhere) => continue,
    };

    match inside.components().next() {
      Some(_) => return Ok(user.to_owned()),
      None => {}
    }
  }

  Ok("root".to_owned())
}

pub fn of(live: &str, head: &[u8]) -> Result<u32, Never> {
  match (live, live.strip_prefix("/etc/sudoers.d/")) {
    ("/etc/sudoers", _) | (_, Some(_)) => return Ok(0o440),
    (_, None) => {}
  }

  Ok(match (live.find("/bin/"), live.find("/sbin/"), head) {
    (Some(_), _, _)
    | (_, Some(_), _)
    | (_, _, [b'#', b'!', ..] | [0x7f, b'E', b'L', b'F', ..]) => 0o755,
    (None, None, _) => 0o644,
  })
}

#[cfg(test)]
mod tests {
  #[test]
  fn home_itself_stays_root_owned() {
    for path in ["/home/ada", "/home/@user@/", "/home/adam/file"] {
      assert_eq!(super::owner_of(path, "ada"), Ok("root".to_owned()));
    }
  }

  #[test]
  fn ownership_does_not_depend_on_the_encoding_of_the_filename() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let path = OsStr::from_bytes(b"/home/ada/\xff");
    assert_eq!(super::owner_of(path, "ada"), Ok("ada".to_owned()));
  }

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
    assert_eq!(super::of("/etc/sudoers", b"#!"), Ok(0o440));
    assert_eq!(super::of("/etc/sudoers.d/bin/tool", b"#!"), Ok(0o440));
    assert_eq!(super::of("/etc/sudoers.d.old/tool", b"#!"), Ok(0o755));
    assert_eq!(
      super::of("/etc/sudoers.d/console-update-pattern", b"# rule"),
      Ok(0o440)
    );
  }
}
