use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};
use console_kernel_paravirtual_devices::block::{
  BlockError,
  recovery::{Completion, Queue, Request::*, Work},
  split_queue::Transfer::{Flush, Read},
};

const GOOD: Completion = Completion {
  id: 9,
  written: 513,
  status: 0,
};

#[test]
fn replies_are_scoped_to_the_waiting_phase_and_submission() {
  let mut queue = Queue::Available(3);
  let submit = Work::Submit {
    indices: (3, 4),
    request: Read(7),
  };
  assert_eq!(submit.services(), Ok([Service::BlockDevice].as_slice()));
  assert_eq!(
    Queue::apply_to(&mut queue, Start(Read(7))),
    Ok(Some(submit))
  );
  assert_eq!(
    Queue::apply_to(&mut queue, Submitted { index: 3, head: 9 }),
    Ok(None)
  );
  assert_eq!(
    Queue::apply_to(&mut queue, Submitted { index: 4, head: 9 }),
    Ok(Some(Work::Poll(4)))
  );

  for stale in [
    Start(Flush),
    Timeout(3),
    Polled {
      index: 3,
      produced: 6,
    },
    Completed {
      index: 4,
      result: GOOD,
    },
  ] {
    assert_eq!(Queue::apply_to(&mut queue, stale), Ok(None));
  }

  let Ok(saved) = Queue::initialize(&0, Some(queue));
  assert_eq!(saved.effect, None);
  let mut resumed = saved.state;
  let ready = Polled {
    index: 4,
    produced: 4,
  };
  assert_eq!(
    Queue::apply_to(&mut resumed, ready),
    Ok(Some(Work::Inspect(4)))
  );
  assert_eq!(Queue::apply_to(&mut resumed, Timeout(4)), Ok(None));
  let old = Completed {
    index: 3,
    result: GOOD,
  };
  assert_eq!(Queue::apply_to(&mut resumed, old), Ok(None));
  let valid = Completed {
    index: 4,
    result: GOOD,
  };
  assert_eq!(
    Queue::apply_to(&mut resumed, valid),
    Ok(Some(Work::Payload))
  );
  assert_eq!(resumed, Queue::Available(4));
}

#[test]
fn a_late_reply_cannot_reopen_a_retired_chain() {
  let mut queue = Queue::Available(u16::MAX);
  let Ok(start) = Queue::apply_to(&mut queue, Start(Read(7)));
  assert_eq!(
    start,
    Some(Work::Submit {
      indices: (u16::MAX, 0),
      request: Read(7),
    })
  );
  let submitted = Submitted { index: 0, head: 9 };
  assert_eq!(
    Queue::apply_to(&mut queue, submitted),
    Ok(Some(Work::Poll(0)))
  );
  let timeout = Work::Failed(BlockError::Timeout);
  assert_eq!(Queue::apply_to(&mut queue, Timeout(0)), Ok(Some(timeout)));

  for late in [
    Polled {
      index: 0,
      produced: 0,
    },
    Completed {
      index: 0,
      result: GOOD,
    },
    Start(Flush),
  ] {
    assert_eq!(Queue::apply_to(&mut queue, late), Ok(None));
    assert_eq!(queue, Queue::Retired);
  }
}
