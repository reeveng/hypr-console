//! One replaceable pending view, one writer and one bounded prepare waiter.
//! Actor revisions fence out-of-order callbacks. A coalesced successor can
//! satisfy a pending preparation. Waits and disk I/O happen outside locks.

use super::{Arguments, Effect, Launch, Sessions};
use console_concurrency::{
  HostWorkers, Latest, LatestReceiver, LatestSender, WorkerStopped, Workers,
};
use console_core_never::Never;
use console_core_time::{ElapsedTime, MonotonicClock};
use console_operating_system::program_lifetime::SystemMonotonicClock;
use console_operating_system::recovery::{Listener, Outcome};
use console_program_contract::recovery::Policy;
use console_waiting::clock::Instant;
use std::cmp::Ordering;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, Weak, mpsc};

struct Capture<T> {
  revision: u64,
  value: Option<T>,
}

impl<T> Capture<T> {
  fn confirmation(&self, ordering: Ordering, outcome: Outcome) -> Result<Outcome, Never> {
    Ok(match (ordering, outcome) {
      (Ordering::Less, _) => Outcome::AtRisk,
      (Ordering::Equal, Outcome::Current) => Outcome::Committed(self.revision),
      (Ordering::Equal | Ordering::Greater, _) => outcome,
    })
  }
}

struct Waiter {
  revision: u64,
  result: mpsc::SyncSender<Outcome>,
}

enum Published<T> {
  Empty,
  Fresh(Capture<T>, Outcome),
  Checked(Capture<T>),
}

impl<T> Published<T> {
  fn publish(
    capture: &Capture<T>,
    send: &mut impl FnMut(&T) -> Result<Outcome, Never>,
  ) -> Result<Outcome, Never> {
    match &capture.value {
      Some(view) => send(view),
      None => Ok(Outcome::AtRisk),
    }
  }

  fn confirm(
    self,
    waiter: Waiter,
    send: &mut impl FnMut(&T) -> Result<Outcome, Never>,
  ) -> Result<Self, Never> {
    match self {
      Self::Empty => {
        let initial = match waiter.revision {
          0 => Outcome::Current,
          _ => Outcome::AtRisk,
        };
        let _expired = waiter.result.try_send(initial);
        Ok(self)
      }
      Self::Fresh(capture, outcome) => Self::report(capture, outcome, waiter),
      Self::Checked(ref capture) => {
        let Ok(outcome) = Self::recheck(capture, waiter.revision, send);
        let _expired = waiter.result.try_send(outcome);
        Ok(self)
      }
    }
  }

  fn recheck(
    capture: &Capture<T>,
    revision: u64,
    send: &mut impl FnMut(&T) -> Result<Outcome, Never>,
  ) -> Result<Outcome, Never> {
    match capture.revision.cmp(&revision) {
      Ordering::Less => Ok(Outcome::AtRisk),
      Ordering::Equal | Ordering::Greater => Self::publish(capture, send),
    }
  }

  fn report(capture: Capture<T>, outcome: Outcome, waiter: Waiter) -> Result<Self, Never> {
    let ordering = capture.revision.cmp(&waiter.revision);
    let Ok(confirmation) = capture.confirmation(ordering, outcome);

    match (ordering, waiter.result.try_send(confirmation)) {
      (Ordering::Equal, Ok(())) => Ok(Self::Checked(capture)),
      (Ordering::Less | Ordering::Greater, Ok(())) => Ok(Self::Fresh(capture, outcome)),
      (_, Err(_expired)) => Ok(Self::Fresh(capture, outcome)),
    }
  }
}

struct Publisher<T> {
  incoming: LatestReceiver<Capture<T>>,
  checks: LatestReceiver<Waiter>,
  published: Published<T>,
}

impl<T> Publisher<T> {
  fn turn(&mut self, send: &mut impl FnMut(&T) -> Result<Outcome, Never>) -> Result<(), Never> {
    let Ok(request) = self.checks.take();
    let Ok(view) = self.incoming.take();

    match view {
      Some(capture) => {
        let Ok(outcome) = Published::publish(&capture, send);
        self.published = Published::Fresh(capture, outcome);
      }
      None => {}
    }

    match request {
      Some(waiter) => {
        let published = std::mem::replace(&mut self.published, Published::Empty);
        let Ok(confirmed) = published.confirm(waiter, send);
        self.published = confirmed;
      }
      None => {}
    }

    Ok(())
  }
}

enum Queue<T> {
  Running {
    worker: Latest,
    latest: u64,
    updates: LatestSender<Capture<T>>,
    requests: LatestSender<Waiter>,
  },
  Closed,
}

impl<T> Queue<T> {
  fn offer(&mut self, revision: u64, value: Option<T>) -> Result<(), WorkerStopped> {
    let (worker, latest, updates) = match self {
      Self::Running {
        worker,
        latest,
        updates,
        ..
      } => (worker, latest, updates),
      Self::Closed => return Err(WorkerStopped),
    };

    match revision.cmp(latest) {
      Ordering::Less | Ordering::Equal => return Ok(()),
      Ordering::Greater => *latest = revision,
    }

    let Ok(()) = updates.replace(Capture { revision, value });
    worker.schedule()
  }

  fn request(&self, result: mpsc::SyncSender<Outcome>) -> Result<(), WorkerStopped> {
    match self {
      Self::Running {
        worker,
        latest,
        requests,
        ..
      } => {
        let Ok(()) = requests.replace(Waiter {
          revision: *latest,
          result,
        });
        worker.schedule()
      }
      Self::Closed => Err(WorkerStopped),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The window owns and joins the writer. Callback handles can only borrow its serialized queue during a turn."
  )
)]
pub struct Background<T> {
  queue: Arc<Mutex<Queue<T>>>,
}

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "A page or checkpoint listener may outlive the window, so its submission address must not keep the worker alive."
  )
)]
pub struct Submission<T>(Weak<Mutex<Queue<T>>>);

impl<T: Send + 'static> Submission<T> {
  pub fn offer(&self, revision: u64, value: Option<T>) -> Result<(), WorkerStopped> {
    let queue = self.0.upgrade().ok_or(WorkerStopped)?;
    Background { queue }.offer(revision, value)
  }
}

impl<T> Background<T> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "The window creates the queue and issues non-owning submission addresses to its callbacks."
    )
  )]
  fn new(queue: Queue<T>) -> Result<Self, Never> {
    Ok(Self {
      queue: Arc::new(Mutex::new(queue)),
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "A weak submission address cannot create a cycle between the writer and its queue."
    )
  )]
  pub fn submission(&self) -> Result<Submission<T>, Never> {
    Ok(Submission(Arc::downgrade(&self.queue)))
  }
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "only submission and progress updates hold these guards. Disk I/O, replies and joins run after release"
  )
)]
fn locked<T>(slot: &Mutex<T>) -> Result<MutexGuard<'_, T>, Never> {
  Ok(console_core_synchronization::nonpoison::unpoison(
    slot.lock(),
  ))
}

impl<T: Send + 'static> Background<T> {
  pub fn start(
    application: &'static str,
    mut sessions: impl Sessions + Send + 'static,
    workers: &mut impl Workers<StartError = io::Error>,
    project: impl Fn(&T) -> io::Result<(Arguments, Policy)> + Send + 'static,
  ) -> io::Result<Self> {
    let Ok(mut positions) = Launch::new(application);
    Self::with_sink(workers, move |view| {
      let result = match project(view) {
        Ok((arguments, policy)) => positions
          .prepare(arguments)
          .run(&mut sessions)
          .map(|()| policy),
        Err(fault) => Err(fault),
      };

      Ok(match result {
        Ok(Policy::Ephemeral) => Outcome::Ephemeral,
        Ok(Policy::Reopen | Policy::Draft | Policy::Reconcile) => Outcome::Current,
        Err(fault) => {
          console_core_logging::warn!("{application}: saving window position: {fault}");
          Outcome::AtRisk
        }
      })
    })
  }

  fn with_sink(
    workers: &mut impl Workers<StartError = io::Error>,
    mut send: impl FnMut(&T) -> Result<Outcome, Never> + Send + 'static,
  ) -> io::Result<Self> {
    let Ok((updates, incoming)) = LatestSender::pair();
    let Ok((requests, checks)) = LatestSender::pair();
    let mut publisher = Publisher {
      incoming,
      checks,
      published: Published::Empty,
    };
    let worker = Latest::start("Window position".to_owned(), move || {
      publisher.turn(&mut send)
    })
    .run(workers)?;
    let Ok(owner) = Self::new(Queue::Running {
      worker,
      latest: 0,
      updates,
      requests,
    });
    Ok(owner)
  }

  pub fn listen(&self) -> io::Result<Listener> {
    let Ok(address) = self.submission();
    Listener::start(move |request| {
      let outcome = match address.0.upgrade() {
        Some(queue) => {
          let Ok(value) = Self { queue }.prepare(request.deadline, &SystemMonotonicClock);
          value
        }
        None => Outcome::AtRisk,
      };

      match request.reply(outcome) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("replying to a checkpoint request: {fault}"),
      }
    })
  }

  pub fn offer(&self, revision: u64, value: Option<T>) -> Result<(), WorkerStopped> {
    let Ok(mut queue) = locked(&self.queue);
    queue.offer(revision, value)
  }

  #[doc = "A single lifecycle listener confirms the latest offer. A new request replaces an expired waiter."]
  pub fn prepare(
    &self,
    deadline: Instant,
    clock: &dyn MonotonicClock<Instant = Instant>,
  ) -> Result<Outcome, Never> {
    let Ok(now) = clock.now();

    match now.cmp(&deadline) {
      Ordering::Equal | Ordering::Greater => return Ok(Outcome::AtRisk),
      Ordering::Less => {}
    }

    let (result, receipt) = mpsc::sync_channel(1);
    let submitted = {
      let Ok(queue) = locked(&self.queue);
      queue.request(result)
    };

    match submitted {
      Ok(()) => confirmation(receipt, deadline, clock),
      Err(WorkerStopped) => Ok(Outcome::AtRisk),
    }
  }

  pub fn drain(&self, workers: &mut impl Workers) -> Result<(), Never> {
    let active = {
      let Ok(mut queue) = locked(&self.queue);
      std::mem::replace(&mut *queue, Queue::Closed)
    };
    let worker = match active {
      Queue::Running { worker, .. } => worker,
      Queue::Closed => return Ok(()),
    };

    match worker.drain().run(workers) {
      Ok(()) => {}
      Err(console_concurrency::Failed) => {
        console_core_logging::warn!("the session writer failed")
      }
    }

    Ok(())
  }

  pub fn close(&self) -> Result<(), Never> {
    self.drain(&mut HostWorkers::default())
  }
}

fn confirmation(
  receipt: mpsc::Receiver<Outcome>,
  deadline: Instant,
  clock: &dyn MonotonicClock<Instant = Instant>,
) -> Result<Outcome, Never> {
  let Ok(before_wait) = clock.now();
  let remaining = deadline.time_since_or_zero(before_wait);
  let outcome = receipt.recv_timeout(remaining);
  let Ok(finished) = clock.now();
  Ok(match (finished.cmp(&deadline), outcome) {
    (Ordering::Less, Ok(confirmed)) => confirmed,
    (Ordering::Equal | Ordering::Greater, Ok(_)) => Outcome::AtRisk,
    (_, Err(_expired)) => Outcome::AtRisk,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hold_first(
    view: &str,
    ready: &mpsc::Receiver<()>,
    deadline: console_core_time::Duration,
  ) -> Result<Outcome, Never> {
    match view {
      "first" => Ok(
        ready
          .recv_timeout(deadline)
          .map_or(Outcome::AtRisk, |()| Outcome::Current),
      ),
      _ => Ok(Outcome::Current),
    }
  }

  #[test]
  fn closing_drains_the_newest_view_and_refuses_a_late_callback()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_core_time::Duration;
    use std::sync::mpsc::sync_channel;

    let deadline = Duration::from_secs(2);
    let (observed, received) = sync_channel(3);
    let (allow, ready) = sync_channel(1);
    let writer = Background::with_sink(&mut HostWorkers::default(), move |view: &String| {
      let _test_ended = observed.try_send(view.to_owned());

      hold_first(view, &ready, deadline)
    })?;
    writer
      .offer(1, Some("first".to_owned()))
      .map_err(|_| "worker stopped")?;
    let initial = received.recv_timeout(deadline)?;
    assert_eq!(initial, "first");

    replace_pending(&writer, allow)?;
    let Ok(address) = writer.submission();
    let Ok(()) = writer.close();
    let final_view = received.recv_timeout(deadline)?;
    assert_eq!(final_view, "navigation");
    assert!(matches!(
      received.try_recv(),
      Err(mpsc::TryRecvError::Disconnected)
    ));
    assert_eq!(
      address.offer(5, Some("late".to_owned())),
      Err(WorkerStopped)
    );
    assert_eq!(
      writer.offer(5, Some("closed".to_owned())),
      Err(WorkerStopped)
    );
    Ok(())
  }

  fn replace_pending(
    writer: &Background<String>,
    allow: mpsc::SyncSender<()>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    for (revision, view) in [(2, "scroll"), (4, "navigation"), (3, "stale")] {
      writer
        .offer(revision, Some(view.to_owned()))
        .map_err(|_| "worker stopped")?;
    }

    allow.try_send(())?;
    Ok(())
  }

  fn first() -> Result<Published<String>, Never> {
    Ok(Published::Fresh(
      Capture {
        revision: 3,
        value: Some(String::from("page")),
      },
      Outcome::Current,
    ))
  }

  fn check(
    state: Published<String>,
    revision: u64,
  ) -> Result<(Published<String>, Outcome), mpsc::TryRecvError> {
    let (result, receipt) = mpsc::sync_channel(1);
    let Ok(updated) = state.confirm(Waiter { revision, result }, &mut |_| Ok(Outcome::Current));
    let outcome = receipt.try_recv()?;
    Ok((updated, outcome))
  }

  #[test]
  fn a_scroll_completion_cannot_cover_a_newer_navigation() -> Result<(), mpsc::TryRecvError> {
    let Ok(saved) = first();
    let (_, before_first) = check(Published::Empty, 1)?;
    assert_eq!(before_first, Outcome::AtRisk);
    let (pending, later) = check(saved, 4)?;
    assert_eq!(later, Outcome::AtRisk);
    let (ready, earlier) = check(pending, 2)?;
    assert_eq!(earlier, Outcome::Current);
    let (verified, current) = check(ready, 3)?;
    assert_eq!(current, Outcome::Committed(3));
    let (_, missing) = check(verified, 4)?;
    assert_eq!(missing, Outcome::AtRisk);
    Ok(())
  }

  #[test]
  fn expired_prepare_releases_the_waiter_without_cancelling_the_writer()
  -> Result<(), mpsc::TryRecvError> {
    let Ok(saved) = first();
    let (result, receipt) = mpsc::sync_channel(1);
    drop(receipt);
    let Ok(unclaimed) = saved.confirm(
      Waiter {
        revision: 3,
        result,
      },
      &mut |_| Ok(Outcome::AtRisk),
    );
    let (confirmed, latest) = check(unclaimed, 3)?;
    assert_eq!(latest, Outcome::Committed(3));
    let (_, checked) = check(confirmed, 3)?;
    assert_eq!(checked, Outcome::Current);
    Ok(())
  }

  #[test]
  fn failure_stays_visible_until_a_later_revision_is_confirmed() -> Result<(), mpsc::TryRecvError>
  {
    let failed = Published::Fresh(
      Capture {
        revision: 1,
        value: Some(String::from("page")),
      },
      Outcome::AtRisk,
    );
    let (retry, outcome) = check(failed, 1)?;
    assert_eq!(outcome, Outcome::AtRisk);
    let (_, confirmed) = check(retry, 1)?;
    assert_eq!(confirmed, Outcome::Current);
    Ok(())
  }
}
