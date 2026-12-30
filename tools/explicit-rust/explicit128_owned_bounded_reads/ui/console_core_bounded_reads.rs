use std::io::Read;
fn main() {
    let _ = std::io::empty().take(3).read_to_end(&mut Vec::new());
}
