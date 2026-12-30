#[path = "../src/userspace/scheduled/channel.rs"]
mod channel;

use channel::{Channel, Delivery, Receive, ReplyTarget};
use console_kernel::handles::{Boot, ByteCount, ChannelHandle, HandleError, Kernel};
use console_operating_system_consoleos::interprocess_communication::{
  Effect, Event, OperationIdentifier, Outcome, Packet, RequestIdentifier, Slot,
  storage::{Access, Denied, Dispatch, Submission},
  system_call::OPEN_DOCUMENT,
};

#[derive(Debug)]
enum Error {
  Handle(HandleError),
  Transport,
}

impl From<HandleError> for Error {
  fn from(error: HandleError) -> Self {
    Self::Handle(error)
  }
}

const FIRST: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: OPEN_DOCUMENT,
};

fn approve(channel: &Channel, packet: Packet) -> Result<Dispatch, Error> {
  let Ok(review) = channel.review(packet);

  match review {
    Submission::Document(request) => Ok(Dispatch::Approved(request)),
    Submission::Invalid | Submission::Message => Err(Error::Transport),
  }
}

fn pair(
  kernel: &mut Kernel,
  root: console_kernel::handles::ProcessId,
  job: console_kernel::handles::HandleValue,
) -> Result<(Channel, ChannelHandle, ChannelHandle), Error> {
  let (client, server) = endpoints(kernel, root, job)?;
  let channel = Channel::open(kernel, client, server)?;
  Ok((channel, client, server))
}

fn endpoints(
  kernel: &mut Kernel,
  root: console_kernel::handles::ProcessId,
  job: console_kernel::handles::HandleValue,
) -> Result<(ChannelHandle, ChannelHandle), Error> {
  let child = kernel.create_process(root, job)?;
  let handles = kernel.handles(child.id)?;
  let bootstrap = match handles.as_slice() {
    [endpoint] => *endpoint,
    _ => return Err(Error::Transport),
  };
  let client = ChannelHandle {
    process: child.id,
    handle: bootstrap,
  };
  let server = ChannelHandle {
    process: root,
    handle: child.channel,
  };

  Ok((client, server))
}

#[test]
fn failed_write_cannot_authorize_an_unreviewed_retry() -> Result<(), Error> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(1_048_576))?;
  let (mut channel, client, server) = pair(&mut kernel, root, root_job)?;
  let approval = approve(&channel, FIRST)?;
  let unauthorized = channel.submit(&mut kernel, server, approval, None);
  assert!(matches!(
    unauthorized,
    Err(channel::transport::Error::Transport)
  ));
  let (stale, peer) = kernel.create_channel(client.process)?;
  kernel.close(client.process, stale)?;
  kernel.close(client.process, peer)?;
  let invalid = ChannelHandle {
    process: client.process,
    handle: stale,
  };
  let rejected = channel.submit(&mut kernel, invalid, approval, None);
  assert!(matches!(
    rejected,
    Err(channel::transport::Error::Transport)
  ));
  assert_eq!(channel.slot(), Ok(Slot::Free));
  assert_eq!(channel.reserved(), Ok(0));
  let queued = channel.submit(&mut kernel, client, Dispatch::Plain(FIRST), None)?;
  assert!(matches!(queued, Some(Delivery::Queued)));
  let incoming = channel.receive(&mut kernel, server)?;
  assert!(matches!(incoming, Receive::Arrived(FIRST)));
  assert_eq!(
    channel.claim(&mut kernel, server, Access::Read),
    Err(Denied)
  );
  let sent = channel.reply(&mut kernel, server, ReplyTarget::Deferred(client), FIRST)?;
  assert!(matches!(
    sent,
    Some((Effect::Refunded { .. }, Delivery::Queued))
  ));
  let receipt = channel.take(FIRST.identifier)?;
  assert_eq!(receipt.map(|done| done.packet), Some(FIRST));
  Ok(())
}

#[test]
fn queue_revocation_and_direct_delivery_share_the_same_credit() -> Result<(), Error> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(1_048_576))?;
  let (mut channel, client, server) = pair(&mut kernel, root, root_job)?;
  let first = approve(&channel, FIRST)?;
  let queued = channel.submit(&mut kernel, client, first, Some(server))?;
  assert!(matches!(queued, Some(Delivery::Queued)));
  assert_eq!(
    channel.claim(&mut kernel, server, Access::Read),
    Err(Denied)
  );
  assert_eq!(channel.revoke(FIRST), Ok(()));
  let cancelled = channel.end(&mut kernel, server, Event::Cancel(FIRST.identifier))?;
  assert!(matches!(cancelled, Some(Effect::Refunded { .. })));
  let receipt = channel.take(FIRST.identifier)?;
  assert_eq!(receipt.map(|done| done.packet), Some(FIRST));
  let empty = channel.receive(&mut kernel, server)?;
  assert!(matches!(empty, Receive::Wait));

  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let next = Packet {
    operation,
    identifier: RequestIdentifier(2),
    ..FIRST
  };
  let second = approve(&channel, next)?;
  let direct = channel.submit(&mut kernel, client, second, Some(server))?;
  assert!(matches!(direct, Some(Delivery::Direct)));
  assert_eq!(channel.revoke(FIRST), Err(Denied));
  assert_eq!(channel.claim(&mut kernel, server, Access::Write), Ok(()));
  assert_eq!(
    channel.claim(&mut kernel, server, Access::Write),
    Err(Denied)
  );
  let sent = channel.reply(&mut kernel, server, ReplyTarget::Waiting(client), next)?;
  assert!(matches!(
    sent,
    Some((Effect::Refunded { .. }, Delivery::Direct))
  ));
  assert_eq!(channel.reserved(), Ok(0));
  Ok(())
}

#[test]
fn closing_the_sender_after_delivery_prevents_the_document_effect() -> Result<(), Error> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(1_048_576))?;
  let (mut channel, client, server) = pair(&mut kernel, root, root_job)?;
  let approval = approve(&channel, FIRST)?;
  let _queued = channel.submit(&mut kernel, client, approval, None)?;
  let received = channel.receive(&mut kernel, server)?;
  assert!(matches!(received, Receive::Arrived(FIRST)));
  kernel.close(client.process, client.handle)?;
  assert_eq!(
    channel.claim(&mut kernel, server, Access::Read),
    Err(Denied)
  );
  assert_eq!(channel.reserved(), Ok(1));
  let settled = channel.end(&mut kernel, server, Event::ClientExit)?;
  assert!(matches!(settled, Some(Effect::Refunded { .. })));
  let duplicate = channel.end(&mut kernel, server, Event::ClientExit)?;
  assert_eq!(duplicate, None);
  assert_eq!(channel.reserved(), Ok(0));
  Ok(())
}

#[test]
fn unrelated_traffic_cannot_displace_a_request_or_capture_a_reply() -> Result<(), Error> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(1_048_576))?;
  let (mut channel, client, server) = pair(&mut kernel, root, root_job)?;
  let (other, unrelated) = endpoints(&mut kernel, root, root_job)?;
  let approval = approve(&channel, FIRST)?;
  let before = kernel.budget(root, root_job)?;
  let rejected = channel.submit(&mut kernel, client, approval, Some(unrelated));
  assert!(matches!(
    rejected,
    Err(channel::transport::Error::Transport)
  ));
  assert_eq!(kernel.budget(root, root_job), Ok(before));
  let _queued = channel.submit(&mut kernel, client, approval, None)?;
  assert!(matches!(
    channel.receive(&mut kernel, unrelated),
    Err(channel::transport::Error::Transport)
  ));
  let delivery = channel.receive(&mut kernel, server)?;
  assert!(matches!(delivery, Receive::Arrived(FIRST)));
  assert_eq!(
    channel.claim(&mut kernel, unrelated, Access::Read),
    Err(Denied)
  );
  channel
    .claim(&mut kernel, server, Access::Read)
    .map_err(|_| Error::Transport)?;
  let wrong = channel.reply(&mut kernel, server, ReplyTarget::Deferred(other), FIRST);
  assert!(matches!(wrong, Err(channel::transport::Error::Transport)));
  let Ok(operation) = OperationIdentifier::from_wire(1);
  let modified = Packet { operation, ..FIRST };
  let mismatch = channel.reply(&mut kernel, server, ReplyTarget::Waiting(client), modified)?;
  assert!(matches!(mismatch, None));
  assert_eq!(channel.reserved(), Ok(1));
  let older = [37; 24];
  kernel.write(server.process, server.handle, &older, &[])?;
  let charged = kernel.budget(root, root_job)?;
  let blocked = channel
    .reply(&mut kernel, server, ReplyTarget::Waiting(client), FIRST)
    .map_err(Error::from);
  assert!(matches!(
    blocked,
    Err(Error::Handle(HandleError::ChannelFull))
  ));
  assert_eq!(kernel.budget(root, root_job), Ok(charged));
  assert_eq!(kernel.read_packet(client.process, client.handle), Ok(older));
  let sent = channel.reply(&mut kernel, server, ReplyTarget::Waiting(client), FIRST)?;
  assert!(matches!(
    sent,
    Some((Effect::Refunded { .. }, Delivery::Direct))
  ));
  assert_eq!(channel.reserved(), Ok(0));
  assert_eq!(kernel.budget(root, root_job), Ok(before));
  Ok(())
}

#[test]
fn replacement_keeps_the_receipt_and_rejects_old_approvals_and_endpoints() -> Result<(), Error> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(1_048_576))?;
  let (server, client) = endpoints(&mut kernel, root, root_job)?;
  let (replacement, new_client) = endpoints(&mut kernel, root, root_job)?;
  let mut channel = Channel::open(&mut kernel, client, server)?;
  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let write = Packet { operation, ..FIRST };
  let next = Packet {
    identifier: RequestIdentifier(2),
    ..write
  };
  let approved = approve(&channel, write)?;
  let old_review = approve(&channel, next)?;
  let started = channel.submit(&mut kernel, client, approved, Some(server))?;
  assert!(matches!(started, Some(Delivery::Direct)));
  assert!(matches!(
    channel.replace(&mut kernel, new_client, replacement),
    Err(channel::transport::Error::Transport)
  ));
  assert_eq!(channel.reserved(), Ok(1));
  kernel.exit(server.process)?;
  let settled = channel.end(&mut kernel, server, Event::ServerExit)?;
  assert!(matches!(settled, Some(Effect::Refunded { .. })));
  channel.replace(&mut kernel, new_client, replacement)?;
  let receipt = channel.take(write.identifier)?;
  assert_eq!(receipt.map(|done| done.outcome), Some(Outcome::PeerExited));
  let duplicate = channel.take(write.identifier)?;
  assert_eq!(duplicate, None);
  let Ok(stale) = channel.review(write);
  assert_eq!(stale, Submission::Invalid);
  let refused = channel.submit(&mut kernel, new_client, old_review, Some(replacement))?;
  assert!(matches!(refused, None));
  assert_eq!(channel.reserved(), Ok(0));
  let reviewed = approve(&channel, next)?;
  let _direct = channel.submit(&mut kernel, new_client, reviewed, Some(replacement))?;
  assert!(matches!(
    channel.end(&mut kernel, server, Event::ServerExit),
    Err(channel::transport::Error::Transport)
  ));
  assert_eq!(
    channel.claim(&mut kernel, server, Access::Write),
    Err(Denied)
  );
  assert_eq!(
    channel.claim(&mut kernel, replacement, Access::Write),
    Ok(())
  );
  let _reply = channel.reply(
    &mut kernel,
    replacement,
    ReplyTarget::Waiting(new_client),
    next,
  )?;
  assert_eq!(channel.reserved(), Ok(0));
  Ok(())
}
