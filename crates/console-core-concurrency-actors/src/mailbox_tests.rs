//! Exercise the real mailbox with a fixed input order and no worker timing.

use super::*;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::distinct::{Changed, Distinct, Request};
use console_core_state_machine::{Queued, SingleTransition};

type Counter = Queued<Distinct<u32>>;
type Inbox = Arrivals<Counter>;
type Failure = Box<dyn std::error::Error>;

#[test]
fn reads_preserve_the_pending_save_and_a_burst_needs_one_idle_save() {
  let Ok(SingleTransition {
    state: mut phase, ..
  }) = Inbox::initialize(&(), None);
  let (reply, _answered) = sync_channel(1);

  for value in [1, 2] {
    let request = Envelope::Send(Request::Observe(value), ReplyTo::Waiting(reply.clone()));
    let Ok(action) = Inbox::apply_to(&mut phase, Ok(request));
    assert!(matches!(action, Some(Action::Handle(..))));
    assert_eq!(phase, Phase::Polling);
  }

  let read = || Envelope::Read(Box::new(|_| {}));
  let Ok(project) = Inbox::apply_to(&mut phase, Ok(read()));
  assert!(matches!(project, Some(Action::Project(_))));
  assert_eq!(phase, Phase::Polling);
  let Ok(save) = Inbox::apply_to(&mut phase, Err(TryRecvError::Empty));
  assert!(matches!(save, Some(Action::Save)));
  assert_eq!(phase, Phase::Waiting);
  assert!(matches!(
    Inbox::apply_to(&mut phase, Err(TryRecvError::Empty)),
    Ok(Some(Action::Idle))
  ));
  assert_eq!(phase, Phase::Waiting);
  let Ok(again) = Inbox::apply_to(&mut phase, Ok(read()));
  assert!(matches!(again, Some(Action::Project(_))));
  assert_eq!(phase, Phase::Waiting);
  let request = Envelope::Send(Request::Invalidate, ReplyTo::Waiting(reply));
  let Ok(resumed) = Inbox::apply_to(&mut phase, Ok(request));
  assert!(matches!(resumed, Some(Action::Handle(..))));
  assert_eq!(phase, Phase::Polling);
}

#[test]
fn a_disconnected_actor_never_dispatches_a_late_projection() {
  for mut phase in [Phase::Polling, Phase::Waiting] {
    let Ok(close) = Inbox::apply_to(&mut phase, Err(TryRecvError::Disconnected));
    assert!(matches!(close, Some(Action::Close(None))));
    let (observed, probe) = sync_channel(1);
    let late = Envelope::Read(Box::new(move |_| {
      assert_eq!(observed.try_send(()), Ok(()));
    }));
    let Ok(refused) = Inbox::apply_to(&mut phase, Ok(late));
    assert!(matches!(
      &refused,
      Some(Action::Close(Some(Envelope::Read(_))))
    ));
    assert_eq!(probe.try_recv(), Err(TryRecvError::Empty));
    drop(refused);
    assert_eq!(probe.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(phase, Phase::Closed);
    let Ok(repeated) = Inbox::apply_to(&mut phase, Err(TryRecvError::Disconnected));
    let Ok(late_end) = Inbox::apply_to(&mut phase, Ok(Envelope::End));
    assert!(matches!((repeated, late_end), (None, None)));
  }
}

struct FinalSave {
  saved: SyncSender<Distinct<u32>>,
  refused: Receiver<Reply<Changed>>,
}

impl Keeper<Counter> for FinalSave {
  fn previous(&self) -> Result<Option<Distinct<u32>>, Never> {
    Ok(None)
  }

  fn idle(&mut self, state: &Distinct<u32>) -> Result<(), Never> {
    assert_eq!(self.refused.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(self.saved.try_send(*state), Ok(()));
    Ok(())
  }
}

#[test]
fn closing_releases_buffered_replies_before_saving_only_the_accepted_prefix()
-> Result<(), Failure> {
  let (mailbox, received) = sync_channel(4);
  let Ok(worker) = WorkerId::from_bits(1);
  let actor = Actor::<Counter> {
    worker,
    mailbox,
    reply_timeout: REPLY_TIMEOUT,
  };
  let Ok(mut events) = Completions::new(NonZeroU16::MIN.within_limits_add(2));
  actor.try_submit(&mut events, 1_u32, Request::Observe(10))?;
  assert!(matches!(actor.mailbox.try_send(Envelope::End), Ok(())));
  actor.try_submit(&mut events, 2, Request::Observe(20))?;
  let Ok(refused) = queue_waiter(&actor);
  assert_eq!(
    actor.try_submit(&mut events, 3, Request::Invalidate),
    Err(SubmitError::MailboxFull(Request::Invalidate))
  );

  let snapshot = run_until_close(received, refused)?;
  assert_eq!(snapshot.try_recv(), Ok(Distinct::Current(10)));
  assert_eq!(snapshot.try_recv(), Err(TryRecvError::Disconnected));
  assert_eq!(
    events.try_recv(),
    Ok(Completion {
      id: 1,
      result: Ok(vec![Changed])
    })
  );
  assert_eq!(
    events.try_recv(),
    Ok(Completion {
      id: 2,
      result: Err(SendError::Closed)
    })
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
  assert_eq!(
    actor.try_submit(&mut events, 4, Request::Invalidate),
    Err(SubmitError::Closed(Request::Invalidate))
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
  Ok(())
}

fn run_until_close(
  received: Receiver<Envelope<Counter>>,
  refused: Receiver<Reply<Changed>>,
) -> Result<Receiver<Distinct<u32>>, StopReason> {
  let (saved, snapshot) = sync_channel(1);
  let serving = Serving {
    input: (),
    keeper: FinalSave { saved, refused },
    policy: Supervision::<Counter>::default(),
  };
  serve(serving, Distinct::Unknown, received)?;
  Ok(snapshot)
}

fn queue_waiter(actor: &Actor<Counter>) -> Result<Receiver<Reply<Changed>>, Never> {
  let (waiting, refused) = sync_channel(1);
  let behind = Envelope::Send(Request::Observe(30), ReplyTo::Waiting(waiting));
  assert!(matches!(actor.mailbox.try_send(behind), Ok(())));
  Ok(refused)
}
