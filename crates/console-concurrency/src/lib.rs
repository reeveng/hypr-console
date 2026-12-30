//! Track independent work through completion. The default host feature also
//! provides worker threads, bounded parallel maps, and worker queues.

#![cfg_attr(not(feature = "host"), no_std)]

pub mod pair;

#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
pub use console_core_parallel_execution::{
  Failed, ScopedThreads, Worker, WorkerId, WorkerState, Workers,
};
#[cfg(feature = "host")]
pub use console_core_randomness::{SharedRegistry, Uuid};
#[cfg(feature = "host")]
pub use console_core_state_machine::portable::Effect;
#[cfg(feature = "host")]
pub use host::{
  Cores, Error, FifoPool, HostWorkers, Latest, LatestReceiver, LatestSender, LatestValue,
  Unsubmitted, WorkQueue, WorkerStopped,
};
#[cfg(feature = "host")]
pub use host::{for_each, map, map_with_threads};
