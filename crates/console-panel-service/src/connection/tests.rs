use super::*;
use crate::host::LocalHost;
use console_operating_system_workers::HostWorkers;

type Failure = Box<dyn std::error::Error>;
const LIMIT: Duration = crate::CLOSE_PATIENCE;

#[test]
fn refresh_revokes_the_previous_ticket_and_refill_cannot_replace_it() {
  let Ok(start) = Reservation::initialize(&(), None);
  let mut reserve = start.state;
  let Ok(first) = reserve.observe(Request::Refresh);
  let first_id = Operation(1);
  assert_eq!(
    first,
    Some(Work::Submit(Tagged {
      id: first_id,
      value: Task::Prepare
    }))
  );
  assert_eq!(reserve.observe(Request::Replenish), Ok(None));
  let Ok(second) = reserve.observe(Request::Refresh);
  let second_id = Operation(2);
  assert_eq!(
    second,
    Some(Work::Submit(Tagged {
      id: second_id,
      value: Task::Prepare
    }))
  );
  assert_eq!(reserve.observe(Request::Ready(first_id)), Ok(None));
  assert_eq!(reserve.observe(Request::Failed(first_id)), Ok(None));
  assert_eq!(reserve, Reservation::Pending(second_id));
  assert_eq!(
    reserve.observe(Request::Ready(second_id)),
    Ok(Some(Work::Deliver))
  );
  assert_eq!(reserve.observe(Request::Ready(second_id)), Ok(None));
}

#[test]
fn a_refusal_releases_capacity_and_a_shutdown_revokes_outstanding_work() {
  let mut reserve = Reservation::Pending(Operation(7));
  assert_eq!(reserve.observe(Request::Failed(Operation(7))), Ok(None));
  assert_eq!(reserve, Reservation::Vacant(Operation(7)));
  let Ok(next) = reserve.observe(Request::Replenish);
  let id = Operation(8);
  assert_eq!(
    next,
    Some(Work::Submit(Tagged {
      id,
      value: Task::Connect
    }))
  );
  assert_eq!(reserve.observe(Request::Stop), Ok(Some(Work::Revoke)));
  assert_eq!(reserve.observe(Request::Refresh), Ok(None));
  assert_eq!(reserve.observe(Request::Ready(id)), Ok(None));
  assert_eq!(reserve.observe(Request::Stop), Ok(None));
  assert_eq!(reserve, Reservation::Closed);
}

#[test]
fn exhaustion_never_reuses_a_previous_reply_port() {
  let id = Operation(u128::MAX);
  let mut reserve = Reservation::Pending(id);
  assert_eq!(reserve.observe(Request::Refresh), Ok(Some(Work::Revoke)));
  assert_eq!(reserve.observe(Request::Ready(id)), Ok(None));
  assert_eq!(reserve, Reservation::Closed);
}

struct Harness {
  spare: Spare<u32>,
  jobs: Receiver<Job<u32>>,
}

impl Harness {
  fn start() -> Result<Self, Failure> {
    let (release, jobs) = sync_channel(2);
    let spare = HostWorkers::run(Spare::start_worker(move |job| {
      let _closed = release.try_send(job);
      Ok(())
    }))?;

    Ok(Self { spare, jobs })
  }
}

#[test]
fn a_replaced_worker_cannot_deliver_old_frames_to_a_new_opening() -> Result<(), Failure> {
  let Harness { mut spare, jobs } = Harness::start()?;
  let old = jobs.recv_timeout(LIMIT)?;
  assert_eq!(old.task, Task::Prepare);
  assert_eq!(spare.take(), Ok(None));
  let Ok(()) = spare.prepare();
  let Ok(()) = spare.replenish();
  let refresh = jobs.recv_timeout(LIMIT)?;
  assert_eq!(refresh.task, Task::Prepare);
  assert!(matches!(
    old.reply.try_send(11),
    Err(TrySendError::Disconnected(11))
  ));
  let Ok(()) = publish::<_, Never>(Ok(12), refresh.reply);
  assert_eq!(spare.take(), Ok(Some(12)));
  assert_eq!(spare.take(), Ok(None));
  let Ok(()) = spare.close(LIMIT).run(&mut LocalHost::default());
  assert!(matches!(jobs.try_recv(), Err(TryRecvError::Disconnected)));

  Ok(())
}

#[test]
fn a_failed_connection_releases_the_port_and_the_next_opening_can_retry() -> Result<(), Failure> {
  let Harness { mut spare, jobs } = Harness::start()?;
  let first = jobs.recv_timeout(LIMIT)?;
  let Ok(()) = publish(Err("connection refused"), first.reply);
  assert_eq!(spare.take(), Ok(None));
  let Ok(()) = spare.replenish();
  let refill = jobs.recv_timeout(LIMIT)?;
  assert_eq!(refill.task, Task::Connect);
  let Ok(()) = publish::<_, Never>(Ok(23), refill.reply);
  assert_eq!(spare.take(), Ok(Some(23)));
  let Ok(()) = spare.replenish();
  let outstanding = jobs.recv_timeout(LIMIT)?;
  let Ok(()) = spare.close(LIMIT).run(&mut LocalHost::default());
  assert!(matches!(
    outstanding.reply.try_send(24),
    Err(TrySendError::Disconnected(24))
  ));

  Ok(())
}

struct Blocked {
  spare: Spare<u32>,
  release: SyncSender<()>,
  calls: Receiver<Task>,
}

impl Blocked {
  fn startup() -> Result<Self, Failure> {
    let (release, blocked) = sync_channel(1);
    let (started, calls) = sync_channel(3);
    let mut pause = Some(blocked);
    let spare = HostWorkers::run(Spare::start_worker(move |job| {
      let _closed = started.try_send(job.task);

      match pause.take() {
        Some(held) => {
          let _released = held.recv_timeout(LIMIT);
        }
        None => {}
      }

      publish::<_, Never>(Ok(42), job.reply)
    }))?;
    let first = calls.recv_timeout(LIMIT)?;
    assert_eq!(first, Task::Prepare);

    Ok(Self {
      spare,
      release,
      calls,
    })
  }
}

#[test]
fn repeated_refreshes_queue_one_new_preparation_behind_the_active_job() -> Result<(), Failure> {
  let Blocked {
    mut spare,
    release,
    calls,
  } = Blocked::startup()?;
  let Ok(()) = spare.prepare();
  let Ok(()) = spare.prepare();
  let Ok(()) = spare.replenish();
  release.try_send(())?;
  let next = calls.recv_timeout(LIMIT)?;
  assert_eq!(next, Task::Prepare);
  let Ok(()) = spare.close(LIMIT).run(&mut LocalHost::default());
  assert!(matches!(calls.try_recv(), Err(TryRecvError::Disconnected)));

  Ok(())
}

#[test]
fn a_stalled_compositor_cannot_hold_shutdown_or_start_queued_work() -> Result<(), Failure> {
  let Blocked {
    mut spare,
    release,
    calls,
  } = Blocked::startup()?;
  let Ok(()) = spare.prepare();
  let Ok(()) = spare.close(Duration::ZERO).run(&mut LocalHost::default());
  release.try_send(())?;
  assert!(matches!(
    calls.recv_timeout(LIMIT),
    Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
  ));

  Ok(())
}
