//! Print the desktop JSON Schema or pass --module for the Standard Schema
//! validator and fast-check factory. This command never reads a user's files.

use console_core_schema::Structural;
use console_device_preferences::input::DESKTOP;
use std::io::{self, Write};

fn main() -> io::Result<()> {
  let Ok(shape) = DESKTOP.shape();
  let document = match std::env::args().nth(1).as_deref() {
    None | Some("--json-schema") => shape.json_schema(),
    Some("--module") => shape.standard_schema_v1(),
    Some(_) => return Err(io::Error::other("expected --json-schema or --module")),
  };
  let output = document.map_err(|error| io::Error::other(format!("{error:?}")))?;
  writeln!(io::stdout().lock(), "{output}")
}
