pub use std::env::current_exe as executable;
fn current_exe() {}
fn main() {
    let _ = executable();
    let _ = std::env::current_exe;
    current_exe();
}
