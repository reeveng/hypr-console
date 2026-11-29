#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  match std::str::from_utf8(bytes) {
    Ok(text) => {
      use console_core_initialization_files::{Under, fields, headings};

      let Ok(sections) = headings(text);

      for section in sections.into_iter().take(16) {
        let Ok(_read) = fields(text, Under(section));
      }
    }
    Err(_invalid_utf8) => {}
  }
});
