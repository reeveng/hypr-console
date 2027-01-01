// rustc-env:CARGO_PKG_NAME=console-operating-system-unix-atomic-writes

pub use std::fs::rename;

fn main() {
    let path = std::path::Path::new("demo");
    let _ = std::fs::read(path);
    let _ = path.exists();
    let _ = Some(path).map(std::fs::create_dir_all);
}
