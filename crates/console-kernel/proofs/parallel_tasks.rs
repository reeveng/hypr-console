//! Exercise the same continuation transitions the kernel exports.

use super::*;

fn slot() -> RunSlot {
  let slot: u32 = kani::any();
  kani::assume(slot < crate::scheduling::RUN_SLOTS);
  RunSlot(slot)
}

fn lease() -> Lease {
  Lease {
    slot: slot(),
    core: Core(kani::any()),
    generation: kani::any(),
  }
}

fn running(owner: Lease, wake: Wake) -> Continuation {
  Continuation {
    slot: owner.slot,
    phase: Phase::Running {
      core: owner.core,
      wake,
    },
    generation: owner.generation,
  }
}

fn step(task: &mut Continuation, event: Event) -> Option<Handoff> {
  let Ok(effect) = task.observe(event);
  effect
}

fn event(current: Lease) -> Event {
  let reported = if kani::any() { current } else { lease() };
  match kani::any::<u8>() % 4 {
    0 => Event::Claim(Core(kani::any())),
    1 => Event::Wake,
    2 => Event::Park(reported),
    _ => Event::Yield(reported),
  }
}

#[kani::proof]
fn a_scheduler_step_preserves_unique_queue_or_core_ownership() {
  let current = lease();
  let wake = if kani::any() {
    Wake::Pending
  } else {
    Wake::Clear
  };
  let mut task = running(current, wake);
  task.phase = match kani::any::<u8>() % 3 {
    0 => Phase::Ready,
    1 => Phase::Parked,
    _ => task.phase,
  };
  let mut queued = task.phase == Phase::Ready;
  let mut owner = match task.phase {
    Phase::Running { .. } => Some(current),
    Phase::Ready | Phase::Parked => None,
  };
  let bit = 1_u64 << current.slot.0;
  let mask: u64 = kani::any();
  kani::assume((mask & bit != 0) == queued);
  let Ok(effect) = task.observe(event(current));
  match effect {
    None => {}
    Some(Handoff::Exhausted(slot)) => {
      assert_eq!(slot, current.slot);
      assert!(queued);
      assert!(owner.is_none());
      assert_eq!(current.generation, u64::MAX);
    }
    Some(Handoff::Start(next)) => {
      assert!(queued);
      assert!(owner.is_none());
      assert!(next.generation > current.generation);
      queued = false;
      owner = Some(next);
    }
    Some(Handoff::Enqueue(slot)) => {
      assert_eq!(slot, current.slot);
      assert!(!queued);
      assert!(owner.is_none());
      queued = true;
    }
    Some(Handoff::Leave(released)) => {
      assert!(!queued);
      assert_eq!(owner, Some(released));
      owner = None;
    }
    Some(Handoff::Requeue(released)) => {
      assert!(!queued);
      assert_eq!(owner, Some(released));
      owner = None;
      queued = true;
    }
  }
  let slots = RunnableSlots(mask);
  let Ok(after) = match effect {
    Some(work) => work.update(slots),
    None => Ok(slots),
  };
  assert_eq!(after.0 & !bit, mask & !bit);
  assert_eq!(after.0 & bit != 0, queued);
  assert_eq!(task.slot, current.slot);
  assert_eq!(queued, task.phase == Phase::Ready);
  assert_eq!(
    owner,
    match task.phase {
      Phase::Running { core, .. } => Some(Lease {
        core,
        slot: task.slot,
        generation: task.generation
      }),
      Phase::Ready | Phase::Parked => None,
    }
  );
}

#[kani::proof]
fn wake_and_park_in_either_order_enqueue_exactly_once() {
  let owner = lease();
  let mut task = running(owner, Wake::Clear);
  if kani::any() {
    assert!(step(&mut task, Event::Wake) == None);
    assert!(step(&mut task, Event::Park(owner)) == Some(Handoff::Requeue(owner)));
  } else {
    assert!(step(&mut task, Event::Park(owner)) == Some(Handoff::Leave(owner)));
    assert!(step(&mut task, Event::Wake) == Some(Handoff::Enqueue(owner.slot)));
  }
  assert!(step(&mut task, Event::Wake) == None);
  assert_eq!(task.phase, Phase::Ready);
}

#[kani::proof]
fn a_migrating_continuation_rejects_old_leases_and_exhausted_generations() {
  let previous = lease();
  let mut task = running(previous, Wake::Clear);
  assert!(step(&mut task, Event::Yield(previous)) == Some(Handoff::Requeue(previous)));
  let destination = Core(kani::any());
  let Ok(effect) = task.observe(Event::Claim(destination));
  if previous.generation == u64::MAX {
    assert_eq!(effect, Some(Handoff::Exhausted(previous.slot)));
    assert_eq!(task.phase, Phase::Ready);
    assert_eq!(task.generation, u64::MAX);
  } else {
    let current = Lease {
      slot: previous.slot,
      core: destination,
      generation: previous.generation + 1,
    };
    assert_eq!(effect, Some(Handoff::Start(current)));
    assert!(step(&mut task, Event::Claim(previous.core)) == None);
    assert!(step(&mut task, Event::Park(previous)) == None);
    assert!(step(&mut task, Event::Yield(previous)) == None);
    assert_eq!(task, running(current, Wake::Clear));
  }
}
