#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_joint_photographic_experts_group_files::{decoded_as_stored, measured};

  match measured(bytes) {
    Ok(size) => match (size.width <= 512 && size.height <= 512).then_some(()) {
      Some(()) => {
        let _decoded = decoded_as_stored(bytes);
      }
      None => {}
    },
    Err(_invalid) => {}
  }
});
