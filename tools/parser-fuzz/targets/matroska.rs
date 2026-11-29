#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _opened = console_core_video_decoding_matroska_container::open(bytes);
});
