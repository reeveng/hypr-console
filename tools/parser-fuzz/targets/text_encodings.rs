#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let Ok(_decoded) = console_core_text_encodings::decode_file(bytes);
});
