use std::sync::{Condvar, Mutex, RwLock};

#[doc = "Lock rank 1."]
struct Low;
#[doc = "Lock rank 2."]
struct High;

fn ordered(a: &Mutex<Low>, b: &RwLock<High>) {
  let first = a.lock().unwrap();
  let second = b.read().unwrap();
  drop(second);
  drop(first);
  wait();
}

fn inverted(a: &Mutex<Low>, b: &RwLock<High>) {
  let first = b.write().unwrap();
  let second = a.lock().unwrap();
}

fn wait() {
  std::thread::park();
}

fn held(a: &Mutex<Low>, ready: &Condvar) {
  let guard = a.lock().unwrap();
  let guard = ready.wait(guard).unwrap();
  wait();
  drop(guard);
}

struct Owner;
impl Drop for Owner {
  fn drop(&mut self) {
    wait();
    let _ = std::fs::read("file");
  }
}

fn main() {}

fn branch(a: &Mutex<Low>, release: bool) {
  let guard = a.lock().unwrap();
  if release {
    drop(guard);
    wait();
  } else {
    wait();
  }
}

fn equal(a: &Mutex<Low>, b: &Mutex<Low>) {
  let guard = a.lock().unwrap();
  let same = b.lock().unwrap();
}

fn other_guard(a: &Mutex<Low>, b: &Mutex<High>, ready: &Condvar) {
  let first = a.lock().unwrap();
  let second = b.lock().unwrap();
  let second = ready.wait(second).unwrap();
}

fn wait_for_signal<T>(guard: std::sync::MutexGuard<'_, T>, ready: &Condvar) {
  drop(ready.wait(guard).unwrap());
}

fn forwarded(a: &Mutex<Low>, b: &Mutex<High>, ready: &Condvar) {
  let first = a.lock().unwrap();
  wait_for_signal(first, ready);

  let retained = a.lock().unwrap();
  let passed = b.lock().unwrap();
  wait_for_signal(passed, ready);
}

struct Queues {
  #[doc = "Lock rank 3."]
  pending: Mutex<Vec<u8>>,
  high: Mutex<High>,
  low: Mutex<Low>,
}

fn enqueue(q: &Queues) {
  q.pending.lock().unwrap().push(0);
}

fn multiple(q: &Queues) {
  drop(q.high.lock().unwrap());
  drop(q.low.lock().unwrap());
}

fn indirect(q: &Queues) {
  let first = q.low.lock().unwrap();
  enqueue(q);
  multiple(q);
}

use console_core_state_machine::portable::run_on_drop;

struct Resource;

impl Resource {
  fn release(&mut self) -> Result<(), ()> {
    wait();
    Ok(())
  }

  fn indirect(&mut self) {
    let _ = run_on_drop(Self::release, self, "hidden in a helper");
  }
}

impl Drop for Resource {
  fn drop(&mut self) {
    let _ = run_on_drop(Self::release, self, "finish before reusing the device");
    let _ = run_on_drop(Self::release, self, " ");
    self.indirect();
    wait();
    let lock = Mutex::new(());
    let held = lock.lock().unwrap();
    let _ = run_on_drop(Self::release, self, "cannot wait under a lock");
    drop(held);
    let _ = run_on_drop(|_: &mut ()| Ok::<_, ()>(()), &mut (), "unrelated service");
  }
}

use console_operating_system_atomic_writes::LocalFiles;
use console_core_concurrency::{Worker, Workers};
use console_core_synchronization::nonpoison;

fn owned_operations(
  lock: &nonpoison::Mutex<Low>,
  other: &nonpoison::RwLock<Low>,
  worker: Worker,
  workers: &impl Workers,
  another: Worker,
) {
  let guard = lock.lock();
  drop(other.read());
  drop(other.write());
  drop(lock.lock());
  let _ = worker.join();
  let _ = workers.join(another);
  let _ = LocalFiles::run(|_: &mut LocalFiles| Ok::<(), ()>(()));
  drop(guard);
  let _ = LocalFiles::run(|_: &mut LocalFiles| Ok::<(), ()>(()));
}
