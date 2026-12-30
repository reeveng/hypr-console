//! The selected CPU determines which executable the loader can embed.

#[path = "../native_target.rs"]
mod native_target;

use native_target::NativeTarget;
use std::io;

#[test]
fn the_compiler_and_loader_use_one_machine() -> io::Result<()> {
  let target = NativeTarget::select("x86_64-unknown-uefi")?;
  assert_eq!(target.triple, "x86_64-unknown-uefi");
  target.check_header(b"PE\0\0\x64\x86")?;
  assert!(
    matches!(target.check_header(b"PE\0\0\x64\xaa"), Err(error) if error.kind() == io::ErrorKind::InvalidData)
  );
  assert!(
    matches!(target.check_header(b"PE\0\0"), Err(error) if error.kind() == io::ErrorKind::InvalidData)
  );
  assert!(
    matches!(target.check_header(b"XX\0\0\x64\x86"), Err(error) if error.kind() == io::ErrorKind::InvalidData)
  );
  Ok(())
}

#[test]
fn a_missing_cpu_implementation_cannot_fall_back_to_the_host() {
  for target in ["aarch64-unknown-uefi", "x86_64-unknown-linux-gnu", ""] {
    assert!(
      matches!(NativeTarget::select(target), Err(error) if error.kind() == io::ErrorKind::Unsupported)
    );
  }
}
