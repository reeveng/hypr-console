#![allow(dead_code, unused_imports)]

use std::fs as host;
use std::process::Command;
use std::time::{Instant, SystemTime};

pub use std::fs::rename as rename_file;

const CONFIG_HOME: &str = "XDG_CONFIG_HOME";

macro_rules! remove_file {
    ($path:expr) => { std::fs::remove_file($path) };
}

fn main() {
    let path = std::path::Path::new("demo");
    let _ = host::read(path);
    let _ = Some(path).map(std::fs::create_dir_all);
    let _ = path.exists();
    let _ = host::File::open(path);
    let _ = remove_file!(path);
    let _ = std::fs::OpenOptions::new().read(true).open(path);
    let mut command = Command::new(path);
    let _ = command.output();
    let _ = Instant::now();
    let _ = SystemTime::UNIX_EPOCH.elapsed();
    std::thread::sleep(std::time::Duration::ZERO);
    let _ = std::thread::Builder::new().spawn(|| ());
    let _ = std::sync::mpsc::channel::<u8>();
    let _ = std::env::temp_dir();
    let _ = std::env::var_os(CONFIG_HOME);
    let _ = std::env::var("PATH");
    #[cfg(unix)]
    unix_socket(path);
}

#[cfg(unix)]
fn unix_socket(path: &std::path::Path) {
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};

    let _ = UnixStream::connect(path);
    let _ = UnixListener::bind(path);
    let _ = UnixDatagram::unbound();
}
