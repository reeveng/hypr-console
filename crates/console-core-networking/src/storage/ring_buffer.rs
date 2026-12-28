use crate::slice_storage::SliceStorage;
use crate::storage::BufferRegion;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp;

use crate::storage::Resettable;

use super::{Empty, Full};

#[derive(Debug)]
pub struct RingBuffer<'a, T: 'a> {
  storage: SliceStorage<'a, T>,
  read_at: u32,
  length: u32,
}

impl<'a, T: 'a> RingBuffer<'a, T> {
  pub fn new<S>(storage: S) -> core::result::Result<RingBuffer<'a, T>, console_core_never::Never>
  where
    S: Into<SliceStorage<'a, T>>,
  {
    Ok(RingBuffer {
      storage: Into::<crate::slice_storage::SliceStorage<'_, T>>::into(storage),
      read_at: 0,
      length: 0,
    })
  }

  pub fn clear(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.read_at = 0;
      self.length = 0;
    };

    Ok(())
  }

  pub fn capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    console_core_number_conversion::fitted::<_, u32>(self.storage.len())
  }

  pub fn reset(&mut self) -> core::result::Result<(), console_core_never::Never>
  where
    T: Resettable,
  {
    {
      let Ok(()) = self.clear();

      for elem in self.storage.iter_mut() {
        elem.reset();
      }
    };

    Ok(())
  }

  #[allow(
    clippy::len_without_is_empty,
    reason = "is_empty returns the typed Emptiness state required by the interface"
  )]
  pub fn len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(self.length)
  }

  pub fn window(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(capacity) = self.capacity();
    let Ok(length) = self.len();

    Ok(capacity.wrapping_sub(length))
  }

  pub fn contiguous_window(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(window) = self.window();
    let Ok(capacity) = self.capacity();
    let Ok(idx) = self.get_idx(self.length);

    Ok(cmp::min(window, capacity.wrapping_sub(idx)))
  }

  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    let Ok(length) = self.len();

    crate::explicit_answers::Emptiness::of_count(u64::from(length))
  }

  pub fn is_full(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Fullness, console_core_never::Never> {
    let Ok(window) = self.window();

    Ok(crate::explicit_answers::Fullness::from(window == 0))
  }

  fn get_idx(&self, idx: u32) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(len) = self.capacity();

    Ok(match self.read_at.wrapping_add(idx).checked_rem(len) {
      Some(position) => position,
      None => 0,
    })
  }
}

impl<'a, T: 'a> RingBuffer<'a, T> {
  pub fn enqueue_one_with<'b, R, E, F>(&'b mut self, f: F) -> Result<Result<R, E>, Full>
  where
    F: FnOnce(&'b mut T) -> Result<R, E>,
  {
    {
      let Ok(is_full) = self.is_full();

      match is_full {
        crate::explicit_answers::Fullness::Full => {
          return Err(Full);
        }
        crate::explicit_answers::Fullness::NotFull => {}
      }
    }

    let Ok(index) = self.get_idx(self.length);
    let Ok(position) = console_core_number_conversion::index(index);
    let element = self.storage.get_mut(position).ok_or(Full)?;
    let res = f(element);

    match res {
      Ok(_) => {
        self.length = u32::wrapping_add(self.length, 1);
      }
      Err(error) => return Ok(Err(error)),
    }

    Ok(res)
  }

  pub fn enqueue_one(&mut self) -> Result<&mut T, Full> {
    self.enqueue_one_with(Ok)?
  }

  pub fn dequeue_one_with<'b, R, E, F>(&'b mut self, f: F) -> Result<Result<R, E>, Empty>
  where
    F: FnOnce(&'b mut T) -> Result<R, E>,
  {
    {
      let Ok(is_empty) = self.is_empty();

      match is_empty {
        crate::explicit_answers::Emptiness::Empty => {
          return Err(Empty);
        }
        crate::explicit_answers::Emptiness::NonEmpty => {}
      }
    }

    let Ok(next_at) = self.get_idx(1);
    let Ok(position) = console_core_number_conversion::index(self.read_at);
    let element = self.storage.get_mut(position).ok_or(Empty)?;
    let res = f(element);

    match res {
      Ok(_) => {
        self.length = u32::wrapping_sub(self.length, 1);

        self.read_at = next_at;
      }
      Err(error) => return Ok(Err(error)),
    }

    Ok(res)
  }

  pub fn dequeue_one(&mut self) -> Result<&mut T, Empty> {
    self.dequeue_one_with(Ok)?
  }
}

impl<'a, T: 'a> RingBuffer<'a, T> {
  pub fn enqueue_many_with<'b, R, F>(
    &'b mut self,
    f: F,
  ) -> core::result::Result<(u32, R), console_core_never::Never>
  where
    F: FnOnce(&'b mut [T]) -> (u32, R),
  {
    match self.length {
      0 => {
        self.read_at = 0;
      }
      _ => {}
    }

    let Ok(write_at) = self.get_idx(self.length);
    let Ok(max_size) = self.contiguous_window();
    let (reported, result) = f({
      let Ok(part) = crate::slice_storage::region_mut(
        &mut self.storage,
        write_at..write_at.wrapping_add(max_size),
      );
      part
    });
    let size = reported.min(max_size);

    self.length = u32::wrapping_add(self.length, size);

    Ok((size, result))
  }

  pub fn enqueue_many(
    &mut self,
    size: u32,
  ) -> core::result::Result<&mut [T], console_core_never::Never> {
    let Ok(enqueue_many_with) = self.enqueue_many_with(|buf| {
      let size_2 = cmp::min(size, {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
        length
      });
      (size_2, {
        let Ok(part) = crate::slice_storage::region_mut(buf, ..size_2);
        part
      })
    });

    Ok(enqueue_many_with.1)
  }

  pub fn enqueue_slice(
    &mut self,
    data: &[T],
  ) -> core::result::Result<u32, console_core_never::Never>
  where
    T: Copy,
  {
    let Ok((size_1, data_2)) = self.enqueue_many_with(|buf| {
      let size = cmp::min(
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
          length
        },
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        },
      );
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(buf, ..size);
          part
        },
        {
          let Ok(part) = crate::slice_storage::region(data, ..size);
          part
        },
      );
      (size, {
        let Ok(part) = crate::slice_storage::region(data, size..);
        part
      })
    });
    let Ok((size_2, ())) = self.enqueue_many_with(|buf| {
      let size = cmp::min(
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
          length
        },
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data_2.len());
          length
        },
      );
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(buf, ..size);
          part
        },
        {
          let Ok(part) = crate::slice_storage::region(data_2, ..size);
          part
        },
      );
      (size, ())
    });

    Ok(u32::wrapping_add(size_1, size_2))
  }

  pub fn dequeue_many_with<'b, R, F>(
    &'b mut self,
    f: F,
  ) -> core::result::Result<(u32, R), console_core_never::Never>
  where
    F: FnOnce(&'b mut [T]) -> (u32, R),
  {
    let Ok(capacity) = self.capacity();
    let Ok(length) = self.len();
    let max_size = cmp::min(length, capacity.wrapping_sub(self.read_at));
    let (reported, result) = f({
      let Ok(part) = crate::slice_storage::region_mut(
        &mut self.storage,
        self.read_at..self.read_at.wrapping_add(max_size),
      );
      part
    });
    let size = reported.min(max_size);
    self.read_at = match self.read_at.wrapping_add(size).checked_rem(capacity) {
      Some(next) => next,
      None => 0,
    };

    self.length = u32::wrapping_sub(self.length, size);

    Ok((size, result))
  }

  pub fn dequeue_many(
    &mut self,
    size: u32,
  ) -> core::result::Result<&mut [T], console_core_never::Never> {
    let Ok(dequeue_many_with) = self.dequeue_many_with(move |buf| {
      let size_2 = cmp::min(size, {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
        length
      });
      (size_2, {
        let Ok(part) = crate::slice_storage::region_mut(buf, ..size_2);
        part
      })
    });

    Ok(dequeue_many_with.1)
  }

  pub fn dequeue_slice(
    &mut self,
    data: &mut [T],
  ) -> core::result::Result<u32, console_core_never::Never>
  where
    T: Copy,
  {
    let Ok((size_1, data_2)) = self.dequeue_many_with(move |buf| {
      let size = cmp::min(
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
          length
        },
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        },
      );
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, ..size);
          part
        },
        {
          let Ok(part) = crate::slice_storage::region(buf, ..size);
          part
        },
      );
      (size, {
        let Ok(part) = crate::slice_storage::region_mut(data, size..);
        part
      })
    });
    let Ok((size_2, ())) = self.dequeue_many_with(move |buf| {
      let size = cmp::min(
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf.len());
          length
        },
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data_2.len());
          length
        },
      );
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data_2, ..size);
          part
        },
        {
          let Ok(part) = crate::slice_storage::region(buf, ..size);
          part
        },
      );
      (size, ())
    });

    Ok(u32::wrapping_add(size_1, size_2))
  }
}

impl<'a, T: 'a> RingBuffer<'a, T> {
  pub fn get_unallocated(
    &mut self,
    BufferRegion { offset, mut size }: BufferRegion,
  ) -> core::result::Result<&mut [T], console_core_never::Never> {
    let Ok(start_at) =
      self.get_idx((::core::num::Wrapping(self.length) + ::core::num::Wrapping(offset)).0);

    {
      let match_value = {
        let Ok(window) = self.window();
        offset.cmp(&window)
      };

      match match_value {
        core::cmp::Ordering::Greater => {
          return Ok(&mut []);
        }
        core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
      }
    }

    let Ok(window) = self.window();
    let clamped_window = (::core::num::Wrapping(window) - ::core::num::Wrapping(offset)).0;

    match size.cmp(&clamped_window) {
      core::cmp::Ordering::Greater => size = clamped_window,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    let Ok(capacity) = self.capacity();
    let until_end = capacity.wrapping_sub(start_at);

    match size.cmp(&until_end) {
      core::cmp::Ordering::Greater => size = until_end,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    crate::slice_storage::region_mut(
      &mut self.storage,
      start_at..(::core::num::Wrapping(start_at) + ::core::num::Wrapping(size)).0,
    )
  }

  pub fn write_unallocated(
    &mut self,
    offset: u32,
    data: &[T],
  ) -> core::result::Result<u32, console_core_never::Never>
  where
    T: Copy,
  {
    let (size_1, offset_2, data_2) = {
      let Ok(slice) = self.get_unallocated(BufferRegion {
        offset,
        size: {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        },
      });
      let slice_len = {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(slice.len());
        length
      };
      let Ok(()) = crate::slice_storage::copy(slice, {
        let Ok(part) = crate::slice_storage::region(data, ..slice_len);
        part
      });
      (
        slice_len,
        (::core::num::Wrapping(offset) + ::core::num::Wrapping(slice_len)).0,
        {
          let Ok(part) = crate::slice_storage::region(data, slice_len..);
          part
        },
      )
    };
    let size_2 = {
      let Ok(slice) = self.get_unallocated(BufferRegion {
        offset: offset_2,
        size: {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data_2.len());
          length
        },
      });
      let slice_len = {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(slice.len());
        length
      };
      let Ok(()) = crate::slice_storage::copy(slice, {
        let Ok(part) = crate::slice_storage::region(data_2, ..slice_len);
        part
      });
      slice_len
    };

    Ok((::core::num::Wrapping(size_1) + ::core::num::Wrapping(size_2)).0)
  }

  pub fn enqueue_unallocated(
    &mut self,
    count: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(window) = self.window();
      let count_2 = count.min(window);

      self.length = u32::wrapping_add(self.length, count_2);
    };

    Ok(())
  }

  pub fn get_allocated(
    &self,
    BufferRegion { offset, mut size }: BufferRegion,
  ) -> core::result::Result<&[T], console_core_never::Never> {
    let Ok(start_at) = self.get_idx(offset);

    match offset.cmp(&self.length) {
      core::cmp::Ordering::Greater => {
        return Ok(&[]);
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    let clamped_length = (::core::num::Wrapping(self.length) - ::core::num::Wrapping(offset)).0;

    match size.cmp(&clamped_length) {
      core::cmp::Ordering::Greater => size = clamped_length,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    let Ok(capacity) = self.capacity();
    let until_end = capacity.wrapping_sub(start_at);

    match size.cmp(&until_end) {
      core::cmp::Ordering::Greater => size = until_end,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    crate::slice_storage::region(
      &self.storage,
      start_at..(::core::num::Wrapping(start_at) + ::core::num::Wrapping(size)).0,
    )
  }

  pub fn read_allocated(
    &mut self,
    offset: u32,
    data: &mut [T],
  ) -> core::result::Result<u32, console_core_never::Never>
  where
    T: Copy,
  {
    let Ok(size) = console_core_number_conversion::fitted::<_, u32>(data.len());
    let Ok(first) = self.get_allocated(BufferRegion { offset, size });
    let Ok(copied) = console_core_number_conversion::fitted::<_, u32>(first.len());
    let Ok(()) = crate::slice_storage::copy(data, first);
    let Ok(rest) = crate::slice_storage::region_mut(data, copied..);
    let Ok(second) = self.get_allocated(BufferRegion {
      offset: offset.within_limits_add(copied),
      size: size.within_limits_subtract(copied),
    });
    let Ok(()) = crate::slice_storage::copy(rest, second);
    let Ok(tail) = console_core_number_conversion::fitted::<_, u32>(second.len());
    Ok(copied.within_limits_add(tail))
  }

  pub fn dequeue_allocated(
    &mut self,
    count: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(length) = self.len();
      let count_2 = count.min(length);

      self.length = u32::wrapping_sub(self.length, count_2);

      let Ok(idx) = self.get_idx(count_2);
      self.read_at = idx;
    };

    Ok(())
  }
}

impl<'a, T: 'a> From<SliceStorage<'a, T>> for RingBuffer<'a, T> {
  fn from(slice: SliceStorage<'a, T>) -> RingBuffer<'a, T> {
    let Ok(ring_buffer) = RingBuffer::new(slice);

    ring_buffer
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[test]
  fn test_buffer_length_changes() {
    let Ok(mut ring) = RingBuffer::new(vec![0; 2]);
    let Ok(is_empty) = ring.is_empty();
    assert!(matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(is_full) = ring.is_full();
    assert!(!matches!(is_full, crate::explicit_answers::Fullness::Full));
    let Ok(length) = ring.len();
    assert_eq!(length, 0);
    let Ok(capacity) = ring.capacity();
    assert_eq!(capacity, 2);
    let Ok(window) = ring.window();
    assert_eq!(window, 2);

    ring.length = 1;
    let Ok(ring_is_empty) = ring.is_empty();
    assert!(!matches!(
      ring_is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(ring_is_full) = ring.is_full();
    assert!(!matches!(
      ring_is_full,
      crate::explicit_answers::Fullness::Full
    ));
    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 1);
    let Ok(ring_capacity) = ring.capacity();
    assert_eq!(ring_capacity, 2);
    let Ok(ring_window) = ring.window();
    assert_eq!(ring_window, 1);

    ring.length = 2;
    assert!(!matches!(
      {
        let Ok(explicit_value) = ring.is_empty();
        explicit_value
      },
      crate::explicit_answers::Emptiness::Empty
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = ring.is_full();
        explicit_value
      },
      crate::explicit_answers::Fullness::Full
    ));
    assert_eq!(
      {
        let Ok(explicit_value) = ring.len();
        explicit_value
      },
      2
    );
    assert_eq!(
      {
        let Ok(explicit_value) = ring.capacity();
        explicit_value
      },
      2
    );
    assert_eq!(
      {
        let Ok(explicit_value) = ring.window();
        explicit_value
      },
      0
    );
  }

  #[test]
  fn test_buffer_enqueue_dequeue_one_with() -> ::core::result::Result<(), crate::storage::Full> {
    let Ok(mut ring) = RingBuffer::new(vec![0; 5]);
    assert_eq!(ring.dequeue_one_with(|_| Err::<(), ()>(())), Err(Empty));

    assert!(matches!(ring.enqueue_one_with(Ok::<_, ()>), Ok(Ok(_))));
    let Ok(is_empty) = ring.is_empty();
    assert!(!matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(is_full) = ring.is_full();
    assert!(!matches!(is_full, crate::explicit_answers::Fullness::Full));

    for i in 1..5 {
      assert!(matches!(
        ring.enqueue_one_with(|e| {
          *e = i;
          Ok::<_, ()>(())
        }),
        Ok(Ok(_))
      ));
      let Ok(ring_is_empty) = ring.is_empty();
      assert!(!matches!(
        ring_is_empty,
        crate::explicit_answers::Emptiness::Empty
      ));
    }

    let Ok(ring_is_full) = ring.is_full();
    assert!(matches!(
      ring_is_full,
      crate::explicit_answers::Fullness::Full
    ));
    assert_eq!(ring.enqueue_one_with(|_| Err::<(), ()>(())), Err(Full));

    for i in 0..5 {
      assert_eq!(ring.dequeue_one_with(|e| Ok::<_, ()>(*e)), Ok(Ok(i)));
      assert!(!matches!(
        {
          let Ok(explicit_value) = ring.is_full();
          explicit_value
        },
        crate::explicit_answers::Fullness::Full
      ));
    }

    assert_eq!(ring.dequeue_one_with(|_| Err::<(), ()>(())), Err(Empty));
    let Ok(ring_is_empty) = ring.is_empty();
    assert!(matches!(
      ring_is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    Ok(())
  }

  #[test]
  fn test_buffer_enqueue_dequeue_one() -> ::core::result::Result<(), crate::storage::Full> {
    let Ok(mut ring) = RingBuffer::new(vec![0; 5]);
    assert_eq!(ring.dequeue_one(), Err(Empty));

    ring.enqueue_one()?;
    let Ok(is_empty) = ring.is_empty();
    assert!(!matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(is_full) = ring.is_full();
    assert!(!matches!(is_full, crate::explicit_answers::Fullness::Full));

    for i in 1..5 {
      let entry = ring.enqueue_one()?;
      *entry = i;
      let Ok(ring_is_empty) = ring.is_empty();
      assert!(!matches!(
        ring_is_empty,
        crate::explicit_answers::Emptiness::Empty
      ));
    }

    let Ok(ring_is_full) = ring.is_full();
    assert!(matches!(
      ring_is_full,
      crate::explicit_answers::Fullness::Full
    ));
    assert_eq!(ring.enqueue_one(), Err(Full));

    for i in 0..5 {
      assert_eq!(ring.dequeue_one().map(|entry| *entry), Ok(i));
      assert!(!matches!(
        {
          let Ok(explicit_value) = ring.is_full();
          explicit_value
        },
        crate::explicit_answers::Fullness::Full
      ));
    }

    assert_eq!(ring.dequeue_one(), Err(Empty));
    let Ok(ring_is_empty) = ring.is_empty();
    assert!(matches!(
      ring_is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    Ok(())
  }

  #[test]
  fn test_buffer_enqueue_many_with() -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(result) = ring.enqueue_many_with(|buf| {
      assert_eq!(buf.len(), 12);
      let Ok(()) = crate::slice_storage::copy(buf, b"ab");
      (2, true)
    });
    assert_eq!(result, (2, true));
    assert_eq!(ring.len(), Ok(2));
    assert_eq!(ring.storage.as_ref(), b"ab..........");

    for (available, bytes, written, length, expected) in [
      (10, b"cdXX", 2, 4, b"abcdXX......"),
      (8, b"efgh", 4, 8, b"abcdefgh...."),
    ] {
      let Ok(_) = ring.enqueue_many_with(|buf| {
        assert_eq!(buf.len(), available);
        let Ok(()) = crate::slice_storage::copy(buf, bytes);
        (written, ())
      });
      assert_eq!(ring.len(), Ok(length));
      assert_eq!(ring.storage.as_ref(), expected);
    }

    for _ in 0..4 {
      let item = ring.dequeue_one()?;
      *item = b'.';
    }

    assert_eq!(ring.len(), Ok(4));
    assert_eq!(ring.storage.as_ref(), b"....efgh....");

    for (bytes, length, expected) in [
      (b"ijkl", 8, b"....efghijkl"),
      (b"abcd", 12, b"abcdefghijkl"),
    ] {
      let Ok(_) = ring.enqueue_many_with(|buf| {
        assert_eq!(buf.len(), 4);
        let Ok(()) = crate::slice_storage::copy(buf, bytes);
        (4, ())
      });
      assert_eq!(ring.len(), Ok(length));
      assert_eq!(ring.storage.as_ref(), expected);
    }

    test_ring(&mut ring)
  }

  #[cfg(test)]
  fn test_ring(
    ring: &mut RingBuffer<'_, u8>,
  ) -> ::core::result::Result<(), crate::storage::Empty> {
    for _ in 0..4 {
      let item = ring.dequeue_one()?;
      *item = b'.';
    }

    assert_eq!(ring.len(), Ok(8));
    assert_eq!(ring.storage.as_ref(), b"abcd....ijkl");
    Ok(())
  }

  #[test]
  fn test_buffer_enqueue_many() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(enqueue_many) = ring.enqueue_many(8);
    let Ok(()) = crate::slice_storage::copy(enqueue_many, b"abcdefgh");
    let Ok(length) = ring.len();
    assert_eq!(length, 8);
    assert_eq!(ring.storage.as_ref(), b"abcdefgh....");

    let Ok(ring_enqueue_many) = ring.enqueue_many(8);
    let Ok(()) = crate::slice_storage::copy(ring_enqueue_many, b"ijkl");
    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 12);
    assert_eq!(ring.storage.as_ref(), b"abcdefghijkl");
  }

  #[test]
  fn test_buffer_enqueue_slice() -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(enqueue_slice) = ring.enqueue_slice(b"abcdefgh");
    assert_eq!(enqueue_slice, 8);
    let Ok(length) = ring.len();
    assert_eq!(length, 8);
    assert_eq!(ring.storage.as_ref(), b"abcdefgh....");

    for _ in 0..4 {
      let byte = ring.dequeue_one()?;
      *byte = b'.';
    }

    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 4);
    assert_eq!(ring.storage.as_ref(), b"....efgh....");

    let Ok(ring_enqueue_slice) = ring.enqueue_slice(b"ijklabcd");
    assert_eq!(ring_enqueue_slice, 8);
    assert_eq!(
      {
        let Ok(explicit_value) = ring.len();
        explicit_value
      },
      12
    );
    assert_eq!(ring.storage.as_ref(), b"abcdefghijkl");
    Ok(())
  }

  #[test]
  fn test_buffer_dequeue_many_with() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(enqueue_slice) = ring.enqueue_slice(b"abcdefghijkl");
    assert_eq!(enqueue_slice, 12);

    let Ok(dequeue_many_with) = ring.dequeue_many_with(move |buf| {
      assert_eq!(buf, b"abcdefghijkl");
      let Ok(()) = crate::slice_storage::copy(buf, b"....");
      (4, true)
    });
    assert_eq!(dequeue_many_with, (4, true));
    let Ok(length) = ring.len();
    assert_eq!(length, 8);
    assert_eq!(ring.storage.as_ref(), b"....efghijkl");

    let Ok(_) = ring.dequeue_many_with(move |buf| {
      assert_eq!(buf, b"efghijkl");
      let Ok(()) = crate::slice_storage::copy(buf, b"....");
      (4, ())
    });
    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 4);
    assert_eq!(ring.storage.as_ref(), b"........ijkl");

    let Ok(ring_enqueue_slice) = ring.enqueue_slice(b"abcd");
    assert_eq!(ring_enqueue_slice, 4);
    assert_eq!(
      {
        let Ok(explicit_value) = ring.len();
        explicit_value
      },
      8
    );

    let Ok(_) = ring.dequeue_many_with(move |buf| {
      assert_eq!(buf, b"ijkl");
      let Ok(()) = crate::slice_storage::copy(buf, b"....");
      (4, ())
    });
    let Ok(_) = ring.dequeue_many_with(move |buf| {
      assert_eq!(buf, b"abcd");
      let Ok(()) = crate::slice_storage::copy(buf, b"....");
      (4, ())
    });
    assert_eq!(
      {
        let Ok(explicit_value) = ring.len();
        explicit_value
      },
      0
    );
    assert_eq!(ring.storage.as_ref(), b"............");
  }

  #[test]
  fn test_buffer_dequeue_many() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(enqueue_slice) = ring.enqueue_slice(b"abcdefghijkl");
    assert_eq!(enqueue_slice, 12);

    {
      let Ok(buf) = ring.dequeue_many(8);
      assert_eq!(buf, b"abcdefgh");
      let Ok(()) = crate::slice_storage::copy(buf, b"........");
    }

    let Ok(length) = ring.len();
    assert_eq!(length, 4);
    assert_eq!(ring.storage.as_ref(), b"........ijkl");

    {
      let Ok(buf) = ring.dequeue_many(8);
      assert_eq!(buf, b"ijkl");
      let Ok(()) = crate::slice_storage::copy(buf, b"....");
    }

    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 0);
    assert_eq!(ring.storage.as_ref(), b"............");
  }

  #[test]
  fn test_buffer_dequeue_slice() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(enqueue_slice) = ring.enqueue_slice(b"abcdefghijkl");
    assert_eq!(enqueue_slice, 12);

    {
      let mut buf = [0; 8];
      let Ok(dequeue_slice) = ring.dequeue_slice({
        let _explicit_part = &mut buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      });
      assert_eq!(dequeue_slice, 8);
      assert_eq!(buf.as_slice(), b"abcdefgh");
      let Ok(length) = ring.len();
      assert_eq!(length, 4);
    }

    let Ok(ring_enqueue_slice) = ring.enqueue_slice(b"abcd");
    assert_eq!(ring_enqueue_slice, 4);

    {
      let mut buf = [0; 8];
      let Ok(dequeue_slice) = ring.dequeue_slice({
        let _explicit_part = &mut buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      });
      assert_eq!(dequeue_slice, 8);
      assert_eq!(buf.as_slice(), b"ijklabcd");
      let Ok(length) = ring.len();
      assert_eq!(length, 0);
    }
  }

  #[test]
  fn test_buffer_get_unallocated() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(unallocated) = ring.get_unallocated(BufferRegion {
      offset: 16,
      size: 4,
    });
    assert_eq!(unallocated, b"");

    {
      let Ok(buf) = ring.get_unallocated(BufferRegion { offset: 0, size: 4 });
      let Ok(()) = crate::slice_storage::copy(buf, b"abcd");
    }

    assert_eq!(ring.storage.as_ref(), b"abcd........");

    let Ok(buf_enqueued) = ring.enqueue_many(4);
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buf_enqueued.len());
        length
      },
      4
    );
    let Ok(length) = ring.len();
    assert_eq!(length, 4);

    {
      let Ok(buf) = ring.get_unallocated(BufferRegion { offset: 4, size: 8 });
      let Ok(()) = crate::slice_storage::copy(buf, b"ijkl");
    }

    assert_eq!(ring.storage.as_ref(), b"abcd....ijkl");

    let Ok(enqueue_many) = ring.enqueue_many(8);
    let Ok(()) = crate::slice_storage::copy(enqueue_many, b"EFGHIJKL");
    let Ok(dequeue_many) = ring.dequeue_many(4);
    let Ok(()) = crate::slice_storage::copy(dequeue_many, b"abcd");
    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 8);
    assert_eq!(ring.storage.as_ref(), b"abcdEFGHIJKL");

    {
      let Ok(buf) = ring.get_unallocated(BufferRegion { offset: 0, size: 8 });
      let Ok(()) = crate::slice_storage::copy(buf, b"ABCD");
    }

    assert_eq!(ring.storage.as_ref(), b"ABCDEFGHIJKL");
  }

  #[test]
  fn test_buffer_write_unallocated() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);
    let Ok(enqueue_many) = ring.enqueue_many(6);
    let Ok(()) = crate::slice_storage::copy(enqueue_many, b"abcdef");
    let Ok(dequeue_many) = ring.dequeue_many(6);
    let Ok(()) = crate::slice_storage::copy(dequeue_many, b"ABCDEF");

    let Ok(write_unallocated) = ring.write_unallocated(0, b"ghi");
    assert_eq!(write_unallocated, 3);
    let Ok(unallocated) = ring.get_unallocated(BufferRegion { offset: 0, size: 3 });
    assert_eq!(unallocated, b"ghi");

    let Ok(ring_write_unallocated) = ring.write_unallocated(3, b"jklmno");
    assert_eq!(ring_write_unallocated, 6);
    let Ok(ring_unallocated) = ring.get_unallocated(BufferRegion { offset: 3, size: 3 });
    assert_eq!(ring_unallocated, b"jkl");

    assert_eq!(
      {
        let Ok(explicit_value) = ring.write_unallocated(9, b"pqrstu");
        explicit_value
      },
      3
    );
    assert_eq!(
      {
        let Ok(explicit_value) = ring.get_unallocated(BufferRegion { offset: 9, size: 3 });
        explicit_value
      },
      b"pqr"
    );
  }

  #[test]
  fn test_buffer_get_allocated() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);

    let Ok(allocated) = ring.get_allocated(BufferRegion {
      offset: 16,
      size: 4,
    });
    assert_eq!(allocated, b"");
    let Ok(ring_allocated) = ring.get_allocated(BufferRegion { offset: 0, size: 4 });
    assert_eq!(ring_allocated, b"");

    let Ok(len_enqueued) = ring.enqueue_slice(b"abcd");
    assert_eq!(
      {
        let Ok(explicit_value) = ring.get_allocated(BufferRegion { offset: 0, size: 8 });
        explicit_value
      },
      b"abcd"
    );
    assert_eq!(len_enqueued, 4);

    let Ok(len_enqueued_2) = ring.enqueue_slice(b"efghijkl");
    let Ok(dequeue_many) = ring.dequeue_many(4);
    let Ok(()) = crate::slice_storage::copy(dequeue_many, b"....");
    assert_eq!(
      {
        let Ok(explicit_value) = ring.get_allocated(BufferRegion { offset: 4, size: 8 });
        explicit_value
      },
      b"ijkl"
    );
    assert_eq!(len_enqueued_2, 8);

    let Ok(len_enqueued_3) = ring.enqueue_slice(b"abcd");
    assert_eq!(
      {
        let Ok(explicit_value) = ring.get_allocated(BufferRegion { offset: 4, size: 8 });
        explicit_value
      },
      b"ijkl"
    );
    assert_eq!(len_enqueued_3, 4);
  }

  #[test]
  fn test_buffer_read_allocated() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 12]);
    let Ok(enqueue_many) = ring.enqueue_many(12);
    let Ok(()) = crate::slice_storage::copy(enqueue_many, b"abcdefghijkl");

    let mut data = [0; 6];
    let Ok(allocated) = ring.read_allocated(0, {
      let _explicit_part = &mut data;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    assert_eq!(allocated, 6);
    assert_eq!(data.as_slice(), b"abcdef");

    let Ok(dequeue_many) = ring.dequeue_many(6);
    let Ok(()) = crate::slice_storage::copy(dequeue_many, b"ABCDEF");
    let Ok(ring_enqueue_many) = ring.enqueue_many(3);
    let Ok(()) = crate::slice_storage::copy(ring_enqueue_many, b"mno");

    let mut data_2 = [0; 6];
    let Ok(ring_allocated) = ring.read_allocated(3, {
      let _explicit_part = &mut data_2;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    assert_eq!(ring_allocated, 6);
    assert_eq!(data_2.as_slice(), b"jklmno");

    let mut data_3 = [0; 6];
    assert_eq!(
      ({
        let Ok(explicit_value) = ring.read_allocated(6, {
          let _explicit_part = &mut data_3;
          let _explicit_slice: &mut [_] = _explicit_part;
          _explicit_slice
        });
        explicit_value
      }),
      3
    );
    assert_eq!(data_3.as_slice(), b"mno\x00\x00\x00");
  }

  #[test]
  fn test_buffer_with_no_capacity() {
    let Ok(mut no_capacity) = RingBuffer::<u8>::new(vec![]);

    let Ok(unallocated) = no_capacity.get_unallocated(BufferRegion { offset: 0, size: 0 });
    assert_eq!(unallocated, &[0_u8; 0]);
    let Ok(allocated) = no_capacity.get_allocated(BufferRegion { offset: 0, size: 0 });
    assert_eq!(allocated, &[0_u8; 0]);
    let Ok(()) = no_capacity.dequeue_allocated(0);
    let Ok(enqueue_many) = no_capacity.enqueue_many(0);
    assert_eq!(enqueue_many, &[0_u8; 0]);
    assert_eq!(no_capacity.enqueue_one(), Err(Full));
    let Ok(contiguous_window) = no_capacity.contiguous_window();
    assert_eq!(contiguous_window, 0);
  }

  #[test]
  fn test_buffer_write_wholly() {
    let Ok(mut ring) = RingBuffer::new(vec![b'.'; 8]);
    let Ok(enqueue_many) = ring.enqueue_many(2);
    let Ok(()) = crate::slice_storage::copy(enqueue_many, b"ab");
    let Ok(ring_enqueue_many) = ring.enqueue_many(2);
    let Ok(()) = crate::slice_storage::copy(ring_enqueue_many, b"cd");
    let Ok(length) = ring.len();
    assert_eq!(length, 4);
    let Ok(buf_dequeued) = ring.dequeue_many(4);
    assert_eq!(buf_dequeued, b"abcd");
    let Ok(ring_length) = ring.len();
    assert_eq!(ring_length, 0);

    let Ok(large) = ring.enqueue_many(8);
    assert_eq!(
      {
        let Ok(length_2) = console_core_number_conversion::fitted::<_, u32>(large.len());
        length_2
      },
      8
    );
  }
}
