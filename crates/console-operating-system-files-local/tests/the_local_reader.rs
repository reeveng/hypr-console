//! Exercise the selected host implementation through the public entry point.
use console_operating_system_files_local::{metadata, open_read_only, read_exact_at};
use std::io::{self, ErrorKind};
use std::path::Path;

#[test]
fn the_selected_reader_honors_each_offset_and_reports_end_of_file() -> io::Result<()> {
  let manifest = open_read_only(Path::new("Cargo.toml"))?;
  let details = metadata(&manifest)?;
  let mut bytes = [0; 4];

  read_exact_at(&manifest, 4, &mut bytes)?;
  assert_eq!(&bytes, b"kage");
  read_exact_at(&manifest, 1, &mut bytes)?;
  assert_eq!(&bytes, b"pack");
  let result = read_exact_at(&manifest, details.len(), &mut bytes);
  assert_eq!(
    result.map_err(|fault| fault.kind()),
    Err(ErrorKind::UnexpectedEof)
  );
  Ok(())
}
