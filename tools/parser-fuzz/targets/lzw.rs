#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_lempel_ziv_welch::{BitOrder, Parameters, WidthGrowth, decode};

  for (bit_order, width_growth) in [
    (BitOrder::LeastSignificantFirst, WidthGrowth::AtCapacity),
    (BitOrder::MostSignificantFirst, WidthGrowth::OneCodeEarly),
  ] {
    let _decoded = decode(
      bytes,
      Parameters {
        bit_order,
        literal_width: 8,
        width_growth,
        output_limit: Some(64 * 1024),
      },
    );
  }
});
