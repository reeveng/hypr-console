#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let mut input = std::io::Cursor::new(bytes);
  let _parsed = console_core_ogg_pages::Page::read(&mut input);
});
