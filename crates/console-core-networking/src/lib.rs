//! The native Console TCP/IP engine. Its caller owns packet I/O, socket
//! storage and the monotonic clock. Frame processing and socket timers run
//! when the caller polls the interface.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[macro_use]
mod macros;
mod network_byte_order;
mod parsers;
mod random;
mod slice_storage;

pub mod capacity;
pub mod device;
pub mod interface;
pub mod socket;
pub mod storage;
pub mod time;
pub mod wire;

#[cfg(test)]
mod tests;

pub mod explicit_answers;
