// rustc-env:CARGO_PKG_NAME=console-operating-system-unix

fn main() {
    #[cfg(unix)]
    let _ = std::os::unix::net::UnixDatagram::unbound();
}
