#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _parsed = console_core_picture_sizes::size(bytes);
});
