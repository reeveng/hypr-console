//! Request transfer all the way to durable storage on Apple filesystems.
#![cfg(target_vendor = "apple")]
#![forbid(unsafe_code)]
use rustix::io;
use std::fs::File;

pub fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fcntl_fullfsync(file)
}
