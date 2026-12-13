//! The 32-bit key codes in a `wl_keyboard.enter` array. The words use the
//! local Wayland connection's byte order.

use console_core_computer_concepts::ByteOrder;
use console_core_never::Never;

#[cfg(target_endian = "little")]
const KEY_ARRAY_ORDER: ByteOrder = ByteOrder::Little;

#[cfg(target_endian = "big")]
const KEY_ARRAY_ORDER: ByteOrder = ByteOrder::Big;

pub fn held_key_codes(array: &[u8]) -> Result<impl Iterator<Item = u32> + '_, Never> {
  let (words, _trailing) = array.as_chunks::<4>();

  Ok(words.iter().map(|word| match KEY_ARRAY_ORDER {
    ByteOrder::Little => u32::from_le_bytes(*word),
    ByteOrder::Big => u32::from_be_bytes(*word),
  }))
}

pub fn held_key_array(codes: impl Iterator<Item = u32>) -> Result<Vec<u8>, Never> {
  Ok(
    codes
      .flat_map(|code| match KEY_ARRAY_ORDER {
        ByteOrder::Little => code.to_le_bytes(),
        ByteOrder::Big => code.to_be_bytes(),
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn key_arrays_use_connection_order_for_complete_words() {
    let codes = [0x0102_0304, 0x1122_3344];
    let expected = match KEY_ARRAY_ORDER {
      ByteOrder::Little => [4, 3, 2, 1, 0x44, 0x33, 0x22, 0x11],
      ByteOrder::Big => [1, 2, 3, 4, 0x11, 0x22, 0x33, 0x44],
    };
    let Ok(encoded) = held_key_array(codes.into_iter());
    assert_eq!(encoded, expected);

    let Ok(decoded) = held_key_codes(&expected);
    assert!(decoded.eq(codes));
  }
}
