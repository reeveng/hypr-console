#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  match std::str::from_utf8(bytes) {
    Ok(text) => {
      console_core_markdown::Parser::new_ext(text, console_core_markdown::Options::all())
        .for_each(|_event| {});
    }
    Err(_invalid_utf8) => {}
  }
});
