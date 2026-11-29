#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  match std::str::from_utf8(bytes) {
    Ok(text) => {
      let mut sheet = console_core_cascading_style_sheets::StyleSheet::default();
      let Ok(()) = sheet.parse_more(text);
    }
    Err(_invalid_utf8) => {}
  }
});
