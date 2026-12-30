// run-rustfix
// edition:2024

mod bytes {
    enum ByteClass {
        Control,
        Data,
    }

    fn classify(byte: u8) -> bool {
        match byte {
            0 | 27 => true,
            _ => false,
        }
    }

    pub fn answer(byte: u8) -> usize {
        match classify(byte) {
            false => 1,
            true => 0,
        }
    }
}

fn main() {
    assert_eq!(bytes::answer(0), 0);
    assert_eq!(bytes::answer(1), 1);
}
