//! Select the host battery provider. Linux currently supplies one.

#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
pub use console_operating_system_battery_linux::LocalBattery;
