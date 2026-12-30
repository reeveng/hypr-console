use super::*;

#[kani::proof]
#[kani::unwind(6)]
fn a_batch_retires_once_after_every_submitted_controller_completes() {
  let left = drm::control::from_u32(1).unwrap();
  let right = drm::control::from_u32(2).unwrap();
  let [first, second] = if kani::any() {
    [left, right]
  } else {
    [right, left]
  };
  let first_time = Duration::from_millis(kani::any::<u8>().into());
  let second_time = Duration::from_millis(kani::any::<u8>().into());
  let mut flips = Presentations::default();
  let Ok(()) = flips.add(left);
  let Ok(()) = flips.add(right);
  let Ok(()) = flips.queued(left, Slot::Second);
  let Ok(()) = flips.queued(right, Slot::Second);
  let Ok(first_writable) = flips.writable(first);
  assert_eq!(first_writable, None);
  let Ok(second_writable) = flips.writable(second);
  assert_eq!(second_writable, None);
  let Ok(before_any_completion) = flips.finish_batch();
  assert_eq!(before_any_completion, None);

  assert_eq!(
    flips.complete(first, first_time, 1),
    Ok(Completion::Accepted)
  );
  assert_eq!(
    flips.complete(first, Duration::MAX, 2),
    Ok(Completion::Ignored)
  );
  let Ok(first_writable) = flips.writable(first);
  assert_eq!(first_writable, Some(Slot::First));
  let Ok(second_writable) = flips.writable(second);
  assert_eq!(second_writable, None);
  let Ok(before_all_complete) = flips.finish_batch();
  assert_eq!(before_all_complete, None);

  assert_eq!(
    flips.complete(second, second_time, 3),
    Ok(Completion::Accepted)
  );
  let Ok(second_writable) = flips.writable(second);
  assert_eq!(second_writable, Some(Slot::First));
  let Ok(completed) = flips.finish_batch();
  assert_eq!(
    completed,
    Some(vec![
      Flip {
        controller: first,
        timestamp: first_time,
        sequence: 1
      },
      Flip {
        controller: second,
        timestamp: second_time,
        sequence: 3
      },
    ])
  );
  let Ok(duplicate) = flips.finish_batch();
  assert_eq!(duplicate, None);
}

#[kani::proof]
#[kani::unwind(4)]
fn retiring_an_old_scanout_does_not_make_the_reopened_scanout_writable() {
  let controller = drm::control::from_u32(1).unwrap();
  let mut old = Presentations::default();
  let Ok(()) = old.add(controller);
  let Ok(()) = old.queued(controller, Slot::Second);

  // Scanout owns both its descriptor and its Presentations. Kernel flip
  // events are read from the descriptor that submitted the flip.
  let mut reopened = Presentations::default();
  let Ok(()) = reopened.add(controller);
  let Ok(()) = reopened.queued(controller, Slot::Second);
  assert_eq!(
    old.complete(controller, Duration::ZERO, 1),
    Ok(Completion::Accepted)
  );
  let Ok(old_completed) = old.finish_batch();
  assert_eq!(
    old_completed,
    Some(vec![Flip {
      controller,
      timestamp: Duration::ZERO,
      sequence: 1
    }])
  );
  let Ok(new_completed) = reopened.finish_batch();
  assert_eq!(new_completed, None);
  let Ok(new_writable) = reopened.writable(controller);
  assert_eq!(new_writable, None);
}
