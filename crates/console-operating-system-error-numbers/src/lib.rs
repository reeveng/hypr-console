//! Native error numbers used by C interfaces.

#![no_std]
#![forbid(unsafe_code)]

use core::ffi::c_int;

cfg_select! {
  any(all(unix, not(any(target_os = "l4re", target_os = "qurt"))), target_os = "wasi") => {
    use rustix::io::Errno;

    pub const ENOENT: c_int = Errno::NOENT.raw_os_error();
    pub const EIO: c_int = Errno::IO.raw_os_error();
    pub const EAGAIN: c_int = Errno::AGAIN.raw_os_error();
    pub const ENOMEM: c_int = Errno::NOMEM.raw_os_error();
    pub const EINVAL: c_int = Errno::INVAL.raw_os_error();
    pub const ERANGE: c_int = Errno::RANGE.raw_os_error();
    pub const ENOPROTOOPT: c_int = Errno::NOPROTOOPT.raw_os_error();
    pub const ECANCELED: c_int = Errno::CANCELED.raw_os_error();
  }
  _ => {
    pub const ENOENT: c_int = 2;
    pub const EIO: c_int = 5;
    pub const EAGAIN: c_int = 11;
    pub const ENOMEM: c_int = 12;
    pub const EINVAL: c_int = 22;
    pub const ERANGE: c_int = 34;
    pub const ENOPROTOOPT: c_int = cfg_select! { windows => 123, _ => 92 };
    pub const ECANCELED: c_int = cfg_select! { windows => 105, _ => 125 };
  }
}

#[cfg(target_os = "linux")]
const _: () = {
  assert!(ENOENT == 2);
  assert!(EIO == 5);
  assert!(EAGAIN == 11);
  assert!(ENOMEM == 12);
  assert!(EINVAL == 22);
  assert!(ERANGE == 34);
  assert!(ENOPROTOOPT == 92);
  assert!(ECANCELED == 125);
};
