// aux-build:console_core_filesystem_contract.rs
// only-linux
// rustc-env:CARGO_PKG_NAME=provider-fixture

#![feature(rustc_private)]

extern crate console_core_filesystem_contract;
extern crate rustix;

use console_core_filesystem_contract::NonblockingFiles;
use rustix::fs::{Mode, OFlags};

struct Provider;

impl NonblockingFiles for Provider {
    fn open_nonblocking_read(&mut self) {
        let open = || rustix::fs::open("fixture", OFlags::RDONLY, Mode::empty());
        let _ = open();
    }
}

mod unrelated {
    use super::{Mode, OFlags};

    pub trait NonblockingFiles {
        fn open_nonblocking_read(&mut self);
    }

    pub struct Unrelated;

    impl NonblockingFiles for Unrelated {
        fn open_nonblocking_read(&mut self) {
            let _ = rustix::fs::open("fixture", OFlags::RDONLY, Mode::empty());
        }
    }
}

fn main() {
    Provider.open_nonblocking_read();
    unrelated::NonblockingFiles::open_nonblocking_read(&mut unrelated::Unrelated);
    let _ = rustix::fs::open("fixture", OFlags::RDONLY, Mode::empty());
}
