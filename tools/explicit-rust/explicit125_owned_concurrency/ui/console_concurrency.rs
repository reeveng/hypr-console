fn join(worker: std::thread::ScopedJoinHandle<'_, ()>) {
    let _ = worker.join();
}
fn main() {
    let _ = std::thread::available_parallelism();
}
