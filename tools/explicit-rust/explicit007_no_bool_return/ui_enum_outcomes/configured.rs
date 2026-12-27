// run-rustfix
// edition:2024

mod bytes {
    use super::reject::Reject;
    enum ByteClass {
        Control,
        Data,
    }

    impl From<bool> for ByteClass {
        fn from(control: bool) -> Self {
            match control {
                true => Self::Control,
                false => Self::Data,
            }
        }
    }

    fn classify(byte: u8) -> bool {
        // Both values have the same classification.
        ::core::matches!(byte, 0 | 27)
    }

    pub fn count(bytes: &[u8]) -> usize {
        bytes.iter().reject(|&&byte| !classify(byte)).count()
    }

    pub fn answer(byte: u8) -> usize {
        usize::from(!classify(byte))
    }
}

fn main() {
    let _ = (bytes::count(&[0, 1, 27]), bytes::answer(1));
}

#[path = "../../../../crates/console-core-iteration/src/reject.rs"]
pub mod reject;
