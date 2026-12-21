//! Network fields are read after the packet view has validated its length.

pub(crate) struct NetworkEndian;

impl NetworkEndian {
  pub(crate) fn read_u16(bytes: &[u8]) -> core::result::Result<u16, console_core_never::Never> {
    Ok(match bytes.first_chunk::<2>() {
      Some(chunk) => u16::from_be_bytes(*chunk),
      None => 0,
    })
  }

  pub(crate) fn read_u24(bytes: &[u8]) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match bytes.first_chunk::<3>() {
      Some(&[first, second, third]) => u32::from_be_bytes([0, first, second, third]),
      None => 0,
    })
  }

  pub(crate) fn read_u32(bytes: &[u8]) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match bytes.first_chunk::<4>() {
      Some(chunk) => u32::from_be_bytes(*chunk),
      None => 0,
    })
  }

  pub(crate) fn read_i32(bytes: &[u8]) -> core::result::Result<i32, console_core_never::Never> {
    Ok(match bytes.first_chunk::<4>() {
      Some(chunk) => i32::from_be_bytes(*chunk),
      None => 0,
    })
  }

  pub(crate) fn write_u16(
    bytes: &mut [u8],
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    match bytes.first_chunk_mut::<2>() {
      Some(chunk) => {
        *chunk = value.to_be_bytes();
      }
      None => {}
    }

    Ok(())
  }

  pub(crate) fn write_u24(
    bytes: &mut [u8],
    value: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match bytes.first_chunk_mut::<3>() {
      Some(chunk) => {
        let [_, second, third, fourth] = value.to_be_bytes();
        *chunk = [second, third, fourth];
      }
      None => {}
    }

    Ok(())
  }

  pub(crate) fn write_u32(
    bytes: &mut [u8],
    value: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match bytes.first_chunk_mut::<4>() {
      Some(chunk) => {
        *chunk = value.to_be_bytes();
      }
      None => {}
    }

    Ok(())
  }

  pub(crate) fn write_i32(
    bytes: &mut [u8],
    value: i32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match bytes.first_chunk_mut::<4>() {
      Some(chunk) => {
        *chunk = value.to_be_bytes();
      }
      None => {}
    }

    Ok(())
  }
}
