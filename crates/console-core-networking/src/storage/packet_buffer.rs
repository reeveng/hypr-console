use crate::slice_storage::SliceStorage;
use crate::storage::BufferRegion;
use console_core_arithmetic::WithinLimitsSubtract;

use crate::storage::{Full, RingBuffer};

use super::Empty;

#[derive(Debug, Clone, Copy)]
pub struct PacketMetadata<H> {
  size: u32,
  header: Option<H>,
}

impl<H> PacketMetadata<H> {
  pub const EMPTY: PacketMetadata<H> = PacketMetadata {
    size: 0,
    header: None,
  };

  fn padding(size: u32) -> core::result::Result<PacketMetadata<H>, console_core_never::Never> {
    Ok(PacketMetadata { size, header: None })
  }

  fn packet(
    size: u32,
    header: H,
  ) -> core::result::Result<PacketMetadata<H>, console_core_never::Never> {
    Ok(PacketMetadata {
      size,
      header: Some(header),
    })
  }

  fn is_padding(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Padding, console_core_never::Never> {
    Ok(crate::explicit_answers::Padding::from(
      self.header.is_none(),
    ))
  }
}

#[derive(Debug)]
pub struct PacketBuffer<'a, H: 'a> {
  metadata_ring: RingBuffer<'a, PacketMetadata<H>>,
  payload_ring: RingBuffer<'a, u8>,
}

impl<'a, H> PacketBuffer<'a, H> {
  pub fn new<MS, PS>(
    metadata_storage: MS,
    payload_storage: PS,
  ) -> core::result::Result<PacketBuffer<'a, H>, console_core_never::Never>
  where
    MS: Into<SliceStorage<'a, PacketMetadata<H>>>,
    PS: Into<SliceStorage<'a, u8>>,
  {
    let Ok(metadata_ring) = RingBuffer::new(metadata_storage);
    let Ok(payload_ring) = RingBuffer::new(payload_storage);

    Ok(PacketBuffer {
      metadata_ring,
      payload_ring,
    })
  }

  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    self.metadata_ring.is_empty()
  }

  pub fn is_full(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Fullness, console_core_never::Never> {
    self.metadata_ring.is_full()
  }

  fn reserve(&mut self, size: u32) -> Result<(), Full> {
    let Ok(window) = self.reserve_window();
    let Ok(contiguous) = self.payload_ring.contiguous_window();
    let Ok(slots) = self.metadata_ring.window();

    match (slots, contiguous.cmp(&size)) {
      (0, _) => Err(Full),
      (_, core::cmp::Ordering::Equal | core::cmp::Ordering::Greater) => Ok(()),
      (1, core::cmp::Ordering::Less) => Err(Full),
      (2.., core::cmp::Ordering::Less) => {
        match window.within_limits_subtract(contiguous).cmp(&size) {
          core::cmp::Ordering::Less => return Err(Full),
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
        }

        self.reserve_with_contiguous(contiguous)
      }
    }
  }

  fn reserve_with_contiguous(&mut self, contiguous: u32) -> Result<(), Full> {
    let Ok(padding) = PacketMetadata::padding(contiguous);
    let slot = self.metadata_ring.enqueue_one()?;
    *slot = padding;
    let Ok(_padding_bytes) = self.payload_ring.enqueue_many(contiguous);
    Ok(())
  }

  fn reserve_window(&mut self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(empty) = self.payload_ring.is_empty();

    match empty {
      crate::explicit_answers::Emptiness::Empty => {
        let Ok(()) = self.payload_ring.clear();
      }
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    self.payload_ring.window()
  }

  pub fn enqueue(&mut self, size: u32, header: H) -> Result<&mut [u8], Full> {
    self.reserve(size)?;
    let Ok(packet) = PacketMetadata::packet(size, header);
    let slot = self.metadata_ring.enqueue_one()?;
    *slot = packet;

    let Ok(payload_buf) = self.payload_ring.enqueue_many(size);
    Ok(payload_buf)
  }

  pub fn enqueue_with_infallible<'b, F>(
    &'b mut self,
    max_size: u32,
    header: H,
    f: F,
  ) -> Result<u32, Full>
  where
    F: FnOnce(&'b mut [u8]) -> u32,
  {
    self.reserve(max_size)?;
    let metadata_slot = self.metadata_ring.enqueue_one()?;

    let Ok((size, _)) = self.payload_ring.enqueue_many_with(|data| {
      (
        f({
          let Ok(part) = crate::slice_storage::region_mut(data, ..max_size);
          part
        })
        .min(max_size),
        (),
      )
    });

    let Ok(packet) = PacketMetadata::packet(size, header);
    *metadata_slot = packet;

    Ok(size)
  }

  fn dequeue_padding(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let payload_ring = &mut self.payload_ring;
      let padding = self.metadata_ring.dequeue_one_with(move |metadata| {
        let Ok(is_padding) = metadata.is_padding();

        match is_padding {
          crate::explicit_answers::Padding::Padding => {
            let Ok(_buf_dequeued) = payload_ring.dequeue_many(metadata.size);
            Ok(())
          }
          crate::explicit_answers::Padding::Payload => Err(()),
        }
      });

      match padding {
        Ok(Ok(())) => {}
        Ok(Err(())) | Err(Empty) => return Ok(()),
      }
    };

    Ok(())
  }

  pub fn dequeue_with<'c, R, E, F>(&'c mut self, f: F) -> Result<Result<R, E>, Empty>
  where
    F: FnOnce(&mut H, &'c mut [u8]) -> Result<R, E>,
  {
    let Ok(()) = self.dequeue_padding();

    let result = self.dequeue_payload(f)?;

    match result {
      Ok(value) => Ok(Ok(value)),
      Err(Ok(error)) => Ok(Err(error)),
      Err(Err(empty)) => Err(empty),
    }
  }

  fn dequeue_payload<'c, R, E, F>(
    &'c mut self,
    f: F,
  ) -> Result<core::result::Result<R, core::result::Result<E, Empty>>, Empty>
  where
    F: FnOnce(&mut H, &'c mut [u8]) -> Result<R, E>,
  {
    let payload_ring = &mut self.payload_ring;
    self.metadata_ring.dequeue_one_with(move |metadata| {
      let size = metadata.size;
      let header = metadata.header.as_mut().ok_or(Err(Empty))?;
      let Ok((_, outcome)) = payload_ring.dequeue_many_with(move |payload| {
        let Ok(bytes) = crate::slice_storage::region_mut(payload, ..size);

        match f(header, bytes) {
          Ok(value) => (size, Ok(value)),
          Err(error) => (0, Err(Ok(error))),
        }
      });
      outcome
    })
  }

  pub fn dequeue(&mut self) -> Result<(H, &mut [u8]), Empty> {
    let Ok(()) = self.dequeue_padding();

    let meta = self.metadata_ring.dequeue_one()?;

    let Ok(payload_buf) = self.payload_ring.dequeue_many(meta.size);
    let header = meta.header.take().ok_or(Empty)?;
    Ok((header, payload_buf))
  }

  pub fn peek(&mut self) -> Result<(&H, &[u8]), Empty> {
    let Ok(()) = self.dequeue_padding();

    let Ok(allocated) = self
      .metadata_ring
      .get_allocated(BufferRegion { offset: 0, size: 1 });

    match allocated.first() {
      Some(metadata) => {
        let header = metadata.header.as_ref().ok_or(Empty)?;
        Ok((header, {
          let Ok(explicit_value) = self.payload_ring.get_allocated(BufferRegion {
            offset: 0,
            size: metadata.size,
          });
          explicit_value
        }))
      }
      None => Err(Empty),
    }
  }

  pub fn packet_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.metadata_ring.capacity()
  }

  pub fn payload_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.payload_ring.capacity()
  }

  pub fn payload_bytes_count(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.payload_ring.len()
  }

  pub(crate) fn reset(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.payload_ring.clear();
      let Ok(()) = self.metadata_ring.clear();
    };

    Ok(())
  }
}

#[cfg(test)]
mod test {
  use super::*;

  fn buffer() -> core::result::Result<PacketBuffer<'static, ()>, console_core_never::Never> {
    let Ok(packet_buffer) = PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0u8; 16]);

    Ok(packet_buffer)
  }

  #[test]
  fn wrapping_needs_space_for_padding_and_metadata() {
    let Ok(mut queue) = PacketBuffer::new(vec![PacketMetadata::EMPTY; 2], vec![0u8; 8]);
    assert_eq!(queue.enqueue(4, ()).map(|_| ()), Ok(()));
    assert_eq!(queue.enqueue(3, ()).map(|_| ()), Ok(()));
    assert_eq!(queue.dequeue().map(|_| ()), Ok(()));
    assert_eq!(queue.enqueue(2, ()), Err(Full));
    assert_eq!(queue.payload_bytes_count(), Ok(3));
    assert_eq!(queue.enqueue(1, ()).map(|_| ()), Ok(()));
  }

  #[test]
  fn test_simple() -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut buffer) = buffer();
    assert_eq!(
      buffer
        .enqueue(6, ())
        .map(|target| crate::slice_storage::copy(target, b"abcdef")),
      Ok(Ok(()))
    );
    assert_eq!(buffer.enqueue(16, ()), Err(Full));
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 1);
    let (_, dequeued) = buffer.dequeue()?;
    assert_eq!(dequeued, b"abcdef".as_slice());
    assert_eq!(buffer.dequeue(), Err(Empty));
    Ok(())
  }

  #[test]
  fn test_peek() -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.peek(), Err(Empty));
    assert_eq!(
      buffer
        .enqueue(6, ())
        .map(|target| crate::slice_storage::copy(target, b"abcdef")),
      Ok(Ok(()))
    );
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 1);
    let (_, peeked) = buffer.peek()?;
    assert_eq!(peeked, b"abcdef".as_slice());
    let (_, dequeued) = buffer.dequeue()?;
    assert_eq!(dequeued, b"abcdef".as_slice());
    assert_eq!(buffer.peek(), Err(Empty));
    Ok(())
  }

  #[test]
  fn test_padding() -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(6, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(8, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    assert_eq!(
      buffer
        .enqueue(4, ())
        .map(|target| crate::slice_storage::copy(target, b"abcd")),
      Ok(Ok(()))
    );
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 3);
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));

    let (_, dequeued) = buffer.dequeue()?;
    assert_eq!(dequeued, b"abcd".as_slice());
    let Ok(buffer_length) = buffer.metadata_ring.len();
    assert_eq!(buffer_length, 0);
    Ok(())
  }

  #[test]
  fn test_padding_with_large_payload() -> ::core::result::Result<(), crate::storage::Full> {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(12, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));

    {
      let target = buffer.enqueue(12, ())?;
      let Ok(()) = crate::slice_storage::copy(target, b"abcdefghijkl");
    };

    Ok(())
  }

  #[test]
  fn test_dequeue_with() -> ::core::result::Result<(), crate::storage::Full> {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(6, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(8, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    let target = buffer.enqueue(4, ())?;
    let Ok(()) = crate::slice_storage::copy(target, b"abcd");
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 3);
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));

    assert!(matches!(
      buffer.dequeue_with(|_, _| Result::<(), u32>::Err(123)),
      Ok(Err(123))
    ));
    let Ok(buffer_length) = buffer.metadata_ring.len();
    assert_eq!(buffer_length, 1);

    assert_eq!(
      buffer.dequeue_with(|&mut (), payload| {
        assert_eq!(payload, b"abcd".as_slice());
        Result::<(), ()>::Ok(())
      }),
      Ok(Ok(()))
    );
    assert_eq!(
      {
        let Ok(explicit_value) = buffer.metadata_ring.len();
        explicit_value
      },
      0
    );
    Ok(())
  }

  #[test]
  fn test_metadata_full_empty() {
    let Ok(mut buffer) = buffer();
    let Ok(is_empty) = buffer.is_empty();
    assert!(matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(is_full) = buffer.is_full();
    assert!(!matches!(is_full, crate::explicit_answers::Fullness::Full));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    let Ok(buffer_is_empty) = buffer.is_empty();
    assert!(!matches!(
      buffer_is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    let Ok(buffer_is_full) = buffer.is_full();
    assert!(!matches!(
      buffer_is_full,
      crate::explicit_answers::Fullness::Full
    ));
    assert!(!matches!(
      {
        let Ok(explicit_value) = buffer.is_empty();
        explicit_value
      },
      crate::explicit_answers::Emptiness::Empty
    ));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    assert!(matches!(
      {
        let Ok(explicit_value) = buffer.is_full();
        explicit_value
      },
      crate::explicit_answers::Fullness::Full
    ));
    assert!(!matches!(
      {
        let Ok(explicit_value) = buffer.is_empty();
        explicit_value
      },
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 4);
    assert_eq!(buffer.enqueue(1, ()), Err(Full));
  }

  #[test]
  fn test_window_too_small() {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(4, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(8, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(16, ()), Err(Full));
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 1);
  }

  #[test]
  fn test_contiguous_window_too_small() {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(4, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(8, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(8, ()), Err(Full));
    let Ok(length) = buffer.metadata_ring.len();
    assert_eq!(length, 1);
  }

  #[test]
  fn test_contiguous_window_wrap() {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(15, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(16, ()).map(|_| ()), Ok(()));
  }

  #[test]
  fn test_capacity_too_small() {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(32, ()), Err(Full));
  }

  #[test]
  fn test_contig_window_prioritized() {
    let Ok(mut buffer) = buffer();
    assert_eq!(buffer.enqueue(4, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.dequeue().map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(5, ()).map(|_| ()), Ok(()));
  }

  #[test]
  fn test_enqueue_fallible_full_metadata_fn_not_called()
  -> ::core::result::Result<(), crate::storage::Empty> {
    let Ok(mut buffer) = PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0u8; 16]);

    assert_eq!(buffer.enqueue(12, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    assert_eq!(buffer.enqueue(1, ()).map(|_| ()), Ok(()));
    let dequeued_buf = buffer.dequeue()?;
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(dequeued_buf.1.len());
        length
      },
      12
    );

    let called = core::cell::Cell::new(false);
    let outcome = buffer.enqueue_with_infallible(5, (), |_| {
      called.set(true);
      0
    });
    assert!(matches!(outcome, Err(Full)));
    assert!(!called.get());
    Ok(())
  }

  #[test]
  fn clear() {
    let Ok(mut buffer) = buffer();

    let Ok(is_empty) = buffer.is_empty();
    assert!(matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    assert_eq!(buffer.enqueue(6, ()).map(|_| ()), Ok(()));

    let Ok(buffer_is_empty) = buffer.is_empty();
    assert!(!matches!(
      buffer_is_empty,
      crate::explicit_answers::Emptiness::Empty
    ));
    let Ok(()) = buffer.reset();
    assert!(matches!(
      {
        let Ok(explicit_value) = buffer.is_empty();
        explicit_value
      },
      crate::explicit_answers::Emptiness::Empty
    ));
  }
}
