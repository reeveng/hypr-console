// edition:2024
// aux-build:hex.rs
// aux-build:unicode_segmentation.rs
// aux-build:walkdir.rs
extern crate hex as encoding;
extern crate unicode_segmentation;
extern crate walkdir;
use encoding::encode as encode_bytes;
pub use unicode_segmentation::UnicodeSegmentation as Segments;
use walkdir as files;

mod local {
    pub mod hex {
        pub fn encode(_: &[u8]) {}
    }
}

fn main() {
    encode_bytes(&[]);
    let _ = encoding::Bytes;
    let _ = encoding::encoded!();
    files::walk();
    local::hex::encode(&[]);
}
