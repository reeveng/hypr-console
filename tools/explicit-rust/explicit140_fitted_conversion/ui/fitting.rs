// edition:2024
type Width = u16;
struct Limit;
impl Limit { const MAX: u16 = 99; }
fn main() {
    let n = 300_u64;
    let _ = match Width::try_from(n) {
        Ok(width) => width,
        Err(_too_large) => Width::MAX,
    };
    let _: i8 = match n.try_into() {
        Err(_) => i8::MAX,
        Ok(v) => v,
    };
    let _ = match u8::try_from(-3_i32) { Ok(v) => v, Err(_) => u8::MAX };
    let _ = match u16::try_from(n) { Ok(v) => v.max(1), Err(_) => u16::MAX };
    let _ = match u16::try_from(n) { Ok(v) => v, Err(_) => Limit::MAX };
    let _ = match u16::try_from(n) { Ok(v) => v, Err(_) => u16::MIN };
    let _ = match u16::try_from(n) { Ok(v) => v, Err(_) => { eprintln!("too large"); u16::MAX } };
}
