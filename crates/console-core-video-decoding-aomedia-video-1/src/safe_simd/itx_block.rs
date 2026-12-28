//! A high-bit-depth block has one shape and one rounding shift for both
//! passes. The input is column-major. The row pass writes a transposed
//! scratch block so the column pass can read four adjacent pixels at once.
use crate::src::error::{Rav1dError, Rav1dResult};
use crate::src::levels::TxfmSize;

pub(super) trait Kernel: Sized {
  type Output;

  fn apply<const W: usize, const H: usize>(self, shift: u32) -> Rav1dResult<Self::Output>;
}

pub(super) fn dispatch<K: Kernel>(size: TxfmSize, kernel: K) -> Rav1dResult<Option<K::Output>> {
  use TxfmSize::*;

  let block = match size {
    S4x4 => kernel.apply::<4, 4>(0),
    R4x8 => kernel.apply::<4, 8>(0),
    R8x4 => kernel.apply::<8, 4>(0),
    R4x16 => kernel.apply::<4, 16>(1),
    S8x8 => kernel.apply::<8, 8>(1),
    R8x16 => kernel.apply::<8, 16>(1),
    R16x4 => kernel.apply::<16, 4>(1),
    R16x8 => kernel.apply::<16, 8>(1),
    S16x16 => kernel.apply::<16, 16>(2),
    S32x32 | S64x64 | R16x32 | R32x16 | R32x64 | R64x32 | R8x32 | R32x8 | R16x64 | R64x16 => {
      return Ok(None);
    }
  };

  block.map(Some)
}

pub(super) fn columns<const W: usize, const H: usize>(
  coefficients: &mut [i32],
) -> Rav1dResult<&mut [[i32; H]; W]> {
  coefficients
    .as_chunks_mut::<H>()
    .0
    .first_chunk_mut::<W>()
    .ok_or(Rav1dError::EINVAL)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;

  struct Inspect;

  impl Kernel for Inspect {
    type Output = (Size<u32>, u32);

    fn apply<const W: usize, const H: usize>(self, shift: u32) -> Rav1dResult<Self::Output> {
      let width = u32::try_from(W).map_err(|_width| Rav1dError::ERANGE)?;
      let height = u32::try_from(H).map_err(|_height| Rav1dError::ERANGE)?;
      Ok((Size { width, height }, shift))
    }
  }

  #[test]
  fn every_shape_uses_its_declared_axes_and_the_shift_for_its_area() -> Rav1dResult {
    for ordinal in 0..19 {
      let shape = TxfmSize::from_repr(ordinal).ok_or(Rav1dError::EINVAL)?;
      let Ok(size) = shape.extent();
      let area = size
        .width
        .checked_mul(size.height)
        .ok_or(Rav1dError::ERANGE)?;
      let expected = check_ordinal(size, area)?;
      assert_eq!(dispatch(shape, Inspect), expected);
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_ordinal(
    size: Size<u32>,
    area: u32,
  ) -> Rav1dResult<core::result::Result<Option<(Size<u32>, u32)>, Rav1dError>> {
    Ok(match (size.width, size.height, area) {
      (32.., _, _) | (_, 32.., _) => Ok(None),
      (_, _, 16 | 32) => Ok(Some((size, 0))),
      (_, _, 64 | 128) => Ok(Some((size, 1))),
      (_, _, 256) => Ok(Some((size, 2))),
      _ => return Err(Rav1dError::EINVAL),
    })
  }

  #[test]
  fn rectangular_columns_consume_only_the_checked_extent() -> Rav1dResult {
    let mut buffer: Vec<i32> = (0..35).collect();
    let [first, second, _, last] = columns::<4, 8>(&mut buffer)?;
    assert_eq!(*first, [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(*second, [8, 9, 10, 11, 12, 13, 14, 15]);
    assert_eq!(*last, [24, 25, 26, 27, 28, 29, 30, 31]);
    let transposed = columns::<8, 4>(&mut buffer)?;
    transposed.fill([0; 4]);
    assert_eq!(buffer.last_chunk(), Some(&[32, 33, 34]));
    let mut short = [1; 31];
    assert_eq!(columns::<4, 8>(&mut short), Err(Rav1dError::EINVAL));
    assert_eq!(short, [1; 31]);
    Ok(())
  }
}
