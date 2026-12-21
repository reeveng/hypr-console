#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let Ok(_parsed) = console_core_video_decoding::vp9::keyframe_info(bytes);
});
