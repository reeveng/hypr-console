//! AV1 filters and motion compensation for the target processor.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_aomedia_video_1_digital_signal_processing_scalar::*;

#[cfg(target_arch = "x86_64")]
pub mod x86 {
  pub use console_core_aomedia_video_1_digital_signal_processing_x86::*;
}

#[cfg(target_arch = "aarch64")]
pub mod aarch64 {
  pub use console_core_aomedia_video_1_digital_signal_processing_aarch64::*;
}
