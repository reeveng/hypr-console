//! Arrays borrow their bytes and validate a record only when it is requested.
//!
//! Fixed-size arrays use their declared record width. Variable-size arrays
//! consume a positive record extent at each step; a zero extent ends the walk,
//! and a truncated extent is returned to the caller as a read error.

use core::marker::PhantomData;

use bytemuck::AnyBitPattern;
use console_core_font_types::FixedSize;
use console_core_never::Never;

use crate::read::{ComputeSize, FontReadWithArgs, ReadArgs, VarSize};
use crate::{Emptiness, FontData, FontRead, ReadError};

#[doc = "Checked access to decoded font records by their fixed-width position."]
pub trait FontSlice<T> {
  fn font_record(&self, position: impl TryInto<u64>) -> Result<&T, ReadError>;

  fn font_record_mut(&mut self, position: impl TryInto<u64>) -> Result<&mut T, ReadError>;
}

impl<T> FontSlice<T> for [T] {
  #[inline]
  fn font_record(&self, position: impl TryInto<u64>) -> Result<&T, ReadError> {
    let offset = position
      .try_into()
      .map_err(|_negative_position| ReadError::OutOfBounds)?;
    let index = console_core_number_conversion::checked_index(offset)
      .map_err(|_outside_address_space| ReadError::OutOfBounds)?;

    self.get(index).ok_or(ReadError::OutOfBounds)
  }

  #[inline]
  fn font_record_mut(&mut self, position: impl TryInto<u64>) -> Result<&mut T, ReadError> {
    let offset = position
      .try_into()
      .map_err(|_negative_position| ReadError::OutOfBounds)?;
    let index = console_core_number_conversion::checked_index(offset)
      .map_err(|_outside_address_space| ReadError::OutOfBounds)?;

    self.get_mut(index).ok_or(ReadError::OutOfBounds)
  }
}

#[test]
fn font_records_reject_positions_outside_the_slice() -> Result<(), ReadError> {
  let mut records = [5u8, 8];
  let slot = records.font_record_mut(1)?;
  *slot = 13;

  assert_eq!(records.font_record(1), Ok(&13));
  assert_eq!(records.font_record(-1), Err(ReadError::OutOfBounds));
  assert_eq!(records.font_record(2), Err(ReadError::OutOfBounds));
  assert_eq!(
    records.font_record_mut(u64::MAX),
    Err(ReadError::OutOfBounds)
  );

  Ok(())
}

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the published ComputedArray Default contains no records and cannot request a record width or arguments"
  )
)]
pub struct ComputedArray<'a, T: ReadArgs> {
  item_len: u64,
  len: u64,
  data: FontData<'a>,
  args: T::Arguments,
}

impl<'a, T: ComputeSize> ComputedArray<'a, T> {
  pub fn new(data: FontData<'a>, args: T::Arguments) -> Result<Self, ReadError> {
    let item_len = T::compute_size(&args)?;
    let Ok(bytes) = data.len();
    let len = match bytes.checked_div(item_len) {
      Some(length) => length,
      None => 0,
    };

    Ok(Self {
      item_len,
      len,
      data,
      args,
    })
  }

  #[allow(
    clippy::len_without_is_empty,
    reason = "is_empty returns the typed Emptiness state required by the interface"
  )]
  pub fn len(&self) -> Result<u64, Never> {
    Ok(self.len)
  }

  pub fn is_empty(&self) -> Result<Emptiness, Never> {
    Ok(match self.len {
      0 => Emptiness::Empty,
      _ => Emptiness::NonEmpty,
    })
  }
}

impl<T: ReadArgs> ReadArgs for ComputedArray<'_, T> {
  type Arguments = T::Arguments;
}

impl<'a, T> FontReadWithArgs<'a> for ComputedArray<'a, T>
where
  T: ComputeSize + FontReadWithArgs<'a>,
{
  fn read_with_args(data: FontData<'a>, args: &Self::Arguments) -> Result<Self, ReadError> {
    Self::new(data, *args)
  }
}

impl<T> Default for ComputedArray<'_, T>
where
  T: ReadArgs,
  T::Arguments: Default,
{
  fn default() -> Self {
    Self {
      item_len: 0,
      len: 0,
      data: FontData::EMPTY,
      args: T::Arguments::default(),
    }
  }
}

impl<'a, T> ComputedArray<'a, T>
where
  T: FontReadWithArgs<'a>,
  T::Arguments: 'static,
{
  pub fn iter(
    &self,
  ) -> Result<impl Iterator<Item = Result<T, ReadError>> + 'a + use<'a, T>, Never> {
    let data = self.data;
    let args = self.args;
    let width = self.item_len;

    Ok((0..self.len).map(move |index| {
      let start = index.checked_mul(width).ok_or(ReadError::OutOfBounds)?;
      let Ok(data_2) = data.split_off(start);
      let data_3 = data_2.ok_or(ReadError::OutOfBounds)?;

      T::read_with_args(data_3, &args)
    }))
  }

  pub fn get(&self, index: u64) -> Result<T, ReadError> {
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(index),
      &::core::convert::identity(self.len),
    ) {
      ::core::cmp::Ordering::Less => {}
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {
        return Err(ReadError::OutOfBounds);
      }
    }

    let start = index
      .checked_mul(self.item_len)
      .ok_or(ReadError::OutOfBounds)?;
    let Ok(data) = self.data.split_off(start);
    let data_2 = data.ok_or(ReadError::OutOfBounds)?;

    T::read_with_args(data_2, &self.args)
  }
}

impl<T: ReadArgs> core::fmt::Debug for ComputedArray<'_, T> {
  fn fmt(&self, output: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    output
      .debug_struct("DynSizedArray")
      .field("bytes", &self.data)
      .finish()
  }
}

pub struct VarLenArray<'a, T> {
  data: FontData<'a>,
  phantom: PhantomData<*const T>,
}

impl<'a, T: FontRead<'a> + VarSize> VarLenArray<'a, T> {
  pub fn get(&self, index: u64) -> Result<Option<T>, ReadError> {
    let Ok(empty) = self.data.is_empty();

    match empty {
      Emptiness::Empty => Ok(None),
      Emptiness::NonEmpty => self.get_from_nonempty(index),
    }
  }

  fn get_from_nonempty(&self, index: u64) -> Result<Option<T>, ReadError> {
    let walked = self.position_after_records(index)?;

    match walked {
      Some(position) => self.record_at(position),
      None => Ok(None),
    }
  }

  fn position_after_records(&self, index: u64) -> Result<Option<u64>, ReadError> {
    let mut position = 0u64;

    for _record in 0..index {
      let advanced = self.advance_record(position)?;

      match advanced {
        Some(next) => {
          position = next;
        }
        None => return Ok(None),
      }
    }

    Ok(Some(position))
  }

  fn advance_record(&self, position: u64) -> Result<Option<u64>, ReadError> {
    let length = T::read_len_at(self.data, position)?;

    match length {
      0 => Ok(None),
      _nonzero => {
        let end = position.checked_add(length).ok_or(ReadError::OutOfBounds)?;

        Ok(Some(end))
      }
    }
  }

  fn record_at(&self, position: u64) -> Result<Option<T>, ReadError> {
    let Ok(data) = self.data.split_off(position);

    match data {
      Some(data_2) => T::read(data_2).map(Some),
      None => Ok(None),
    }
  }

  pub fn iter(
    &self,
  ) -> Result<impl Iterator<Item = Result<T, ReadError>> + 'a + use<'a, T>, Never>
  where
    T: 'a,
  {
    Ok(VariableItems {
      rest: self.data,
      phantom: PhantomData::<fn() -> T>,
    })
  }
}

struct VariableItems<'a, T> {
  rest: FontData<'a>,
  phantom: PhantomData<fn() -> T>,
}

impl<'a, T: FontRead<'a> + VarSize> Iterator for VariableItems<'a, T> {
  type Item = Result<T, ReadError>;

  fn next(&mut self) -> Option<Self::Item> {
    let Ok(empty) = self.rest.is_empty();

    match empty {
      Emptiness::Empty => None,
      Emptiness::NonEmpty => self.next_nonempty().transpose(),
    }
  }
}

impl<'a, T: FontRead<'a> + VarSize> VariableItems<'a, T> {
  fn next_nonempty(&mut self) -> Result<Option<T>, ReadError> {
    let current = core::mem::replace(&mut self.rest, FontData::EMPTY);
    let length = T::read_len_at(current, 0)?;

    match length {
      0 => Ok(None),
      _nonzero => self.take_record(current, length).map(Some),
    }
  }

  fn take_record(&mut self, current: FontData<'a>, length: u64) -> Result<T, ReadError> {
    let Ok(prefix) = current.slice(..length);
    let Ok(suffix) = current.split_off(length);

    match (prefix, suffix) {
      (Some(record), Some(rest)) => {
        self.rest = rest;

        T::read(record)
      }
      (None, _) | (_, None) => Err(ReadError::OutOfBounds),
    }
  }
}

impl<'a, T> FontRead<'a> for VarLenArray<'a, T> {
  fn read(data: FontData<'a>) -> Result<Self, ReadError> {
    Ok(Self {
      data,
      phantom: PhantomData,
    })
  }
}

impl<T> Default for VarLenArray<'_, T> {
  fn default() -> Self {
    Self {
      data: FontData::EMPTY,
      phantom: PhantomData,
    }
  }
}

impl<T: AnyBitPattern> ReadArgs for &[T] {
  type Arguments = u16;
}

impl<'a, T: AnyBitPattern + FixedSize> FontReadWithArgs<'a> for &'a [T] {
  fn read_with_args(data: FontData<'a>, count: &u16) -> Result<Self, ReadError> {
    let length = u64::from(*count)
      .checked_mul(T::RAW_BYTE_LEN)
      .ok_or(ReadError::OutOfBounds)?;

    data.read_array(0..length)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Item;

  impl FontRead<'_> for Item {
    fn read(_data: FontData<'_>) -> Result<Self, ReadError> {
      Ok(Self)
    }
  }

  impl VarSize for Item {
    type Size = u32;

    fn read_len_at(data: FontData<'_>, position: u64) -> Result<u64, ReadError> {
      data.read_at::<u32>(position).map(u64::from)
    }
  }

  #[test]
  fn a_zero_length_item_ends_variable_array_iteration() -> Result<(), ReadError> {
    let Ok(data) = FontData::new(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0]);
    let array = VarLenArray::<Item>::read(data)?;
    let Ok(items) = array.iter();

    assert_eq!(items.take(10).count(), 2);

    Ok(())
  }

  #[test]
  fn a_truncated_item_reports_its_fault_once() -> Result<(), ReadError> {
    let Ok(data) = FontData::new(&[0, 0, 0, 8, 1]);
    let array = VarLenArray::<Item>::read(data)?;
    let Ok(mut items) = array.iter();

    assert!(matches!(items.next(), Some(Err(ReadError::OutOfBounds))));
    assert!(items.next().is_none());

    Ok(())
  }
}
