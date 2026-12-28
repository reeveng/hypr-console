// Exercise a loop and stack-local data with a known CRC-32 check vector.
pub fn test() -> u64 {
  let mut crc = u32::MAX;
  for byte in core::hint::black_box(*b"123456789") {
    crc ^= u32::from(byte);
    for _ in 0..8 {
      crc = if crc & 1 == 1 {
        (crc >> 1) ^ 0xedb8_8320
      } else {
        crc >> 1
      };
    }
  }
  u64::from(!crc != 0xcbf4_3926)
}
