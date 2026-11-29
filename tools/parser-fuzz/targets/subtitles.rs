#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_subtitle_files::{Written, read};

  for format in [Written::SubRip, Written::WebVtt, Written::Ass] {
    let Ok(_parsed) = read(bytes, format);
  }
});
