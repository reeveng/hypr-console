// aux-build:console_core_deflate.rs
// aux-build:console_core_lempel_ziv_welch.rs
extern crate console_core_deflate;
extern crate console_core_lempel_ziv_welch;
use console_core_deflate::{inflate as expand, gzip, zlib};
use console_core_lempel_ziv_welch::Parameters;
use std::io::{self, Read};

struct Decoder;
impl Read for Decoder {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> { Ok(0) }
}

fn decode(bytes: &[u8], declared: u32) {
    const CAP: u32 = 4096;
    const NO_CAP: u32 = u32::MAX;
    expand(bytes, NO_CAP);
    zlib::decode(bytes, declared);
    gzip::decode_first(bytes, declared.min(u32::MAX));
    let limit = declared.min(CAP);
    expand(bytes, limit);
    zlib::decode_prefix(bytes, CAP);
    let mut options = Parameters { output_limit: None };
    options.output_limit = Some(u64::MAX);
    options.output_limit = Some(4096);
    let _ = Decoder.read_to_end(&mut Vec::new());
    let _ = io::copy(&mut Decoder, &mut Vec::new());
    let _ = Decoder.take(4096).read_to_end(&mut Vec::new());
    let _ = Decoder.take(u64::MAX).read_to_end(&mut Vec::new());
}
fn main() {}
