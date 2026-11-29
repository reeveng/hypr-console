#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_joint_photographic_experts_group_2000_files::{DecodeSettings, Image};

  match Image::new(bytes, &DecodeSettings::default()) {
    Ok(image) => {
      let Ok(width) = image.width();
      let Ok(height) = image.height();

      match (width <= 256 && height <= 256).then_some(()) {
        Some(()) => {
          let _decoded = image.decode();
        }
        None => {}
      }
    }
    Err(_invalid) => {}
  }
});
