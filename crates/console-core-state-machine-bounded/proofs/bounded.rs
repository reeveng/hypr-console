//! Run with `cargo kani -p console-core-state-machine-bounded --lib --harness bounded`.

use super::*;

fn queue_with(before: [Option<u8>; 2], seed: u8) -> Queue<u8, 2> {
  let mut queue = Queue::EMPTY;
  if kani::any() {
    assert!(queue.push(seed).is_ok());
    let Ok(_) = queue.pop();
  }
  for value in before.into_iter().flatten() {
    assert!(queue.push(value).is_ok());
  }

  queue
}

#[kani::proof]
#[kani::unwind(8)]
fn committing_effects_is_atomic_and_spends_only_the_accepted_credits() {
  let occupied: u8 = kani::any();
  let length: u8 = kani::any();
  kani::assume(occupied <= 2 && length <= 3);
  let original_state: u64 = kani::any();
  let next: u64 = kani::any();
  let initial_credit: u32 = kani::any();
  let mut credits = EffectCredits(initial_credit);
  let [first, second]: [u8; 2] = kani::any();
  let before = [
    (occupied > 0).then_some(first),
    (occupied > 1).then_some(second),
  ];
  let mut machine = Transitions {
    state: original_state,
    queue: queue_with(before, first),
  };
  let offered: [u8; 3] = kani::any();
  let [new_first, new_second, _third] = offered;
  let effects = &offered[..usize::from(length)];
  let mut streamed = Queue {
    slots: machine.queue.slots,
    head: machine.queue.head,
    len: machine.queue.len,
  };
  let mut budget = EffectCredits(initial_credit);
  let Ok(mut turn) = Turn::begin(&mut streamed, &budget);
  let Ok(()) = turn.offer_all(effects.iter().copied());
  let admission = turn.finish(&mut budget);
  let result = machine.commit(Proposal { next, effects }, &mut credits);
  assert_eq!(admission, result);
  assert_eq!(budget, credits);
  assert_eq!(streamed.head, machine.queue.head);
  assert_eq!(streamed.len, machine.queue.len);
  assert_eq!(streamed.slots, machine.queue.slots);

  let expected = if u32::from(length) > initial_credit || occupied + length > 2 {
    let reason = if u32::from(length) > initial_credit {
      Backpressure::Credits
    } else {
      Backpressure::Queue
    };
    assert_eq!(result, Err(reason));
    assert_eq!(machine.state, original_state);
    assert_eq!(credits.0, initial_credit);
    before
  } else {
    assert_eq!(result, Ok(()));
    assert_eq!(machine.state, next);
    assert_eq!(credits.0, initial_credit - u32::from(length));
    match (occupied, length) {
      (_, 0) => before,
      (0, 1) => [Some(new_first), None],
      (0, 2) => [Some(new_first), Some(new_second)],
      (1, 1) => [Some(first), Some(new_first)],
      _ => unreachable!(),
    }
  };
  let Ok(queued_first) = machine.next_effect();
  let Ok(queued_second) = machine.next_effect();
  let Ok(empty) = machine.next_effect();
  assert_eq!([queued_first, queued_second], expected);
  assert_eq!(empty, None);
}

#[kani::proof]
#[kani::unwind(6)]
fn ring_admission_and_removal_change_only_the_selected_slot() {
  let position = usize::from(kani::any::<u8>() % 3);
  let length = usize::from(kani::any::<u8>() % 4);
  let values: [u8; 3] = kani::any();
  let value = kani::any();
  let mut queue: Queue<u8, 3> = Queue::EMPTY;
  for _ in 0..position {
    assert!(queue.push(value).is_ok());
    let Ok(popped) = queue.pop();
    assert_eq!(popped, Some(value));
  }
  for &queued in &values[..length] {
    assert!(queue.push(queued).is_ok());
  }
  let mut slots = queue.slots;
  if kani::any() {
    let Ok(popped) = queue.pop();
    if length == 0 {
      assert_eq!(popped, None);
    } else {
      assert_eq!(popped, Some(values[0]));
      slots[position] = None;
    }
  } else if length == 3 {
    assert_eq!(queue.push(value), Err(value));
  } else {
    assert_eq!(queue.push(value), Ok(()));
    slots[(position + length) % 3] = Some(value);
  }
  assert_eq!(queue.slots, slots);
}

#[kani::proof]
fn an_empty_capacity_rejects_an_enqueue_and_returns_no_items() {
  let mut queue: Queue<u8, 0> = Queue::EMPTY;
  let offered = kani::any();
  assert_eq!(queue.push(offered), Err(offered));
  assert!(matches!(queue.tail_mut(), Ok(None)));
  let Ok(removed) = queue.pop();
  assert_eq!(removed, None);
}
