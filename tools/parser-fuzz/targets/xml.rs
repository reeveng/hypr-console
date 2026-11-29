#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  match std::str::from_utf8(bytes) {
    Ok(text) => {
      let _parsed = console_core_extensible_markup::Document::parse(text);
    }
    Err(_invalid_utf8) => {}
  }
});
