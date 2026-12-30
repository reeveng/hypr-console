// edition:2024
fn main() { let _ = match u8::try_from(300_u64) { Ok(v) => v, Err(_) => u8::MAX }; }
