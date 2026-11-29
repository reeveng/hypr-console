#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_extensible_binary_meta_language::{read_id, read_size, read_svint};

  let Ok(_id) = read_id(bytes);
  let Ok(_size) = read_size(bytes);
  let Ok(_integer) = read_svint(bytes);
});
