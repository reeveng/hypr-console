//! File access and descriptor operations supplied by the Linux host.

pub mod access;
pub use console_core_atomic_writes::filesystem::open_nonblocking_lock_file;
pub use console_operating_system_linux_files::{
  Privilege, RequiredAccess, available_bytes, effective_privilege, real_privilege,
  require_effective_executable, require_real_access,
};
pub use console_operating_system_unix::{LocalFileDescriptors, RegularFiles, file_paths};
