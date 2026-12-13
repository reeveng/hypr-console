//! Portable compute kernels and the word-level interface used by executors.

#![cfg_attr(not(feature = "shader-source"), no_std)]
#![forbid(unsafe_code)]

mod kernel;
mod mapping;
#[cfg(feature = "shader-source")]
mod shader;

pub use kernel::{Invocation, Kernel, KernelSource, PartitionAccess, PartitionWords, WordAt};
pub use mapping::{MapItem, MapKernel};
