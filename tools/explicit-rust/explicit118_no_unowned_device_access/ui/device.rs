#![crate_name = "console_kernel"]
pub use std::ptr::read_volatile as read;
mod screen {
    pub fn draw() { let _ = std::ptr::write_volatile::<u32>; }
}
mod virtio_block {
    pub fn publish() {}
    pub fn submit() { publish(); }
}
mod frame_mappings {
    pub fn user_leaf() {}
    pub fn install() { user_leaf(); }
}
fn main() {
    let _ = read::<u8>;
    let _ = <*mut u8>::write_volatile;
    virtio_block::submit();
    frame_mappings::user_leaf();
    screen::draw();
}

#[cfg(target_arch = "x86_64")]
fn port() {
    unsafe { std::arch::asm!("out dx, al", in("dx") 0u16, in("al") 0u8) };
}
