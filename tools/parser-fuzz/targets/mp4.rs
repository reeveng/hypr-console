#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _opened = console_core_video_decoding::base_media::open(bytes);
});
