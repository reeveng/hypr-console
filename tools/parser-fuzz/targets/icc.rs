#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_international_color_consortium_profiles::{Channels, ToSrgb};

  for channels in [Channels::Gray, Channels::Rgb, Channels::Cmyk] {
    let _parsed = ToSrgb::new(bytes, channels);
  }
});
