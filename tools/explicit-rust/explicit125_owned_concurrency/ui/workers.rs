pub use std::thread::available_parallelism as width;
use std::sync::PoisonError as Poison;

fn join(worker: std::thread::ScopedJoinHandle<'_, u8>) {
    let _ = worker.join();
}

fn recover(error: Poison<u8>) {
    let _ = error.into_inner();
    let _ = Poison::<u16>::into_inner;
}

struct Local;
impl Local {
    fn available_parallelism() {}
    fn join(self) {}
    fn into_inner(self) {}
}

fn main() {
    let _ = width();
    let _ = std::thread::available_parallelism;
    Local::available_parallelism();
    Local.join();
    Local.into_inner();
    let _ = std::sync::Mutex::new(1).into_inner();
}
