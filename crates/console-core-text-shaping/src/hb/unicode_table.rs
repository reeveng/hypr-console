#[derive(Debug)]
pub(crate) struct MissingProperty;

#[inline]
pub(crate) fn entry<T: Copy>(values: &[T], offset: u32) -> Result<T, MissingProperty> {
  let Ok(index) = console_core_number_conversion::index(offset);
  values.get(index).copied().ok_or(MissingProperty)
}

#[inline]
pub(crate) fn nibble(values: &[u8], offset: u32) -> Result<u8, MissingProperty> {
  let pair = entry(values, offset.wrapping_shr(1))?;
  Ok(pair.wrapping_shr((offset & 1).wrapping_mul(4)) & 15)
}
