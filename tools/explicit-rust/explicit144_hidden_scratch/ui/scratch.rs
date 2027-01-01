// edition:2024
#![no_std]
#![allow(dead_code)]
extern crate std;
extern crate alloc;
use alloc::{vec, vec::Vec};

type Buffer<'a> = &'a mut [u8];
pub fn write(dst: Buffer<'_>) {
    let _a = vec![0; dst.len()];
    let _b: Vec<_> = dst.iter().copied().collect();
    let _c = dst.to_vec();
    let _d = Vec::<u8>::with_capacity(2);
}
pub struct Writer;
impl Writer {
    pub fn reset(&self, dst: &mut [u8; 4]) {
        let _bytes = Vec::from(*dst);
    }
}
pub fn in_place(dst: &mut [u8]) { dst.fill(0); }
pub fn borrowed(src: &[u8]) -> Vec<u8> { src.to_vec() }
fn private(dst: Buffer<'_>) { let _v = dst.to_vec(); }
pub fn share(_: &mut [u8], handle: &alloc::rc::Rc<u8>) {
    let _shared = handle.clone();
}
fn main() {}
