const HEX: u32 = 0x10;
type Byte = u8;
struct Custom;
impl Custom {
    fn from_str_radix(_: &str, _: u32) {}
}
fn main() {
    let _ = u8::from_str_radix("A0", 16);
    let _ = Byte::from_str_radix("A0", HEX);
    let _ = u16::from_str_radix("A0", 16);
    let _ = u8::from_str_radix("11", 2);
    Custom::from_str_radix("AA", 16);
}
