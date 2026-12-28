//! Memory allocation for TrueType scaling.

use crate::explicit_answers::Flag;
use core::mem::{align_of, size_of};

use console_core_font_reading::{
  tables::glyf::PointFlags,
  types::{F26Dot6, Fixed, Point},
};

use super::{super::Hinting, Outline};

#[doc = " Buffers used during HarfBuzz-style glyph scaling."]
pub(crate) struct HarfBuzzOutlineMemory<'a> {
  pub points: &'a mut [Point<f32>],
  pub contours: &'a mut [u16],
  pub flags: &'a mut [PointFlags],
  pub deltas: &'a mut [Point<f32>],
  pub iup_buffer: &'a mut [Point<f32>],
  pub composite_deltas: &'a mut [Point<f32>],
}

impl<'a> HarfBuzzOutlineMemory<'a> {
  pub(super) fn new(
    outline: &Outline,
    buf: &'a mut [u8],
  ) -> Result<Option<Self>, console_core_never::Never> {
    let (points, buf_2) = {
      let Ok(explicit_value) = alloc_slice(buf, outline.points);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let (contours, buf_3) = {
      let Ok(explicit_value) = alloc_slice(buf_2, outline.contours);

      match explicit_value {
        Some(explicit_value_3) => explicit_value_3,
        None => return Ok(None),
      }
    };
    let (flags, buf_4) = {
      let Ok(explicit_value) = alloc_slice(buf_3, outline.points);

      match explicit_value {
        Some(explicit_value_4) => explicit_value_4,
        None => return Ok(None),
      }
    };

    let (deltas, iup_buffer, composite_deltas, _buf) = match Flag::from(outline.has_variations) {
      Flag::Set => {
        let (deltas, buf_5) = {
          let Ok(explicit_value) = alloc_slice(buf_4, outline.max_simple_points);

          match explicit_value {
            Some(explicit_value_5) => explicit_value_5,
            None => return Ok(None),
          }
        };
        let (iup_buffer, buf_6) = {
          let Ok(explicit_value) = alloc_slice(buf_5, outline.max_simple_points);

          match explicit_value {
            Some(explicit_value_6) => explicit_value_6,
            None => return Ok(None),
          }
        };
        let (composite_deltas, buf_7) = {
          let Ok(explicit_value) = alloc_slice(buf_6, outline.max_component_delta_stack);

          match explicit_value {
            Some(explicit_value_7) => explicit_value_7,
            None => return Ok(None),
          }
        };
        (deltas, iup_buffer, composite_deltas, buf_7)
      }
      Flag::Clear => (
        Default::default(),
        Default::default(),
        Default::default(),
        buf_4,
      ),
    };

    Ok(Some(Self {
      points,
      contours,
      flags,
      deltas,
      iup_buffer,
      composite_deltas,
    }))
  }
}

#[doc = " Buffers used during glyph scaling."]
pub(crate) struct FreeTypeOutlineMemory<'a> {
  pub unscaled: &'a mut [Point<i32>],
  pub scaled: &'a mut [Point<F26Dot6>],
  pub original_scaled: &'a mut [Point<F26Dot6>],
  pub contours: &'a mut [u16],
  pub flags: &'a mut [PointFlags],
  pub deltas: &'a mut [Point<Fixed>],
  pub iup_buffer: &'a mut [Point<Fixed>],
  pub composite_deltas: &'a mut [Point<Fixed>],
  pub stack: &'a mut [i32],
  pub cvt: &'a mut [i32],
  pub storage: &'a mut [i32],
  pub twilight_scaled: &'a mut [Point<F26Dot6>],
  pub twilight_original_scaled: &'a mut [Point<F26Dot6>],
  pub twilight_flags: &'a mut [PointFlags],
}

impl<'a> FreeTypeOutlineMemory<'a> {
  pub(super) fn new(
    outline: &Outline,
    buf: &'a mut [u8],
    hinting: Hinting,
  ) -> Result<Option<Self>, console_core_never::Never> {
    let Ok(hinted) = outline.embedded_hinting(hinting);
    let (scaled, buf_2) = {
      let Ok(explicit_value) = alloc_slice(buf, outline.points);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let (unscaled, buf_3) = {
      let Ok(explicit_value) = alloc_slice(buf_2, outline.max_other_points);

      match explicit_value {
        Some(explicit_value_3) => explicit_value_3,
        None => return Ok(None),
      }
    };

    let (original_scaled, buf_4) = match hinted {
      Flag::Set => {
        let Ok(explicit_value) = alloc_slice(buf_3, outline.max_other_points);

        match explicit_value {
          Some(explicit_value_4) => explicit_value_4,
          None => return Ok(None),
        }
      }
      Flag::Clear => (Default::default(), buf_3),
    };

    let (deltas, iup_buffer, composite_deltas, buf_8) = match Flag::from(outline.has_variations) {
      Flag::Set => {
        let (deltas, buf_5) = {
          let Ok(explicit_value) = alloc_slice(buf_4, outline.max_simple_points);

          match explicit_value {
            Some(explicit_value_5) => explicit_value_5,
            None => return Ok(None),
          }
        };
        let (iup_buffer, buf_6) = {
          let Ok(explicit_value) = alloc_slice(buf_5, outline.max_simple_points);

          match explicit_value {
            Some(explicit_value_6) => explicit_value_6,
            None => return Ok(None),
          }
        };
        let (composite_deltas, buf_7) = {
          let Ok(explicit_value) = alloc_slice(buf_6, outline.max_component_delta_stack);

          match explicit_value {
            Some(explicit_value_7) => explicit_value_7,
            None => return Ok(None),
          }
        };
        (deltas, iup_buffer, composite_deltas, buf_7)
      }
      Flag::Clear => (
        Default::default(),
        Default::default(),
        Default::default(),
        buf_4,
      ),
    };

    let (stack, buf_9) = match hinted {
      Flag::Set => {
        let Ok(explicit_value) = alloc_slice(buf_8, outline.max_stack);

        match explicit_value {
          Some(explicit_value_8) => explicit_value_8,
          None => return Ok(None),
        }
      }
      Flag::Clear => (Default::default(), buf_8),
    };

    let (cvt, storage, buf_12) = match hinted {
      Flag::Set => {
        let (cvt, buf_10) = {
          let Ok(explicit_value) = alloc_slice(buf_9, outline.cvt_count);

          match explicit_value {
            Some(explicit_value_9) => explicit_value_9,
            None => return Ok(None),
          }
        };
        let (storage, buf_11) = {
          let Ok(explicit_value) = alloc_slice(buf_10, outline.storage_count);

          match explicit_value {
            Some(explicit_value_10) => explicit_value_10,
            None => return Ok(None),
          }
        };
        (cvt, storage, buf_11)
      }
      Flag::Clear => (Default::default(), Default::default(), buf_9),
    };

    let (twilight_scaled, twilight_original_scaled, buf_15) = match hinted {
      Flag::Set => {
        let (scaled_2, buf_13) = {
          let Ok(explicit_value) = alloc_slice(buf_12, outline.max_twilight_points);

          match explicit_value {
            Some(explicit_value_11) => explicit_value_11,
            None => return Ok(None),
          }
        };
        let (original_scaled_2, buf_14) = {
          let Ok(explicit_value) = alloc_slice(buf_13, outline.max_twilight_points);

          match explicit_value {
            Some(explicit_value_12) => explicit_value_12,
            None => return Ok(None),
          }
        };
        (scaled_2, original_scaled_2, buf_14)
      }
      Flag::Clear => (Default::default(), Default::default(), buf_12),
    };
    let (contours, buf_16) = {
      let Ok(explicit_value) = alloc_slice(buf_15, outline.contours);

      match explicit_value {
        Some(explicit_value_13) => explicit_value_13,
        None => return Ok(None),
      }
    };
    let (flags, buf_17) = {
      let Ok(explicit_value) = alloc_slice(buf_16, outline.points);

      match explicit_value {
        Some(explicit_value_14) => explicit_value_14,
        None => return Ok(None),
      }
    };

    let twilight_flags = match hinted {
      Flag::Set => {
        (match alloc_slice(buf_17, outline.max_twilight_points) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        })
        .0
      }
      Flag::Clear => Default::default(),
    };

    Ok(Some(Self {
      unscaled,
      scaled,
      original_scaled,
      contours,
      flags,
      deltas,
      iup_buffer,
      composite_deltas,
      stack,
      cvt,
      storage,
      twilight_scaled,
      twilight_original_scaled,
      twilight_flags,
    }))
  }
}

type Allocation<'a, T> = (&'a mut [T], &'a mut [u8]);

#[doc = " Allocates a mutable slice of `T` of the given length from the specified"]
#[doc = " buffer."]
#[doc = ""]
#[doc = " Returns the allocated slice and the remainder of the buffer."]
fn alloc_slice<T>(
  buf: &mut [u8],
  len: u64,
) -> Result<Option<Allocation<'_, T>>, console_core_never::Never>
where
  T: bytemuck::AnyBitPattern + bytemuck::NoUninit,
{
  match len {
    0 => {
      return Ok(Some((Default::default(), buf)));
    }
    _ => {}
  }

  let Ok(offset) =
    ::console_core_number_conversion::fixed_index(buf.as_ptr().align_offset(align_of::<T>()));
  let Ok(indices_from) = console_core_number_conversion::indices_from(
    {
      let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>({
        let Ok(native_position_) = ::console_core_number_conversion::index(offset);
        native_position_
      });
      native_position
    }..,
  );
  let aligned = match buf.get_mut(indices_from) {
    Some(available) => available,
    None => return Ok(None),
  };
  slice_storage_size(len, aligned)
}

fn slice_storage_size<T>(
  len: u64,
  aligned: &mut [u8],
) -> Result<Option<Allocation<'_, T>>, console_core_never::Never>
where
  T: bytemuck::AnyBitPattern + bytemuck::NoUninit,
{
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(size_of::<T>());
  let bytes = match len.checked_mul(fixed_index) {
    Some(bytes_required) => bytes_required,
    None => return Ok(None),
  };
  alloc_slice_with_aligned(aligned, bytes)
}

fn alloc_slice_with_aligned<T>(
  aligned: &mut [u8],
  bytes: u64,
) -> Result<Option<Allocation<'_, T>>, console_core_never::Never>
where
  T: bytemuck::AnyBitPattern + bytemuck::NoUninit,
{
  let (slice_buf, rest) = match aligned.split_at_mut_checked({
    let Ok(native_position) = console_core_number_conversion::index(bytes);
    native_position
  }) {
    Some(parts) => parts,
    None => return Ok(None),
  };

  match bytemuck::try_cast_slice_mut(slice_buf) {
    Ok(slice) => Ok(Some((slice, rest))),
    Err(_invalid_layout) => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn misaligned_bytes(
    bytes: &mut [u8],
  ) -> Result<&mut [u8], console_core_font_reading::ReadError> {
    let rest = bytes
      .get_mut(1..)
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

    match Flag::from(rest.as_ptr().cast::<i32>().is_aligned()) {
      Flag::Set => rest
        .get_mut(1..)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds),
      Flag::Clear => Ok(rest),
    }
  }

  #[test]
  fn unaligned_buffer() -> Result<(), console_core_font_reading::ReadError> {
    let mut buf = [0u8; 40];
    let unaligned = misaligned_bytes(&mut buf)?;
    assert!(!unaligned.as_ptr().cast::<i32>().is_aligned());
    let Ok(allocated) = alloc_slice::<i32>(unaligned, 8);
    let (slice, _) = allocated.ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    assert!(slice.as_ptr().is_aligned());
    Ok(())
  }

  #[test]
  fn fail_unaligned_buffer() -> Result<(), console_core_font_reading::ReadError> {
    let mut buf = [0u8; 40];
    let unaligned = misaligned_bytes(&mut buf)?;
    let Ok(result) = alloc_slice::<i32>(unaligned, 16);
    assert_eq!(result, None);
    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "Allocation is measured from the fixed outline literal in this alignment test"
    )
  )]
  fn outline_memory() -> Result<(), &'static str> {
    let outline_info = Outline {
      glyph: None,
      glyph_id: Default::default(),
      points: 10,
      contours: 4,
      max_simple_points: 4,
      max_other_points: 4,
      max_component_delta_stack: 4,
      max_stack: 0,
      cvt_count: 0,
      storage_count: 0,
      max_twilight_points: 0,
      has_hinting: false,
      has_variations: true,
      has_overlaps: false,
    };
    let Ok(required_size) = outline_info.required_buffer_size(Hinting::None);
    let mut buf = vec![
      0u8;
      match console_core_number_conversion::index(required_size) {
        Ok(converted) => converted,
      }
    ];
    let memory = match FreeTypeOutlineMemory::new(&outline_info, &mut buf, Hinting::None) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(memory.scaled.len());
    assert_eq!(fixed_index, outline_info.points);
    let Ok(unscaled_len) = console_core_number_conversion::fixed_index(memory.unscaled.len());
    assert_eq!(unscaled_len, outline_info.max_other_points);

    let Ok(original_scaled_len) =
      console_core_number_conversion::fixed_index(memory.original_scaled.len());
    assert_eq!(original_scaled_len, 0);
    let Ok(flags_len) = console_core_number_conversion::fixed_index(memory.flags.len());
    assert_eq!(flags_len, outline_info.points);
    let Ok(contours_len) = console_core_number_conversion::fixed_index(memory.contours.len());
    assert_eq!(contours_len, outline_info.contours);
    let Ok(deltas_len) = console_core_number_conversion::fixed_index(memory.deltas.len());
    assert_eq!(deltas_len, outline_info.max_simple_points);
    let Ok(iup_buffer_len) = console_core_number_conversion::fixed_index(memory.iup_buffer.len());
    assert_eq!(iup_buffer_len, outline_info.max_simple_points);
    let Ok(composite_deltas_len) =
      console_core_number_conversion::fixed_index(memory.composite_deltas.len());
    assert_eq!(composite_deltas_len, outline_info.max_component_delta_stack);
    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "This test deliberately supplies five fewer bytes than the fixed outline literal requires"
    )
  )]
  fn fail_outline_memory() {
    let outline_info = Outline {
      glyph: None,
      glyph_id: Default::default(),
      points: 10,
      contours: 4,
      max_simple_points: 4,
      max_other_points: 4,
      max_component_delta_stack: 4,
      max_stack: 0,
      cvt_count: 0,
      storage_count: 0,
      max_twilight_points: 0,
      has_hinting: false,
      has_variations: true,
      has_overlaps: false,
    };

    let not_enough = ({
      let Ok(explicit_value) = outline_info.required_buffer_size(Hinting::None);
      explicit_value
    })
    .wrapping_sub(5);
    let mut buf = vec![
      0u8;
      match console_core_number_conversion::index(not_enough) {
        Ok(converted) => converted,
      }
    ];
    assert!(
      ({
        let Ok(explicit_value) =
          FreeTypeOutlineMemory::new(&outline_info, &mut buf, Hinting::None);
        explicit_value
      })
      .is_none()
    );
  }
}
