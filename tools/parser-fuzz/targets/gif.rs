#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_graphics_interchange_format_files::{decoded, measured};

  match measured(bytes) {
    Ok(size) => match (size.width <= 512 && size.height <= 512).then_some(()) {
      Some(()) => {
        let _decoded = decoded(bytes);
      }
      None => {}
    },
    Err(_invalid) => {}
  }
});
