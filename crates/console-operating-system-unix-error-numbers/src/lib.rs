//! Native error numbers used by C interfaces.

#![no_std]
#![cfg(any(
  all(unix, not(any(target_os = "l4re", target_os = "qurt"))),
  target_os = "wasi"
))]
#![forbid(unsafe_code)]

use core::ffi::c_int;

use rustix::io::Errno;

pub const ENOENT: c_int = Errno::NOENT.raw_os_error();
pub const EIO: c_int = Errno::IO.raw_os_error();
pub const EAGAIN: c_int = Errno::AGAIN.raw_os_error();
pub const ENOMEM: c_int = Errno::NOMEM.raw_os_error();
pub const EINVAL: c_int = Errno::INVAL.raw_os_error();
pub const ERANGE: c_int = Errno::RANGE.raw_os_error();
pub const ENOPROTOOPT: c_int = Errno::NOPROTOOPT.raw_os_error();
pub const ECANCELED: c_int = Errno::CANCELED.raw_os_error();
