//! One isolated Ethernet exchange. Each process has the same virtual frame
//! address in its own private stack page. No address travels in a request.

pub const FRAME: u64 = 0x4000_0000_2000;
pub const FRAME_BYTES: u64 = 60;
pub const RECEIVE_LIMIT: u64 = 16;

// Network service to supervisor.
pub const SEND: u64 = 1;
pub const RECEIVE: u64 = 2;
pub const CONFIRMED: u64 = 3;
pub const FAILED: u64 = 4;

// Link driver to supervisor. Only the supervisor can touch the device.
pub const POST_SEND: u64 = 5;
pub const POLL_RECEIVE: u64 = 6;
pub const DONE: u64 = 7;
