#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_matroska_blocks::{BlockHeader, Lacing, parse_lacing};

  let Ok(_parsed) = BlockHeader::parse(bytes);

  for lacing in [Lacing::None, Lacing::Xiph, Lacing::FixedSize, Lacing::Ebml] {
    let _frames = parse_lacing(lacing, bytes);
  }
});
