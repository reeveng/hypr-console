#![allow(dead_code)]
use rustix::io::Errno as NativeError;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd as Handle, RawFd};
use std::os::unix::net::UnixStream;

type Nested = Result<Option<Handle>, std::io::Error>;
type Number = RawFd;
type Native = Option<NativeError>;
pub fn open(_: Number) -> Nested { Ok(None) }
pub fn callback(_: impl FnOnce() -> Native) {}
pub trait Service {
    type Error;
    fn watch(&self, source: impl AsFd);
}
pub struct Record {
    pub stream: UnixStream,
    private: Handle,
}
impl Record {
    pub fn lend(&self) -> BorrowedFd<'_> { self.private.as_fd() }
}
pub enum Failure { System(NativeError) }
pub trait Operation { type Error; }
impl Operation for Record { type Error = NativeError; }
pub use rustix::io::Errno as Reexported;
pub use rustix::fd::OwnedFd as RawHandle;
mod bridge { pub use std::os::fd::AsRawFd; }
pub mod exposed { pub use super::bridge::*; }
pub type Exported = rustix::fs::OFlags;
pub fn bounded<T>(_: T) where T: AsFd {}
pub struct Packet(pub Handle);

// All of these keep the implementation private.
pub struct Listener(Handle);
impl Listener {
    pub fn open(file: std::fs::File) -> Self {
        let handle: Handle = file.into();
        Self(handle)
    }
    fn descriptor(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}
pub fn transfer() -> std::io::Result<(std::io::PipeReader, std::io::PipeWriter)> {
    std::io::pipe()
}
pub fn error() -> std::io::Error { NativeError::INTR.into() }
pub struct OwnedFd;
pub fn local(_: OwnedFd) {}
pub(crate) fn internal(_: NativeError) {}
pub const CODE: i32 = NativeError::INTR.raw_os_error();
mod private { pub fn helper(_: std::os::fd::OwnedFd) {} }
fn main() {}
