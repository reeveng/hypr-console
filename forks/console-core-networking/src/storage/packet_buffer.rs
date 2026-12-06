use crate::slice_storage::SliceStorage;

use crate::storage::{Full, RingBuffer};

use super::Empty;

/// Size and header of a packet.
#[derive(Debug, Clone, Copy)]
pub struct PacketMetadata<H> {
  size: usize,
  header: Option<H>,
}

impl<H> PacketMetadata<H> {
  /// Empty packet description.
  pub const EMPTY: PacketMetadata<H> = PacketMetadata {
    size: 0,
    header: None,
  };

  #[must_use]
  fn padding(size: usize) -> PacketMetadata<H> {
    PacketMetadata {
      size: size,
      header: None,
    }
  }

  #[must_use]
  fn packet(size: usize, header: H) -> PacketMetadata<H> {
    PacketMetadata {
      size: size,
      header: Some(header),
    }
  }

  #[must_use]
  fn is_padding(&self) -> bool {
    self.header.is_none()
  }
}

/// An UDP packet ring buffer.
#[derive(Debug)]
pub struct PacketBuffer<'a, H: 'a> {
  metadata_ring: RingBuffer<'a, PacketMetadata<H>>,
  payload_ring: RingBuffer<'a, u8>,
}

impl<'a, H> PacketBuffer<'a, H> {
  /// Create a new packet buffer with the provided metadata and payload storage.
  ///
  /// Metadata storage limits the maximum _number_ of packets in the buffer and payload
  /// storage limits the maximum _total size_ of packets.
  #[must_use]
  pub fn new<MS, PS>(metadata_storage: MS, payload_storage: PS) -> PacketBuffer<'a, H>
  where
    MS: Into<SliceStorage<'a, PacketMetadata<H>>>,
    PS: Into<SliceStorage<'a, u8>>,
  {
    PacketBuffer {
      metadata_ring: RingBuffer::new(metadata_storage),
      payload_ring: RingBuffer::new(payload_storage),
    }
  }

  /// Query whether the buffer is empty.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.metadata_ring.is_empty()
  }

  /// Query whether the buffer is full.
  #[must_use]
  pub fn is_full(&self) -> bool {
    self.metadata_ring.is_full()
  }

  /// Enqueue a single packet with the given header into the buffer, and
  /// return a reference to its payload, or return `Err(Full)`
  /// if the buffer is full.
  pub fn enqueue(&mut self, size: usize, header: H) -> Result<&mut [u8], Full> {
    match {
      ::core::primitive::bool::then_some(
        self.payload_ring.capacity() < size || self.metadata_ring.is_full(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(Full);
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.payload_ring.is_empty(), ()) } {
      ::core::option::Option::Some(()) => {
        self.payload_ring.clear();
      }
      ::core::option::Option::None => {}
    }

    let window = self.payload_ring.window();
    let contig_window = self.payload_ring.contiguous_window();

    match { ::core::primitive::bool::then_some(window < size, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Full);
      }
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(contig_window < size, ()) } {
          ::core::option::Option::Some(()) => {
            match { ::core::primitive::bool::then_some(window - contig_window < size, ()) } {
              ::core::option::Option::Some(()) => {
                return Err(Full);
              }
              ::core::option::Option::None => {
                *self.metadata_ring.enqueue_one()? = PacketMetadata::padding(contig_window);

                let _buf_enqueued = self.payload_ring.enqueue_many(contig_window);
              }
            }
          }
          ::core::option::Option::None => {}
        }
      }
    }

    *self.metadata_ring.enqueue_one()? = PacketMetadata::packet(size, header);

    let payload_buf = self.payload_ring.enqueue_many(size);
    debug_assert!(payload_buf.len() == size);
    Ok(payload_buf)
  }

  /// Call `f` with a packet from the buffer large enough to fit `max_size` bytes. The packet
  /// is shrunk to the size returned from `f` and enqueued into the buffer.
  pub fn enqueue_with_infallible<'b, F>(
    &'b mut self,
    max_size: usize,
    header: H,
    f: F,
  ) -> Result<usize, Full>
  where
    F: FnOnce(&'b mut [u8]) -> usize,
  {
    match {
      ::core::primitive::bool::then_some(
        self.payload_ring.capacity() < max_size || self.metadata_ring.is_full(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(Full);
      }
      ::core::option::Option::None => {}
    }

    let window = self.payload_ring.window();
    let contig_window = self.payload_ring.contiguous_window();

    match { ::core::primitive::bool::then_some(window < max_size, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Full);
      }
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(contig_window < max_size, ()) } {
          ::core::option::Option::Some(()) => {
            match { ::core::primitive::bool::then_some(window - contig_window < max_size, ()) } {
              ::core::option::Option::Some(()) => {
                return Err(Full);
              }
              ::core::option::Option::None => {
                *self.metadata_ring.enqueue_one()? = PacketMetadata::padding(contig_window);

                let _buf_enqueued = self.payload_ring.enqueue_many(contig_window);
              }
            }
          }
          ::core::option::Option::None => {}
        }
      }
    }

    let metadata_slot = self.metadata_ring.enqueue_one()?;

    let (size, _) = self
      .payload_ring
      .enqueue_many_with(|data| (f(&mut data[..max_size]), ()));

    *metadata_slot = PacketMetadata::packet(size, header);

    Ok(size)
  }

  fn dequeue_padding(&mut self) {
    let _ = self.metadata_ring.dequeue_one_with(|metadata| {
      match { ::core::primitive::bool::then_some(metadata.is_padding(), ()) } {
        ::core::option::Option::Some(()) => {
          let _buf_dequeued = self.payload_ring.dequeue_many(metadata.size);
          Ok(())
        }
        ::core::option::Option::None => Err(()),
      }
    });
  }

  /// Call `f` with a single packet from the buffer, and dequeue the packet if `f`
  /// returns successfully, or return `Err(EmptyError)` if the buffer is empty.
  pub fn dequeue_with<'c, R, E, F>(&'c mut self, f: F) -> Result<Result<R, E>, Empty>
  where
    F: FnOnce(&mut H, &'c mut [u8]) -> Result<R, E>,
  {
    self.dequeue_padding();

    self.metadata_ring.dequeue_one_with(|metadata| {
      self
        .payload_ring
        .dequeue_many_with(|payload_buf| {
          debug_assert!(payload_buf.len() >= metadata.size);

          match f(
            metadata.header.as_mut().unwrap(),
            &mut payload_buf[..metadata.size],
          ) {
            Ok(val) => (metadata.size, Ok(val)),
            Err(err) => (0, Err(err)),
          }
        })
        .1
    })
  }

  /// Dequeue a single packet from the buffer, and return a reference to its payload
  /// as well as its header, or return `Err(Error::Exhausted)` if the buffer is empty.
  pub fn dequeue(&mut self) -> Result<(H, &mut [u8]), Empty> {
    self.dequeue_padding();

    let meta = self.metadata_ring.dequeue_one()?;

    let payload_buf = self.payload_ring.dequeue_many(meta.size);
    debug_assert!(payload_buf.len() == meta.size);
    Ok((meta.header.take().unwrap(), payload_buf))
  }

  /// Peek at a single packet from the buffer without removing it, and return a reference to
  /// its payload as well as its header, or return `Err(Error:Exhausted)` if the buffer is empty.
  ///
  /// This function otherwise behaves identically to [dequeue](#method.dequeue).
  pub fn peek(&mut self) -> Result<(&H, &[u8]), Empty> {
    self.dequeue_padding();

    if let Some(metadata) = self.metadata_ring.get_allocated(0, 1).first() {
      Ok((
        metadata.header.as_ref().unwrap(),
        self.payload_ring.get_allocated(0, metadata.size),
      ))
    } else {
      Err(Empty)
    }
  }

  /// Return the maximum number packets that can be stored.
  #[must_use]
  pub fn packet_capacity(&self) -> usize {
    self.metadata_ring.capacity()
  }

  /// Return the maximum number of bytes in the payload ring buffer.
  #[must_use]
  pub fn payload_capacity(&self) -> usize {
    self.payload_ring.capacity()
  }

  /// Return the current number of bytes in the payload ring buffer.
  #[must_use]
  pub fn payload_bytes_count(&self) -> usize {
    self.payload_ring.len()
  }

  /// Reset the packet buffer and clear any staged.
  #[allow(unused)]
  pub(crate) fn reset(&mut self) {
    self.payload_ring.clear();
    self.metadata_ring.clear();
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[must_use]
  fn buffer() -> PacketBuffer<'static, ()> {
    PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0u8; 16])
  }

  #[test]
  fn test_simple() {
    let mut buffer = buffer();
    buffer.enqueue(6, ()).unwrap().copy_from_slice(b"abcdef");
    assert_eq!(buffer.enqueue(16, ()), Err(Full));
    assert_eq!(buffer.metadata_ring.len(), 1);
    assert_eq!(
      buffer.dequeue().unwrap().1,
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef"))
    );
    assert_eq!(buffer.dequeue(), Err(Empty));
  }

  #[test]
  fn test_peek() {
    let mut buffer = buffer();
    assert_eq!(buffer.peek(), Err(Empty));
    buffer.enqueue(6, ()).unwrap().copy_from_slice(b"abcdef");
    assert_eq!(buffer.metadata_ring.len(), 1);
    assert_eq!(
      buffer.peek().unwrap().1,
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef"))
    );
    assert_eq!(
      buffer.dequeue().unwrap().1,
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef"))
    );
    assert_eq!(buffer.peek(), Err(Empty));
  }

  #[test]
  fn test_padding() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(6, ()).is_ok());
    assert!(buffer.enqueue(8, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    buffer.enqueue(4, ()).unwrap().copy_from_slice(b"abcd");
    assert_eq!(buffer.metadata_ring.len(), 3);
    assert!(buffer.dequeue().is_ok());

    assert_eq!(
      buffer.dequeue().unwrap().1,
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcd"))
    );
    assert_eq!(buffer.metadata_ring.len(), 0);
  }

  #[test]
  fn test_padding_with_large_payload() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(12, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    buffer
      .enqueue(12, ())
      .unwrap()
      .copy_from_slice(b"abcdefghijkl");
  }

  #[test]
  fn test_dequeue_with() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(6, ()).is_ok());
    assert!(buffer.enqueue(8, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    buffer.enqueue(4, ()).unwrap().copy_from_slice(b"abcd");
    assert_eq!(buffer.metadata_ring.len(), 3);
    assert!(buffer.dequeue().is_ok());

    assert!(matches!(
      buffer.dequeue_with(|_, _| Result::<(), u32>::Err(123)),
      Ok(Err(_))
    ));
    assert_eq!(buffer.metadata_ring.len(), 1);

    assert!(
      buffer
        .dequeue_with(|&mut (), payload| {
          assert_eq!(payload, ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcd")));
          Result::<(), ()>::Ok(())
        })
        .is_ok()
    );
    assert_eq!(buffer.metadata_ring.len(), 0);
  }

  #[test]
  fn test_metadata_full_empty() {
    let mut buffer = buffer();
    assert!(buffer.is_empty());
    assert!(!buffer.is_full());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(!buffer.is_empty());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(!buffer.is_full());
    assert!(!buffer.is_empty());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(buffer.is_full());
    assert!(!buffer.is_empty());
    assert_eq!(buffer.metadata_ring.len(), 4);
    assert_eq!(buffer.enqueue(1, ()), Err(Full));
  }

  #[test]
  fn test_window_too_small() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(4, ()).is_ok());
    assert!(buffer.enqueue(8, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    assert_eq!(buffer.enqueue(16, ()), Err(Full));
    assert_eq!(buffer.metadata_ring.len(), 1);
  }

  #[test]
  fn test_contiguous_window_too_small() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(4, ()).is_ok());
    assert!(buffer.enqueue(8, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    assert_eq!(buffer.enqueue(8, ()), Err(Full));
    assert_eq!(buffer.metadata_ring.len(), 1);
  }

  #[test]
  fn test_contiguous_window_wrap() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(15, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    assert!(buffer.enqueue(16, ()).is_ok());
  }

  #[test]
  fn test_capacity_too_small() {
    let mut buffer = buffer();
    assert_eq!(buffer.enqueue(32, ()), Err(Full));
  }

  #[test]
  fn test_contig_window_prioritized() {
    let mut buffer = buffer();
    assert!(buffer.enqueue(4, ()).is_ok());
    assert!(buffer.dequeue().is_ok());
    assert!(buffer.enqueue(5, ()).is_ok());
  }

  #[test]
  fn test_enqueue_fallible_full_metadata_fn_not_called() {
    let mut buffer = PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0u8; 16]);

    assert!(buffer.enqueue(12, ()).is_ok());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(buffer.enqueue(1, ()).is_ok());
    assert!(buffer.enqueue(1, ()).is_ok());
    let dequeued_buf = buffer.dequeue().unwrap();
    assert_eq!(dequeued_buf.1.len(), 12);

    assert!(
      buffer
        .enqueue_with_infallible(5, (), |_| {
          panic!("This enqueue should fail and this closure should not be called")
        })
        .is_err()
    );
  }

  #[test]
  fn clear() {
    let mut buffer = buffer();

    assert!(buffer.is_empty());
    assert!(buffer.enqueue(6, ()).is_ok());

    assert!(!buffer.is_empty());
    buffer.reset();
    assert!(buffer.is_empty());
  }
}
