// run-rustfix
// edition:2024
// aux-build:console_operating_system_waiting.rs
// aux-build:console_core_time.rs
// aux-build:console_operating_system_atomic_writes.rs
extern crate console_operating_system_waiting;
extern crate console_core_time;
extern crate console_operating_system_atomic_writes;

use std::time::Instant as Moment;
use std::fs as host;

pub fn observed(source: &impl console_core_time::MonotonicClock<Instant = Moment>) -> Moment {
    let now = Moment::now();
    now
}

fn main() {
    let start = Moment::now();
    let elapsed = start.elapsed();
    let _: (_, std::io::Result<host::Metadata>) = (elapsed, host::metadata("file"));
}

pub fn details(files: &mut impl console_operating_system_atomic_writes::filesystem::FileSystem) -> std::io::Result<host::Metadata> {
    host::metadata("file")
}

pub fn elapsed(source: &impl console_core_time::MonotonicClock<Instant = Moment>, start: Moment) -> std::time::Duration {
    start.elapsed()
}

pub fn path_details(files: &mut impl console_operating_system_atomic_writes::filesystem::FileSystem, path: std::path::PathBuf) -> std::io::Result<host::Metadata> {
    let details = path.metadata();
    drop(path);
    details
}

pub fn inspect(file: &host::File) -> std::io::Result<host::Metadata> {
    file.metadata()
}

pub fn flush(file: host::File) -> std::io::Result<host::File> {
    file.sync_all()?;
    Ok(file)
}

pub fn update(file: &host::File, when: std::time::SystemTime, policy: host::Permissions) -> std::io::Result<()> {
    file.set_len(0)?;
    file.set_modified(when)?;
    file.set_permissions(policy)
}
