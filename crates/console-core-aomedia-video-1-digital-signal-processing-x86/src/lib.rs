//! AV1 motion compensation and directional filtering kernels for x86_64.

#![cfg(target_arch = "x86_64")]
#![forbid(unsafe_code)]

mod cdef;
mod eight_tap;

pub use cdef::find_cdef_direction;
pub use eight_tap::{install_avx2, install_avx512};
