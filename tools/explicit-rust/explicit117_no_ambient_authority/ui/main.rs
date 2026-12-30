#![allow(dead_code)]
pub struct WritePermit(());
pub struct FakeGrant(pub bool);
mod service {
    pub fn privileged_write(_: u32) {}
    pub fn grant_access(_: super::FakeGrant) {}
    pub fn map_physical(_: super::WritePermit) {}
    /// Requires authority.
    pub fn publish(_: bool) {}
}
pub use service::privileged_write as write;
fn approved(permit: WritePermit) {
    service::map_physical(permit);
}
fn main() {
    write(4);
    service::grant_access(FakeGrant(true));
    service::publish(true);
    let _ = std::os::unix::fs::chown::<&str>;
}

fn unrelated(_permit: WritePermit) {
    service::publish(false);
}
