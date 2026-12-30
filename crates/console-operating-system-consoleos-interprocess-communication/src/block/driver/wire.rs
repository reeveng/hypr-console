//! Register values shared with the freestanding block driver.

pub const READ: u64 = 1;
pub const WRITE: u64 = 2;
pub const FLUSH: u64 = 3;

pub const VIRTIO_READ: u64 = 0;
pub const VIRTIO_WRITE: u64 = 1;
pub const VIRTIO_FLUSH: u64 = 4;

pub const POLL: u64 = 5;
pub const COMPLETE: u64 = 6;
pub const PENDING: u64 = 7;
pub const FINISHED: u64 = 8;

#[doc = "A vacancy read followed by body and selector write/flush pairs."]
pub const MAX_BLOCK_REQUESTS: u32 = 5;
#[doc = "Maximum number of polls per posted command, before supervisor deadlines."]
pub const MAX_BLOCK_POLLS: u32 = 4096;
