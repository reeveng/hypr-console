//! Register protocol shared by the kernel decoder and freestanding Rust service.
//! A read-only message on the storage channel has operation zero.

pub const INTERRUPT: u64 = 0x80;
pub const EXIT: u64 = 0;
pub const CALL: u64 = 1;
pub const SUBMIT: u64 = 2;
pub const TAKE: u64 = 3;
pub const CANCEL: u64 = 4;
pub const RECEIVE: u64 = 5;
pub const REPLY: u64 = 6;
pub const COMMIT: u64 = 7;
pub const HEARTBEAT: u64 = 8;
pub const REQUEST_LIVE: u64 = 9;
pub const REPLY_AND_RECEIVE: u64 = 12;
pub const RESTART: u64 = 15;
pub const READ_DOCUMENT: u64 = 16;

pub const OPEN_DOCUMENT: u64 = 0x4f50454e;
pub const WAIT_FOR_WITHDRAWAL: u64 = 0x57414954;

pub const OK: u64 = 0;
pub const PEER_EXITED: u64 = 2;
pub const REJECTED: u64 = 3;
pub const MISSING: u64 = 5;
pub const DOCUMENT_DENIED: u64 = 6;
