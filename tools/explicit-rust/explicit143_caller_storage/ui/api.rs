// edition:2024
#![no_std]
#![allow(dead_code)]
extern crate std;
extern crate alloc;
use alloc::{boxed::Box, collections::BTreeMap, string::String, vec::Vec as Buffer};

type Bytes = Buffer<u8>;
pub fn decode(_: &mut Bytes) -> Result<Option<Box<[u8]>>, ()> { Ok(None) }
pub struct Record {
    pub names: BTreeMap<u8, String>,
    private: Bytes,
}
pub trait Reader {
    fn read(&self, bytes: &Buffer<u8>) -> String;
}
impl Reader for Record {
    fn read(&self, _: &Bytes) -> String { String::new() }
}
impl Record {
    pub fn bytes(&self) -> &Bytes { &self.private }
}
pub enum Output { Data(Bytes) }

fn helper(_: &Bytes) {}
pub fn decode_into(_: &[u8], _: &mut [u8]) -> Result<u32, ()> { Ok(0) }
pub fn items() -> impl Iterator<Item = u8> { core::iter::empty() }
pub struct Vec;
pub fn local(_: Vec) {}
fn main() {}
