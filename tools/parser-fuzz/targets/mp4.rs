#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _opened = console_core_video_decoding_base_media_container::open(bytes);
});
