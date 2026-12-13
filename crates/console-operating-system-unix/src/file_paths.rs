//! Convert native Unix paths to and from the bytes carried by program effects.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use console_core_never::Never;
use console_program_contract::FilePath;

pub fn encode(path: &Path) -> Result<FilePath, Never> {
  Ok(FilePath::from(path.as_os_str().as_bytes().to_vec()))
}

pub fn decode(path: &FilePath) -> Result<&Path, Never> {
  Ok(Path::new(OsStr::from_bytes(path.as_ref())))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn unix_paths_round_trip_without_utf8() {
    let name = Path::new(OsStr::from_bytes(b"directory/file-\xff"));
    let Ok(encoded) = encode(name);
    let Ok(decoded) = decode(&encoded);

    assert_eq!(encoded.as_ref(), b"directory/file-\xff");
    assert_eq!(decoded, name);
  }
}
