use console_core_computer_concepts_bit::{BitCount, BitPosition};
use console_core_computer_concepts_byte::{ByteCount, BytePosition};

const MAX_WHOLE_BYTES: u64 = (1 << 61) - 1;
const MAX_ROUNDED_BYTES: u64 = 1 << 61;

#[test]
fn rounding_distinguishes_the_containing_byte_from_the_next_boundary() {
  for (bits, down, up, offset) in [
    (0, 0, 0, 0),
    (7, 0, 1, 7),
    (8, 1, 1, 0),
    (9, 1, 2, 1),
    (u64::MAX, MAX_WHOLE_BYTES, MAX_ROUNDED_BYTES, 7),
  ] {
    assert_eq!(BitCount(bits).bytes_rounded_down(), Ok(ByteCount(down)));
    assert_eq!(BitCount(bits).bytes_rounded_up(), Ok(ByteCount(up)));
    assert_eq!(
      BitPosition(bits).byte_position_rounded_down(),
      Ok(BytePosition(down))
    );
    assert_eq!(
      BitPosition(bits).byte_position_rounded_up(),
      Ok(BytePosition(up))
    );
    assert_eq!(BitPosition(bits).bit_offset_in_byte(), Ok(offset));
  }
}

#[test]
fn aligning_preserves_the_callers_overflow_policy() {
  assert_eq!(
    BitPosition(9).round_up_to_byte_or_last_position(),
    Ok(BitPosition(16))
  );
  assert_eq!(BitPosition(9).wrapping_align_to_byte(), Ok(BitPosition(16)));
  assert_eq!(
    BitPosition(u64::MAX).round_up_to_byte_or_last_position(),
    Ok(BitPosition(u64::MAX))
  );
  assert_eq!(
    BitPosition(u64::MAX).wrapping_align_to_byte(),
    Ok(BitPosition(0))
  );
}
