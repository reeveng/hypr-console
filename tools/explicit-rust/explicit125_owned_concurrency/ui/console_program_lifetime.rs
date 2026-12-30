fn join(worker: std::thread::ScopedJoinHandle<'_, ()>) {
    let _ = worker.join();
}
fn main() {}
