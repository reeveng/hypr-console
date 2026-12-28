// edition:2024

use std::collections::BTreeSet;

macro_rules! generated {
    ($left:expr, $right:expr) => {
        $left && $right
    };
}

enum Request {
    Record(u8),
    Ignore,
}

fn main() {
    let mut seen = BTreeSet::new();
    let value = 3;
    //~v EXPLICIT019_NO_IF
    let _ = value > 0 && seen.insert(value);
    //~v EXPLICIT019_NO_IF
    let _ = seen.contains(&value) || seen.insert(value);
    //~v EXPLICIT019_NO_IF
    assert!(value > 0 && value < 10);
    //~v EXPLICIT019_NO_IF
    let _ = (0..10).any(|n| n == 1 || n == 3);

    // Macro-generated branches, borrows, closures and bitwise operations.
    let _ = generated!(true, false);
    let borrow = &&value;
    let bits = || (**borrow & 3) | 4;
    for request in [Request::Record(bits()), Request::Ignore] {
        match request {
            Request::Record(item) => {
                seen.insert(item);
            }
            Request::Ignore => {}
        }
    }
}
