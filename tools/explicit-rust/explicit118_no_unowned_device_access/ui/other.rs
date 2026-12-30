mod screen {
    pub fn draw() { let _ = std::ptr::write_volatile::<u32>; }
}
fn read_volatile() {}
fn main() { read_volatile(); screen::draw(); }
