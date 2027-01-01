//! One page of ring-3 driver code. Each generation owns one endpoint.
//! Submit one VirtIO command, poll its completion and acknowledge it
//! before accepting another request. The supervisor owns all DMA addresses.

#![cfg_attr(not(test), no_std, no_main)]

pub mod frame;
#[path = "../../console-operating-system-consoleos-interprocess-communication/src/block/driver/wire.rs"]
mod wire;
#[cfg(not(test))]
pub mod x86_64;

use frame::Call;

#[cfg(not(test))]
fn serve(entry: frame::Entry) -> ! {
  // The QEMU session can withhold the first syscall to exercise timer preemption.
  if entry.extension == 1 {
    loop {
      core::hint::spin_loop();
    }
  }
  drive(entry.call, x86_64::invoke);
  x86_64::stop()
}

// COMPLETE suspends the driver until the supervisor offers the next
// request. Even if resumed unexpectedly, a retired turn cannot post again.
fn drive(mut request: Call, mut invoke: impl FnMut(Call) -> Call) {
  let mut last = 0;
  for _ in 0..wire::MAX_BLOCK_REQUESTS {
    let Call {
      action: operation,
      value: number,
      extra: sector,
      ..
    } = request;
    if number <= last {
      return;
    }
    last = number;

    let opcode = match (operation, sector) {
      (wire::READ, 0..=1) => wire::VIRTIO_READ,
      (wire::WRITE, 0..=1) => wire::VIRTIO_WRITE,
      (wire::FLUSH, 0) => wire::VIRTIO_FLUSH,
      _ => return,
    };
    let mut reply = invoke(Call {
      action: opcode,
      ..request
    });
    for _ in 0..wire::MAX_BLOCK_POLLS {
      match reply.action {
        wire::PENDING => {
          reply = invoke(Call {
            action: wire::POLL,
            ..request
          })
        }
        wire::FINISHED => break,
        _ => return,
      }
    }

    match reply.action {
      wire::FINISHED => {
        request = invoke(Call {
          action: wire::COMPLETE,
          ..request
        })
      }
      _ => return,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const FIRST: Call = Call {
    handle: 10,
    argument: 20,
    action: wire::READ,
    value: 1,
    extra: 1,
  };

  #[test]
  fn a_duplicate_request_cannot_repeat_an_acknowledged_command() {
    for (operation, sector, opcode) in [
      (wire::READ, 1, wire::VIRTIO_READ),
      (wire::WRITE, 0, wire::VIRTIO_WRITE),
      (wire::FLUSH, 0, wire::VIRTIO_FLUSH),
    ] {
      let request = Call {
        action: operation,
        extra: sector,
        ..FIRST
      };
      let mut trace = Vec::new();
      drive(request, |command| {
        trace.push(command);
        match command.action {
          wire::COMPLETE => request,
          wire::POLL => Call {
            action: wire::FINISHED,
            ..request
          },
          _ => Call {
            action: wire::PENDING,
            ..request
          },
        }
      });
      assert_eq!(
        trace,
        [opcode, wire::POLL, wire::COMPLETE].map(|action| Call { action, ..request })
      );
    }
  }

  #[test]
  fn invalid_operations_and_sectors_never_post() {
    for (action, extra) in [(wire::READ, 2), (wire::WRITE, 2), (wire::FLUSH, 1), (99, 0)] {
      drive(
        Call {
          action,
          extra,
          ..FIRST
        },
        |_| unreachable!(),
      );
    }
    drive(Call { value: 0, ..FIRST }, |_| unreachable!());
  }

  #[test]
  fn pending_commands_expire_without_a_completion() {
    let mut polls = 0;
    drive(FIRST, |command| {
      match command.action {
        wire::VIRTIO_READ => {}
        wire::POLL => polls += 1,
        _ => unreachable!(),
      }
      Call {
        action: wire::PENDING,
        ..command
      }
    });
    assert_eq!(polls, 4096);
  }

  #[test]
  fn even_a_successful_fifth_transfer_cannot_enable_a_sixth() {
    let mut completions = 0;
    let mut posts = 0;
    drive(FIRST, |command| match command.action {
      wire::VIRTIO_READ => {
        posts += 1;
        Call {
          action: wire::FINISHED,
          ..command
        }
      }
      wire::COMPLETE => {
        completions += 1;
        Call {
          value: command.value + 1,
          ..FIRST
        }
      }
      _ => unreachable!(),
    });
    assert_eq!((posts, completions), (5, 5));
  }
}
