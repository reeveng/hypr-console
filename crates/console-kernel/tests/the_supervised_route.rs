use console_kernel::handles::{Boot, ByteCount, ChannelHandle, CreatedProcess, Kernel};
use console_kernel::interprocess_communication::supervised::{Failure, Route};
use console_kernel::interprocess_communication::{Outcome, Packet, Receipt, RequestIdentifier};

const REQUEST: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: 10,
};

fn connect(boot: &mut Boot, route: &mut Route) -> Result<CreatedProcess, Failure> {
  let server = boot.kernel.create_process(boot.root, boot.root_job)?;
  let handles = boot.kernel.handles(server.id)?;
  let handle = match handles.as_slice() {
    [handle] => *handle,
    _ => return Err(Failure::Offline),
  };
  let _installed = route.bind(server.id, || {
    Ok((
      ChannelHandle {
        process: boot.root,
        handle: server.channel,
      },
      ChannelHandle {
        process: server.id,
        handle,
      },
    ))
  })?;
  Ok(server)
}

#[test]
fn losing_a_grant_before_reply_keeps_the_request_until_settlement() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let server = connect(&mut boot, &mut route)?;
  let ticket = route.submit(&mut boot.kernel, boot.root, REQUEST)?;
  boot.kernel.close(boot.root, server.channel)?;
  assert!(matches!(
    route.reply(&mut boot.kernel, server.id, ticket, 4),
    Err(Failure::Transport(_))
  ));
  let Ok(first) = route.revoke();
  let Ok(second) = route.revoke();
  assert_eq!(
    first,
    Some(Receipt {
      packet: REQUEST,
      outcome: Outcome::PeerExited
    })
  );
  assert_eq!(second, None);
  assert_eq!(
    route.take(server.id, REQUEST.identifier),
    Err(Failure::Stale)
  );
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(first));
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(None));
  Ok(())
}

#[test]
fn a_late_exit_cannot_cancel_a_replacement_or_duplicate_the_refund() -> Result<(), Failure> {
  fn check_rebound_route(
    mut boot: Boot,
    mut route: Route,
    old: CreatedProcess,
  ) -> Result<(), Failure> {
    boot.kernel.kill(boot.root, old.process)?;
    let receipt = route.detach(old.id)?;
    assert!(matches!(
      route.bind(old.id, || Err(Failure::Offline)),
      Err(Failure::Stale)
    ));
    let new = connect(&mut boot, &mut route)?;
    let next = Packet {
      identifier: RequestIdentifier(2),
      ..REQUEST
    };
    assert_eq!(
      route.submit(&mut boot.kernel, boot.root, next),
      Err(Failure::Busy)
    );
    assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(receipt));
    let ticket = route.submit(&mut boot.kernel, boot.root, next)?;
    assert_eq!(route.detach(old.id), Err(Failure::Stale));
    assert_eq!(
      route.reply(&mut boot.kernel, old.id, ticket, 3),
      Err(Failure::Stale)
    );
    let result = route.reply(&mut boot.kernel, new.id, ticket, 4)?;
    assert_eq!(result.outcome, Outcome::Reply(4));
    assert_eq!(route.detach(new.id), Ok(None));
    assert_eq!(route.take(boot.root, next.identifier), Ok(Some(result)));
    Ok(())
  }

  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let old = connect(&mut boot, &mut route)?;
  let _request = route.submit(&mut boot.kernel, boot.root, REQUEST)?;
  check_rebound_route(boot, route, old)
}
