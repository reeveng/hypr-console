#![no_main]

use std::io::Cursor;
use std::path::Path;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  for name in [
    "sample.aac",
    "sample.flac",
    "sample.m4a",
    "sample.mp3",
    "sample.ogg",
    "sample.opus",
    "sample.wav",
  ] {
    let mut input = Cursor::new(bytes);
    let _parsed = console_core_audio_decoding::metadata::read(&mut input, Path::new(name));
  }
});
