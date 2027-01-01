//! A sealed keymap descriptor is passed to `zwp_virtual_keyboard_v1_keymap`.
//! The compositor maps the file and expects a NUL after the xkb source.

use std::io;
use std::os::fd::OwnedFd;

use console_core_interprocess_communication::shared_memory::{
  SealedMemory, SealedMemoryProvider, sealed_bytes,
};
use console_core_time::Effect;

#[must_use = "this effect does nothing until it is run"]
pub fn keymap_file<Dependency: SealedMemoryProvider>(
  text: &str,
) -> impl Effect<(OwnedFd, u64), io::Error, Dependency> {
  move |memory: &mut Dependency| {
    let chunks = [text.as_bytes(), &[0]];
    let SealedMemory { file, length } =
      sealed_bytes("console-keyboard-keymap", &chunks).run(memory)?;

    Ok((OwnedFd::from(file), length))
  }
}

#[cfg(test)]
mod tests {
  use std::fs::File;
  use std::os::unix::fs::FileExt;

  use console_operating_system::shared_memory::LocalMemory;
  use console_operating_system::wayland::memory::Shared;

  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_keymap_is_written_and_reads_back_with_its_terminator() -> Result<(), Failure> {
    let text = "xkb_keymap { }";
    let (held, long) = LocalMemory::run(keymap_file(text))?;
    let file = File::from(held);
    let mut bytes = [0; 15];

    file.read_exact_at(&mut bytes, 0)?;

    assert_eq!(long, 15);
    assert_eq!(
      bytes.strip_suffix(&[0]),
      Some(text.as_bytes()),
      "the compositor reads to the length and wants a nul"
    );

    Ok(())
  }

  #[test]
  fn a_keymap_that_has_been_handed_over_cannot_be_rewritten() -> Result<(), Failure> {
    let (held, _long) = LocalMemory::run(keymap_file("xkb_keymap { }"))?;
    let file = File::from(held);
    let refused = file.write_all_at(b"bad", 0);

    assert!(
      matches!(refused, Err(fault) if fault.kind() == io::ErrorKind::PermissionDenied),
      "a sealed keymap was writable again"
    );

    Ok(())
  }

  #[test]
  fn a_frame_cannot_be_grown_or_shrunk() -> Result<(), Failure> {
    let shared =
      console_operating_system::wayland::memory::LocalSharedMemory::run(Shared::of(64))?;
    let Ok(held) = shared.descriptor();
    use console_operating_system_atomic_writes::{filesystem::set_file_length, run_shared};
    let owned = held.try_clone_to_owned()?;
    let file = File::from(owned);
    let shrunk = run_shared(set_file_length(32), &file);
    let grown = run_shared(set_file_length(128), &file);

    assert_eq!(
      shrunk.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied),
      "the frame shrank while the compositor was reading it"
    );
    assert_eq!(
      grown.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );

    Ok(())
  }
}
