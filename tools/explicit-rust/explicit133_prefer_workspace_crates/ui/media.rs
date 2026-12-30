// edition:2024
// aux-build:fontdb.rs
// aux-build:qrcode.rs
extern crate fontdb as faces;
extern crate qrcode;
pub use faces::Database;
fn main() {
    qrcode::encode();
}
