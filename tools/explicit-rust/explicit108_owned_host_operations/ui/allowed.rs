#![allow(dead_code)]

use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::Duration;

fn handle(_file: File, path: &Path) {
    let _ = path.join("child");
    let _ = OpenOptions::new().read(true);
}

#[expect(explicit108_owned_host_operations, reason = "the fixture exercises a local provider exception")]
fn local_adapter(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

mod effect_provider {
    pub fn rename(_: &std::path::Path, _: &std::path::Path) {}
}

fn main() {
    let path = Path::new("input");
    effect_provider::rename(path, path);
    let _ = std::env::args_os();
    let _ = std::env::var("SERVICE_SPECIFIC_SETTING");
    let _ = std::sync::mpsc::sync_channel::<u8>(1);
    let _ = Duration::from_secs(2);
    let mut bytes = vec![];
    let _ = Cursor::new([1, 2, 3]).take(2).read_to_end(&mut bytes);
    eprintln!("a command-line error");
}
