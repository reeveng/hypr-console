#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _decoded = console_core_deflate::zlib::decode(bytes, 64 * 1024);
});
