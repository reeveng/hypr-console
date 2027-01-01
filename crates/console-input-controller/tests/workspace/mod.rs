use std::path::PathBuf;

use console_core_never::Never;

pub fn root() -> Result<PathBuf, Never> {
  let from = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));

  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(&from),
  ) {
    Ok(found) => Ok(found),
    Err(_not_there) => Ok(from),
  }
}
