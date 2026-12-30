// rustc-env:CARGO_PKG_NAME=console-operating-system-linux

#[cfg(unix)]
pub use std::os::unix::net;

fn main() {
    #[cfg(unix)]
    let _ = std::os::unix::net::UnixStream::connect("endpoint");
}
