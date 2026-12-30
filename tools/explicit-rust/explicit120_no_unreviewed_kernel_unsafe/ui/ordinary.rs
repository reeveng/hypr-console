fn main() {
    let value = 5u32;
    let pointer = &value as *const u32;
    let _ = unsafe { *pointer };
}
