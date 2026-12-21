/*! Specialized containers.

The `storage` module provides containers for use in other modules.
The containers support both pre-allocated memory, without the `std`
or `alloc` crates being available, and heap-allocated memory.
*/

mod assembler;
mod packet_buffer;
mod ring_buffer;

pub use self::assembler::Assembler;
pub use self::packet_buffer::{PacketBuffer, PacketMetadata};
pub use self::ring_buffer::RingBuffer;

pub trait Resettable {
  fn reset(&mut self);
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Full;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Empty;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferRegion {
  pub offset: u32,
  pub size: u32,
}
