use std::io;

pub(super) fn fill(bytes: &mut [u8]) -> io::Result<()> {
  unsafe extern "C" {
    fn CCRandomGenerateBytes(buffer: *mut u8, length: usize) -> i32;
  }

  // SAFETY: libSystem writes at most the length of this exclusive slice.
  let status = unsafe { CCRandomGenerateBytes(bytes.as_mut_ptr(), bytes.len()) };
  match status {
    0 => Ok(()),
    _ => Err(io::Error::other(format!(
      "CCRandomGenerateBytes failed ({status})"
    ))),
  }
}
