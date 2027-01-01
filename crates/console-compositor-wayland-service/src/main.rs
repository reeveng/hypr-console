//! Supply the command line to the Wayland host.
#![forbid(unsafe_code)]

fn main() -> Result<(), Box<dyn std::error::Error>> {
  console_compositor_wayland_host::start(std::env::args_os().skip(1))
}
