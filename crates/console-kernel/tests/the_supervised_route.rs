use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_number_conversion::{fitted, fixed_index};
use console_kernel::handles::{
  Boot, ByteCount, ChannelHandle, ChannelPacket, CreatedProcess, HANDLE_COST, HandleError,
  Kernel, MESSAGE_BYTES_LIMIT, MESSAGE_COST,
};
use console_kernel::interprocess_communication::supervised::{Failure, Route};
use console_kernel::interprocess_communication::{
  OperationIdentifier, Outcome, Packet, Receipt, RequestIdentifier,
};

const REQUEST: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: 10,
};

const NEXT: Packet = Packet {
  identifier: RequestIdentifier(2),
  ..REQUEST
};

fn connect(boot: &mut Boot, route: &mut Route) -> Result<CreatedProcess, Failure> {
  let server = boot.kernel.create_process(boot.root, boot.root_job)?;
  let pair = endpoints(boot, &server)?;
  let _installed = route.bind(server.id, || Ok(pair))?;
  Ok(server)
}

fn endpoints(
  boot: &mut Boot,
  server: &CreatedProcess,
) -> Result<(ChannelHandle, ChannelHandle), Failure> {
  let handles = boot.kernel.handles(server.id)?;
  let handle = match handles.as_slice() {
    [handle] => *handle,
    _ => return Err(Failure::Offline),
  };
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
}

#[test]
fn payloads_share_the_message_limit_with_the_fixed_packet() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(1_048_576), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let server = connect(&mut boot, &mut route)?;
  let Ok(fixed) = fitted::<_, u32>(core::mem::size_of::<ChannelPacket>());
  let maximum = MESSAGE_BYTES_LIMIT.within_limits_subtract(fixed);
  let before = boot.kernel.budget(boot.root, boot.root_job)?;

  for size in [maximum.within_limits_add(1), u32::MAX] {
    assert_eq!(
      route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, size),
      Err(Failure::Transport(HandleError::MessageTooLarge))
    );
    assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(None));
  }

  let ticket = route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, maximum)?;

  for size in [maximum.within_limits_add(1), u32::MAX] {
    assert_eq!(
      route.reply_with_payload(&mut boot.kernel, server.id, ticket, 4, size),
      Err(Failure::Transport(HandleError::MessageTooLarge))
    );
    assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(None));
  }

  let reply = route.reply_with_payload(&mut boot.kernel, server.id, ticket, 5, maximum)?;
  assert_eq!(reply.outcome, Outcome::Reply(5));
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(Some(reply)));
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  Ok(())
}

#[test]
fn a_refused_request_keeps_its_number_and_a_refused_reply_stays_pending() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(4096), ByteCount(0), 0)?;
  let Ok(fixed) = fixed_index(core::mem::size_of::<ChannelPacket>());
  let share = HANDLE_COST
    .0
    .within_limits_add(MESSAGE_COST.0)
    .within_limits_add(fixed)
    .within_limits_add(5);
  let job = boot
    .kernel
    .create_job(boot.root, boot.root_job, ByteCount(share))?;
  let server = boot.kernel.create_process(boot.root, job)?;
  let pair = endpoints(&mut boot, &server)?;
  let Ok(mut route) = Route::new(boot.root);
  let _installed = route.bind(server.id, || Ok(pair))?;
  let client_before = boot.kernel.budget(boot.root, boot.root_job)?;
  let server_before = boot.kernel.budget(boot.root, job)?;

  assert_eq!(
    route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, 4096),
    Err(Failure::Transport(HandleError::OverBudget))
  );
  let ticket = route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, 256)?;
  assert_eq!(
    route.reply_with_payload(&mut boot.kernel, server.id, ticket, 3, 6),
    Err(Failure::Transport(HandleError::OverBudget))
  );
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(None));
  assert_eq!(
    route.submit(&mut boot.kernel, boot.root, NEXT),
    Err(Failure::Busy)
  );
  let reply = route.reply_with_payload(&mut boot.kernel, server.id, ticket, 4, 5)?;
  assert_eq!(reply.outcome, Outcome::Reply(4));
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(Some(reply)));
  assert_eq!(
    boot.kernel.budget(boot.root, boot.root_job),
    Ok(client_before)
  );
  assert_eq!(boot.kernel.budget(boot.root, job), Ok(server_before));
  Ok(())
}

#[test]
fn direct_cancellation_never_discards_an_unrelated_queued_packet() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let server = connect(&mut boot, &mut route)?;
  let (client, service) = endpoints(&mut boot, &server)?;
  let before = boot.kernel.budget(boot.root, boot.root_job)?;
  boot
    .kernel
    .write(client.process, client.handle, b"first", &[])?;
  assert_eq!(
    route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, 512),
    Err(Failure::Busy)
  );
  let first = boot.kernel.read(service.process, service.handle)?;
  assert_eq!(first.bytes, b"first");
  let ticket = route.submit_with_payload(&mut boot.kernel, boot.root, REQUEST, 512)?;
  boot
    .kernel
    .write(service.process, service.handle, b"other", &[])?;
  let charged = boot.kernel.budget(boot.root, boot.root_job)?;
  assert_eq!(
    route.reply_with_payload(&mut boot.kernel, server.id, ticket, 1, 512),
    Err(Failure::Busy)
  );
  let receipt = route.cancel(boot.root, ticket)?;
  assert_eq!(receipt.outcome, Outcome::Cancelled);
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(Some(receipt)));
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(charged));
  let other = boot.kernel.read(client.process, client.handle)?;
  assert_eq!(other.bytes, b"other");
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  Ok(())
}

#[test]
fn a_crashed_service_cannot_settle_another_routes_identical_request() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut network) = Route::new(boot.root);
  let Ok(mut storage) = Route::new(boot.root);
  let driver = connect(&mut boot, &mut network)?;
  let store = connect(&mut boot, &mut storage)?;
  let retired = network.submit(&mut boot.kernel, boot.root, REQUEST)?;
  let current = storage.submit(&mut boot.kernel, boot.root, REQUEST)?;
  boot.kernel.kill(boot.root, driver.process)?;
  let refund = network.detach(driver.id)?;
  assert!(matches!(
    refund,
    Some(Receipt {
      outcome: Outcome::PeerExited,
      ..
    })
  ));
  assert_eq!(storage.detach(driver.id), Err(Failure::Stale));
  assert_eq!(storage.cancel(boot.root, retired), Err(Failure::Stale));
  assert_eq!(storage.cancel(store.id, current), Err(Failure::Stale));
  assert_eq!(
    storage.reply(&mut boot.kernel, store.id, retired, 9),
    Err(Failure::Stale)
  );
  assert_eq!(
    storage.reply(&mut boot.kernel, driver.id, current, 9),
    Err(Failure::Stale)
  );
  let receipt = storage.reply(&mut boot.kernel, store.id, current, 4)?;
  assert_eq!(receipt.outcome, Outcome::Reply(4));
  assert_eq!(storage.cancel(boot.root, current), Err(Failure::Stale));
  assert_eq!(
    storage.reply(&mut boot.kernel, store.id, current, 5),
    Err(Failure::Stale)
  );
  assert_eq!(
    storage.take(boot.root, REQUEST.identifier),
    Ok(Some(receipt))
  );
  assert_eq!(storage.take(boot.root, REQUEST.identifier), Ok(None));
  Ok(())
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
  assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Revoked));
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
fn cancelling_preserves_the_receipt_until_its_owner_claims_it() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let server = connect(&mut boot, &mut route)?;
  let before = boot.kernel.budget(boot.root, boot.root_job)?;
  let objects = boot.kernel.object_count()?;
  let ticket = route.submit(&mut boot.kernel, boot.root, REQUEST)?;
  let receipt = route.cancel(boot.root, ticket)?;
  assert_eq!(receipt.packet, REQUEST);
  assert_eq!(receipt.outcome, Outcome::Cancelled);
  assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Stale));
  assert_eq!(
    route.reply(&mut boot.kernel, server.id, ticket, 9),
    Err(Failure::Stale)
  );
  assert_eq!(
    route.take(server.id, REQUEST.identifier),
    Err(Failure::Stale)
  );
  assert_eq!(route.take(boot.root, NEXT.identifier), Ok(None));
  assert_eq!(
    route.submit(&mut boot.kernel, boot.root, NEXT),
    Err(Failure::Busy)
  );
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(Some(receipt)));
  assert_eq!(route.take(boot.root, REQUEST.identifier), Ok(None));
  assert_eq!(
    route.submit(&mut boot.kernel, boot.root, REQUEST),
    Err(Failure::Busy)
  );
  let current = route.submit(&mut boot.kernel, boot.root, NEXT)?;
  assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Stale));
  let reply = route.reply(&mut boot.kernel, server.id, current, 8)?;
  assert_eq!(reply.outcome, Outcome::Reply(8));
  assert_eq!(route.take(boot.root, NEXT.identifier), Ok(Some(reply)));
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  assert_eq!(boot.kernel.object_count(), Ok(objects));
  Ok(())
}

#[test]
fn a_lost_channel_cannot_trap_credit_or_lose_the_operation_on_restart() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let server = connect(&mut boot, &mut route)?;
  let Ok(operation) = OperationIdentifier::from_wire(42);
  let packet = Packet {
    operation,
    ..REQUEST
  };
  let ticket = route.submit(&mut boot.kernel, boot.root, packet)?;
  boot.kernel.close(boot.root, server.channel)?;
  assert!(matches!(
    route.reply(&mut boot.kernel, server.id, ticket, 4),
    Err(Failure::Transport(_))
  ));
  let cancelled = route.cancel(boot.root, ticket)?;
  assert_eq!(
    cancelled,
    Receipt {
      packet,
      outcome: Outcome::Cancelled
    }
  );
  boot.kernel.kill(boot.root, server.process)?;
  assert_eq!(route.detach(server.id), Ok(None));
  assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Offline));
  let _new = connect(&mut boot, &mut route)?;
  assert_eq!(
    route.submit(&mut boot.kernel, boot.root, NEXT),
    Err(Failure::Busy)
  );
  assert_eq!(
    route.take(boot.root, packet.identifier),
    Ok(Some(cancelled))
  );
  let active = route.submit(&mut boot.kernel, boot.root, NEXT)?;
  assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Stale));
  let terminal = route.cancel(boot.root, active)?;
  assert_eq!(terminal.outcome, Outcome::Cancelled);
  assert_eq!(route.revoke(), Ok(None));
  assert_eq!(route.take(boot.root, NEXT.identifier), Ok(Some(terminal)));
  assert_eq!(route.take(boot.root, NEXT.identifier), Ok(None));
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

#[test]
fn failed_grants_can_retry_but_do_not_revive_a_retired_server() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let Ok(mut route) = Route::new(boot.root);
  let old = connect(&mut boot, &mut route)?;
  assert_eq!(route.detach(old.id), Ok(None));
  let next = boot.kernel.create_process(boot.root, boot.root_job)?;
  let (client, server) = endpoints(&mut boot, &next)?;
  assert!(matches!(
    route.bind(next.id, || Err(Failure::Offline)),
    Err(Failure::Offline)
  ));
  assert!(matches!(
    route.bind(next.id, || Ok((server, client))),
    Err(Failure::Stale)
  ));
  assert!(matches!(
    route.bind(old.id, || Err(Failure::Offline)),
    Err(Failure::Stale)
  ));
  let bound = route.bind(next.id, || Ok((client, server)))?;
  assert_eq!(bound.process, client.process);
  assert_eq!(bound.handle, client.handle);
  assert!(matches!(
    route.bind(next.id, || Err(Failure::Offline)),
    Err(Failure::Busy)
  ));
  let Ok(revoked) = route.revoke();
  assert_eq!(revoked, None);
  assert!(matches!(
    route.bind(next.id, || Err(Failure::Offline)),
    Err(Failure::Revoked)
  ));
  Ok(())
}
