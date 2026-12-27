//! Linux providers for communication between local processes.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;
#[cfg(test)]
use console_core_state_machine::portable::run_shared;

pub mod latch;
pub mod shared_memory;
pub mod unix_datagram;
pub mod unix_stream;

pub mod sockets;
