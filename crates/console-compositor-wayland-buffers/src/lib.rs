//! Wayland shared memory, graphics imports and the lifetimes of client buffer reads.
#![forbid(unsafe_code)]

pub mod graphics;
mod pixels;
#[cfg(feature = "kms")]
pub mod synchronization;

use console_operating_system::wayland::server::protocol::wl_buffer;
pub use pixels::{Conversion, Encoding};

#[derive(Default)]
pub enum Attachment {
  #[default]
  Unchanged,
  Buffer(wl_buffer::WlBuffer),
  Detach,
}

pub use console_compositor_buffers::*;
use console_operating_system::wayland::server::{Resource, protocol::wl_shm_pool::WlShmPool};

pub type Buffer = console_compositor_buffers::Buffer<PoolResource>;
pub type SealedSource = console_compositor_buffers::SealedSource<PoolResource>;
pub type SparePixels = console_compositor_buffers::SparePixels<PoolResource>;

#[doc = "The resource retains its original data even after the client reuses its wire ID."]
#[derive(Clone)]
pub struct PoolResource(pub WlShmPool);

impl PoolHandle for PoolResource {
  fn pool(&self) -> std::io::Result<&Pool> {
    self
      .0
      .data::<Pool>()
      .ok_or_else(|| std::io::Error::other("missing shared memory pool"))
  }
}
