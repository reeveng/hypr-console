//! One frame per driver generation. The supervisor owns the device, DMA
//! buffers, and timeout. The driver has only its private frame and endpoint.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

pub mod frame;
#[path = "network_wire.rs"]
pub mod wire;
#[cfg(not(test))]
pub mod x86_64;

// A command can issue at most one mediated device request. Refusals
// consume no additional polls and never produce a successful completion.
fn transfer(
  request: u64,
  action: u64,
  length: u64,
  post: impl FnOnce(u64, u64) -> u64,
) -> Option<u64> {
  match (request, action, length) {
    (1.., wire::SEND, wire::FRAME_BYTES) => match post(wire::POST_SEND, length) {
      0 => Some(length),
      _ => None,
    },
    (1.., wire::RECEIVE, 0) => match post(wire::POLL_RECEIVE, 0) {
      count @ 1..=wire::FRAME_BYTES => Some(count),
      _ => None,
    },
    _ => None,
  }
}

#[cfg(not(test))]
fn serve(entry: frame::Entry) -> ! {
  // The QEMU session can withhold the first syscall to exercise timer preemption.
  if entry.extension == 1 {
    loop {
      core::hint::spin_loop();
    }
  }
  let gate = entry.call;
  let transferred = transfer(gate.argument, gate.value, gate.extra, |action, value| {
    x86_64::invoke(frame::Call {
      action,
      value,
      extra: 0,
      ..gate
    })
    .action
  });

  let (action, value) = match transferred {
    Some(count) => (wire::DONE, count),
    None => (wire::FAILED, 0),
  };
  x86_64::finish(frame::Call {
    action,
    value,
    extra: 0,
    ..gate
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn invalid_commands_never_reach_the_device() {
    for (request, action, length) in [
      (0, wire::SEND, 60),
      (1, wire::SEND, 59),
      (1, wire::SEND, 61),
      (1, wire::RECEIVE, 1),
      (1, wire::POST_SEND, 60),
      (1, wire::POLL_RECEIVE, 0),
    ] {
      let result = transfer(request, action, length, |_, _| unreachable!());
      assert_eq!(result, None);
    }
  }

  #[test]
  fn only_the_requested_direction_and_bounded_completion_can_succeed() {
    let sent = transfer(1, wire::SEND, 60, |operation, length| {
      assert_eq!((operation, length), (wire::POST_SEND, 60));
      0
    });
    assert_eq!(sent, Some(60));
    assert_eq!(transfer(1, wire::SEND, 60, |_, _| 1), None);

    for (response, expected) in [(0, None), (1, Some(1)), (60, Some(60)), (61, None)] {
      let received = transfer(2, wire::RECEIVE, 0, |operation, length| {
        assert_eq!((operation, length), (wire::POLL_RECEIVE, 0));
        response
      });
      assert_eq!(received, expected);
    }
  }
}
