#![crate_name = "console_kernel"]
unsafe trait Device {
    unsafe fn start();
}
unsafe impl Device for () {
    unsafe fn start() {}
}
fn main() {
    let value = 5u32;
    let pointer = &value as *const u32;
    // SAFETY: pointer borrows value.
    let _ = unsafe { *pointer };
    // SAFETY REVIEW: owner=main | bounds=one word | lifetime=this read | synchronization=exclusive
    // SAFETY: pointer borrows value.
    let _ = unsafe { *pointer };
    // SAFETY REVIEW: owner=main
    let _ = unsafe { *pointer };
    let _ = Count(0);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Count(u32);
