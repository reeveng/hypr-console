// edition:2024
// compile-flags: --cfg feature="alloc"
#![no_std]
extern crate std;
extern crate alloc;
use alloc::vec::Vec;

pub fn owned(bytes: &mut [u8]) -> Vec<u8> { bytes.to_vec() }
fn main() {}
