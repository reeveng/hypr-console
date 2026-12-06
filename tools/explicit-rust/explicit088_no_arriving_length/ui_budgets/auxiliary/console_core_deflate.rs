pub mod inflate {
    pub fn inflate(_: &[u8], _: u32) {}
}

pub use inflate::inflate;

pub mod zlib {
    pub fn decode(_: &[u8], _: u32) {}
}
