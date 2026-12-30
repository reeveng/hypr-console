// edition:2024
type Position = usize;
struct Page;
impl TryFrom<Page> for usize {
    type Error = ();
    fn try_from(_: Page) -> Result<Self, ()> { Ok(1) }
}
fn main() {
    let _ = Position::try_from(9_u64);
    let _: Result<isize, _> = (-3_i64).try_into();
    let _ = <usize as TryFrom<i32>>::try_from(7);
    let _ = u32::try_from(9_usize);
    let _ = usize::try_from(Page);
    let _ = usize::try_from(1_usize);
}
