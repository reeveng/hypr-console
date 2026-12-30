//! Allocations live outside the lock and can be freed by a different thread.

use std::alloc::Layout;
use std::error::Error;
use std::mem::MaybeUninit;
use std::sync::Barrier;
use std::thread;

use console_kernel::heap::Heap;
use console_kernel::locking::SpinLock;

#[repr(align(4096))]
struct Arena([MaybeUninit<u8>; 65536]);

#[test]
fn only_one_borrower_can_hold_the_heap() -> Result<(), Box<dyn Error>> {
  let Ok(lock) = SpinLock::new(0_u64);
  let Ok(mut first) = lock.lock();

  *first = 9;

  assert!(matches!(lock.try_lock(), Ok(None)));

  drop(first);

  let Ok(second) = lock.lock();

  assert_eq!(*second, 9);

  Ok(())
}

fn check_recovered_region(
  mut held: console_kernel::locking::Guard<'_, Heap<'_>>,
) -> Result<(), Box<dyn Error>> {
  let entire = Layout::from_size_align(65520, 16)?;

  let _whole_region = held.allocate(entire)?;

  Ok(())
}

#[test]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "each test worker exclusively owns its live allocation and only reads or writes its original layout before freeing it"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit103_no_thread_per_item",
  expect(
    explicit103_no_thread_per_item,
    reason = "the barrier intentionally synchronizes exactly eight workers to check simultaneous ownership of distinct heap blocks"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "each scoped worker owns its live allocation and returns it under the heap lock only after its local references end"
  )
)]
fn threads_keep_distinct_live_allocations_and_recover_all_the_memory()
-> Result<(), Box<dyn Error>> {
  fn exercise_worker(
    worker: u8,
    lock_2: &SpinLock<Heap<'_>>,
    barrier_2: &Barrier,
    layout: Layout,
  ) -> Result<(), console_kernel::heap::HeapError> {
    for _ in 0..256 {
      let at = {
        let Ok(mut held) = lock_2.lock();

        held.allocate(layout)?
      };

      // SAFETY: this thread owns this live allocation exclusively; the allocator's lock protects metadata while the allocation itself remains disjoint from every other live block.
      // SAFETY REVIEW: owner=allocating worker | bounds=its disjoint layout.size bytes | lifetime=initialized before the barrier | synchronization=heap lock grants sole block ownership
      unsafe { at.as_ptr().write_bytes(worker, layout.size()) };

      barrier_2.wait();

      // SAFETY: the allocation is still live and exclusively owned by this thread, and the read covers only its requested bytes.
      // SAFETY REVIEW: owner=same worker | bounds=initialized bytes of its live block | lifetime=read before return | synchronization=barrier separates writes from checks
      let bytes = unsafe { std::slice::from_raw_parts(at.as_ptr(), layout.size()) };

      for byte in bytes {
        assert_eq!(*byte, worker);
      }

      let Ok(mut held) = lock_2.lock();

      // SAFETY: this thread returns its still-live allocation with its original layout and has no outstanding references into it.
      // SAFETY REVIEW: owner=returning worker | bounds=same layout as allocation | lifetime=read ends before release | synchronization=heap spinlock held
      unsafe { held.deallocate(at, layout) }?;
    }

    Ok(())
  }

  fn join_workers(
    threads: Vec<thread::ScopedJoinHandle<'_, Result<(), console_kernel::heap::HeapError>>>,
  ) -> Result<(), Box<dyn Error + 'static>> {
    for thread in threads {
      let outcome = console_program_lifetime::threads::join_scoped(thread)
        .map_err(|_panicked| "an allocation worker panicked")?;

      outcome?;
    }

    Ok(())
  }

  let mut arena = Arena([MaybeUninit::uninit(); 65536]);
  let Ok(mut heap) = Heap::new();

  heap.add(&mut arena.0)?;

  let Ok(lock) = SpinLock::new(heap);
  let barrier = Barrier::new(8);

  thread::scope(|scope| -> Result<(), Box<dyn Error>> {
    let mut threads = Vec::new();

    for worker in 0_u8..8 {
      let lock_2 = &lock;
      let barrier_2 = &barrier;

      threads.push(
        scope.spawn(move || -> Result<(), console_kernel::heap::HeapError> {
          let layout = Layout::from_size_align(257, 64)
            .map_err(|_invalid| console_kernel::heap::HeapError::Overflow)?;
          exercise_worker(worker, lock_2, barrier_2, layout)
        }),
      );
    }

    join_workers(threads)?;

    Ok(())
  })?;

  let Ok(held) = lock.lock();
  let Ok(statistics) = held.statistics();

  assert_eq!(statistics.free, statistics.capacity);
  assert_eq!(statistics.allocations, 0);
  check_recovered_region(held)
}

#[test]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "the test owns the allocation exclusively and moves the single slice borrow into the scoped worker before freeing it"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "ownership of the exclusive initialized allocation moves into the scoped worker and is returned with the original layout"
  )
)]
fn an_allocation_can_be_returned_by_a_different_thread() -> Result<(), Box<dyn Error>> {
  fn transfer_allocation(lock: SpinLock<Heap<'_>>, layout: Layout) -> Result<(), Box<dyn Error>> {
    let at = {
      let Ok(mut held) = lock.lock();

      held.allocate(layout)?
    };

    // SAFETY: the live allocation is exclusively borrowed for its requested size and the heap outlives the scoped worker.
    // SAFETY REVIEW: owner=parent worker | bounds=layout.size initialized bytes after the raw fill | lifetime=scoped worker finishes before arena drop | synchronization=exclusive slice moved to child
    let contents = unsafe {
      at.as_ptr().write_bytes(0x4d, layout.size());
      std::slice::from_raw_parts_mut(at.as_ptr(), layout.size())
    };

    thread::scope(|scope| -> Result<(), Box<dyn Error>> {
      let lock_2 = &lock;
      let worker = scope.spawn(move || -> Result<(), console_kernel::heap::HeapError> {
        for byte in contents.iter() {
          assert_eq!(*byte, 0x4d);
        }

        let at_2 = std::ptr::NonNull::from(contents).cast::<u8>();
        let Ok(mut held) = lock_2.lock();

        // SAFETY: allocation ownership moved to this thread, contents is consumed before freeing it, and the shared heap is exclusively locked.
        // SAFETY REVIEW: owner=scoped worker | bounds=same allocation and original layout | lifetime=consumed slice ends before deallocation | synchronization=heap spinlock held
        unsafe { held.deallocate(at_2, layout) }?;

        let Ok(statistics) = held.statistics();

        assert_eq!(statistics.free, statistics.capacity);
        assert_eq!(statistics.allocations, 0);

        Ok(())
      });

      join_worker(worker)?;

      Ok(())
    })?;

    let Ok(mut held) = lock.lock();

    let reused = held.allocate(layout)?;

    assert_eq!(reused, at);

    Ok(())
  }

  fn join_worker(
    worker: thread::ScopedJoinHandle<'_, Result<(), console_kernel::heap::HeapError>>,
  ) -> Result<(), Box<dyn Error + 'static>> {
    let outcome = console_program_lifetime::threads::join_scoped(worker)
      .map_err(|_panicked| "the freeing thread panicked")?;
    outcome?;
    Ok(())
  }

  let mut arena = Arena([MaybeUninit::uninit(); 65536]);
  let Ok(mut heap) = Heap::new();

  heap.add(&mut arena.0)?;

  let Ok(lock) = SpinLock::new(heap);
  let layout = Layout::from_size_align(512, 32)?;
  transfer_allocation(lock, layout)
}
