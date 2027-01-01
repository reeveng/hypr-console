//! Hosted worker threads, bounded parallel maps and worker queues.

#![forbid(unsafe_code)]

mod host;
pub use console_core_concurrency::{
  Failed, ScopedThreads, Worker, WorkerId, WorkerState, Workers,
};
pub use console_core_randomness::{SharedRegistry, Uuid};
pub use console_core_state_machine::portable::Effect;
pub use host::{
  Cores, Error, FifoPool, HostWorkers, Latest, LatestReceiver, LatestSender, LatestValue,
  Unsubmitted, WorkQueue, WorkerStopped,
};
pub use host::{for_each, map, map_with_threads};
