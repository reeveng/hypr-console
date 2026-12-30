pub fn inflate(_: &[u8], _: u32) {}
pub mod zlib {
    pub fn decode(_: &[u8], _: u32) {}
    pub fn decode_prefix(_: &[u8], _: u32) {}
}
pub mod gzip {
    pub fn decode_first(_: &[u8], _: u32) {}
}
