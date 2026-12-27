#![no_main]

use console_core_iteration::reject::*;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_zip_files::{entries, extract};

  match entries(bytes) {
    Ok(found) => {
      for entry in found
        .iter()
        .take(16)
        .reject(|entry| !(entry.size <= 64 * 1024))
      {
        let _extracted = extract(bytes, entry);
      }
    }
    Err(_invalid) => {}
  }
});
