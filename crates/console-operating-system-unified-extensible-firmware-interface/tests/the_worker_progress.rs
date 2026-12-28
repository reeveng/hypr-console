#[path = "../src/userspace/scheduled/progress.rs"]
mod progress;

use console_operating_system_consoleos::interprocess_communication::{
  Packet, RequestIdentifier, Slot,
};
use progress::{
  Progress,
  Step::{Continue, Finish},
};

const FIRST: Packet = Packet {
  identifier: RequestIdentifier(1),
  value: 0,
  operation: None,
};

#[test]
fn the_worker_only_proves_progress_after_the_stalled_request_was_preempted() {
  let slot = Slot::Received(FIRST);
  let client = Some(FIRST.identifier);
  let other = Packet {
    identifier: RequestIdentifier(2),
    ..FIRST
  };
  let unrelated = [
    (Slot::Free, client),
    (Slot::Queued(FIRST), client),
    (Slot::Received(other), client),
    (slot, Some(other.identifier)),
    (slot, None),
  ];
  let mut worker = Progress::default();

  for (channel, waiting) in unrelated {
    let Ok(()) = worker.preempt(channel, waiting);
    assert_eq!(worker.heartbeat(slot, client), Ok(Continue));
    assert_eq!(worker, Progress::Waiting);
  }

  let Ok(()) = worker.preempt(slot, client);

  for (step, expected) in [
    (Continue, Progress::Once),
    (Continue, Progress::Twice),
    (Finish, Progress::Complete),
    (Continue, Progress::Overrun),
    (Continue, Progress::Overrun),
  ] {
    let before = worker;

    for (channel, waiting) in unrelated {
      assert_eq!(worker.heartbeat(channel, waiting), Ok(Continue));
    }

    let Ok(()) = worker.preempt(slot, client);
    assert_eq!(worker, before);
    assert_eq!(worker.heartbeat(slot, client), Ok(step));
    assert_eq!(worker, expected);
  }
}
