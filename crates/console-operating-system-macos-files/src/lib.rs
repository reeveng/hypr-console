//! Request transfer all the way to durable storage on Apple filesystems.
#![cfg(target_vendor = "apple")]
#![forbid(unsafe_code)]
pub use console_operating_system_unix_files::transactions::sync_file;
