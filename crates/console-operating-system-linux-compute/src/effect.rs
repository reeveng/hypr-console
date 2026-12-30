//! Async access to compute. The service's owner thread serializes jobs and owns its Vulkan session.

use std::cmp;
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar};
use std::thread;

use console_core_effect::async_effect::{Deferred, deferred};
use console_core_effect::{AsyncLayer, Effect};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_synchronization::nonpoison::{Mutex, wait_while};

use super::{
  Backend, Map, MapKernel, MapProgram, MapStage, Reduction, Router, RoutingPolicy, Target,
  Vulkan, Workload,
};

const MAX_PENDING: u32 = 64;

#[derive(Debug)]
pub enum ComputeError {
  Dispatch(io::Error),
  QueueFull,
  Closed,
}

impl fmt::Display for ComputeError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Dispatch(fault) => fault.fmt(to),
      Self::QueueFull => to.write_str("the compute queue is full"),
      Self::Closed => to.write_str("the compute service closed"),
    }
  }
}

impl std::error::Error for ComputeError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Dispatch(fault) => Some(fault),
      Self::QueueFull | Self::Closed => None,
    }
  }
}

impl From<io::Error> for ComputeError {
  fn from(fault: io::Error) -> Self {
    Self::Dispatch(fault)
  }
}

#[derive(Clone, Copy)]
pub enum VulkanMode {
  Require,
  Prefer,
  Automatic(RoutingPolicy),
}

pub enum WorkerPlacement {
  SerialCpu,
  Cpu,
  Vulkan { worker: PathBuf, mode: VulkanMode },
}

type Script = dyn FnMut(Workload, Backend) -> io::Result<()> + Send;

enum Placement<'device> {
  Fixed(Target<'device>),
  Prefer(&'device Vulkan),
  Routed(Router<'device>),
  Scripted(Box<Script>),
}

impl Placement<'_> {
  fn run<T>(
    &mut self,
    workload: Workload,
    ticket: &Ticket,
    work: &impl Fn(Target<'_>) -> io::Result<T>,
  ) -> io::Result<T> {
    let execute = |target: Target<'_>| {
      ticket.check()?;
      work(target)
    };

    match self {
      Self::Fixed(target) => execute(*target),
      Self::Prefer(device) => prefer(device, |gpu, backend| match backend {
        Backend::Vulkan => execute(Target::RequireVulkan(gpu)),
        Backend::Cpu | Backend::SerialCpu => execute(Target::Cpu),
      }),
      Self::Routed(router) => router.run(workload, execute).map(|routed| routed.value),
      Self::Scripted(script) => prefer(script, |scripted, backend| {
        ticket.check()?;
        scripted(workload, backend)?;
        work(Target::Cpu)
      }),
    }
  }
}

fn prefer<S, T>(
  state: &mut S,
  execute: impl Fn(&mut S, Backend) -> io::Result<T>,
) -> io::Result<T> {
  match execute(state, Backend::Vulkan) {
    Ok(value) => Ok(value),
    Err(fault) => match (
      fault.kind().cmp(&io::ErrorKind::InvalidInput),
      fault.kind().cmp(&io::ErrorKind::Interrupted),
    ) {
      (cmp::Ordering::Equal, _) | (_, cmp::Ordering::Equal) => Err(fault),
      _ => {
        console_core_logging::debug!("using CPU compute: {fault}");
        execute(state, Backend::Cpu)
      }
    },
  }
}

#[derive(Default)]
struct Ticket(AtomicBool);

impl Ticket {
  fn check(&self) -> io::Result<()> {
    self
      .0
      .load(Ordering::SeqCst)
      .then_some(io::ErrorKind::Interrupted)
      .map_or(Ok(()), |kind| Err(io::Error::from(kind)))
  }
}

type Dispatch = dyn FnOnce(&mut Placement<'_>, &Ticket) + Send;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the owner and submitter share a cancellation token for exactly one job"
  )
)]
struct Task {
  ticket: Arc<Ticket>,
  execute: Box<Dispatch>,
}

enum State {
  Open(VecDeque<Task>),
  Closed,
}

struct Mailbox {
  closed: AtomicBool,
  jobs: Mutex<State>,
  ready: Condvar,
}

impl Mailbox {
  #[doc = "Cancellation can mark a ticket while the queue is locked. Reclaim that slot before reporting a full queue and drop its captured job after unlocking."]
  fn submit(&self, job: Task) -> Result<(), ComputeError> {
    let mut retired = None;
    let mut state = self.jobs.lock();

    match &mut *state {
      State::Open(jobs) => {
        let Ok(pending) = fitted::<_, u32>(jobs.len());

        match pending.cmp(&MAX_PENDING) {
          cmp::Ordering::Less => {}
          cmp::Ordering::Equal | cmp::Ordering::Greater => {
            Self::submit_for_open(&mut retired, jobs)?;
          }
        }

        jobs.push_back(job);
        self.ready.notify_one();
        drop(state);
        drop(retired);

        Ok(())
      }
      State::Closed => Err(ComputeError::Closed),
    }
  }

  fn submit_for_open(
    retired: &mut Option<Task>,
    jobs: &mut VecDeque<Task>,
  ) -> Result<(), ComputeError> {
    match jobs
      .iter()
      .position(|waiting| waiting.ticket.0.load(Ordering::SeqCst))
    {
      Some(at) => *retired = jobs.remove(at),
      None => return Err(ComputeError::QueueFull),
    }

    Ok(())
  }

  fn take(&self) -> Result<Option<Task>, Never> {
    let mut state = wait_while(&self.ready, self.jobs.lock(), |state| match state {
      State::Open(jobs) => jobs.is_empty(),
      State::Closed => false,
    });

    Ok(match &mut *state {
      State::Open(jobs) => jobs.pop_front(),
      State::Closed => None,
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "abandon identifies the same ticket held by the queued or active job"
    )
  )]
  fn abandon(&self, ticket: &Arc<Ticket>) -> Result<(), Never> {
    ticket.0.store(true, Ordering::SeqCst);
    let removed = {
      let mut state = match self.jobs.try_lock() {
        Some(guard) => guard,
        None => return Ok(()),
      };

      match &mut *state {
        State::Open(jobs) => match jobs.iter().position(|job| Arc::ptr_eq(&job.ticket, ticket)) {
          Some(at) => jobs.remove(at),
          None => None,
        },
        State::Closed => None,
      }
    };
    drop(removed);

    Ok(())
  }

  fn close(&self) -> Result<(), Never> {
    match Shutdown::from(self.closed.load(Ordering::SeqCst)) {
      Shutdown::Finished => return Ok(()),
      Shutdown::Required => {}
    }

    let queued = core::mem::replace(&mut *self.jobs.lock(), State::Closed);
    self.ready.notify_one();
    self.closed.store(true, Ordering::SeqCst);
    drop(queued);

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the submitter can cancel the owning worker's queued or active job on drop"
  )
)]
struct Request<'a> {
  mailbox: &'a Mailbox,
  ticket: Option<Arc<Ticket>>,
}

impl Drop for Request<'_> {
  fn drop(&mut self) {
    match self.ticket.take() {
      Some(ticket) => {
        let Ok(()) = self.mailbox.abandon(&ticket);
      }
      None => {}
    }
  }
}

#[doc = "Either endpoint can exit first. On unexpected termination, release pending replies and wake the other side, including on panic."]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the service and worker each own one end of the compute mailbox"
  )
)]
struct Owner {
  mailbox: Arc<Mailbox>,
}

enum Shutdown {
  Required,
  Finished,
}

impl From<bool> for Shutdown {
  fn from(closed: bool) -> Self {
    match closed {
      true => Self::Finished,
      false => Self::Required,
    }
  }
}

impl Drop for Owner {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      |owner: &mut Self| owner.mailbox.close(),
      self,
      "unexpected exit of either endpoint must close the queue before abandoning outstanding replies or the sleeping worker",
    );
  }
}

#[doc = "Service required by async compute effects. Install one layer for the lifetime of the consumers."]
pub struct Compute {
  owner: Owner,
  stopped: Mutex<Option<Deferred<()>>>,
}

impl Compute {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this builds a lazy compute recipe. Dispatch and resource failures surface when the recipe runs"
    )
  )]
  pub fn cpu_layer() -> AsyncLayer<Self, ComputeError> {
    Self::worker_layer(WorkerPlacement::Cpu)
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this builds a lazy compute recipe. Dispatch and resource failures surface when the recipe runs"
    )
  )]
  pub fn serial_cpu_layer() -> AsyncLayer<Self, ComputeError> {
    Self::worker_layer(WorkerPlacement::SerialCpu)
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this builds a lazy compute recipe. Dispatch and resource failures surface when the recipe runs"
    )
  )]
  pub fn vulkan_layer(worker: PathBuf, mode: VulkanMode) -> AsyncLayer<Self, ComputeError> {
    Self::worker_layer(WorkerPlacement::Vulkan { worker, mode })
  }

  #[doc = "Acquire a compute owner in the application's own typed error environment."]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the layer's acquisition effect reports worker startup failures when it runs"
    )
  )]
  pub fn worker_layer<E>(placement: WorkerPlacement) -> AsyncLayer<Self, E>
  where
    E: From<ComputeError> + Send + 'static,
  {
    Self::layer(move |mailbox| match &placement {
      WorkerPlacement::SerialCpu => serve(mailbox, Placement::Fixed(Target::SerialCpu)),
      WorkerPlacement::Cpu => serve(mailbox, Placement::Fixed(Target::Cpu)),
      WorkerPlacement::Vulkan { worker, mode } => {
        let Ok(device) = Vulkan::new(worker.clone());
        let target_placement = match mode {
          VulkanMode::Require => Placement::Fixed(Target::RequireVulkan(&device)),
          VulkanMode::Prefer => Placement::Prefer(&device),
          VulkanMode::Automatic(policy) => {
            let Ok(router) = Router::new(Some(&device), *policy);
            Placement::Routed(router)
          }
        };
        serve(mailbox, target_placement)
      }
    })
  }

  #[doc = "Scripts backend attempts on the same owner as a live service."]
  #[doc = "Each successful attempt uses the CPU kernel for its result."]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this builds a lazy compute recipe. Dispatch and resource failures surface when the recipe runs"
    )
  )]
  pub fn scripted_layer<S>(
    make: impl Fn() -> S + Send + Sync + 'static,
  ) -> AsyncLayer<Self, ComputeError>
  where
    S: FnMut(Workload, Backend) -> io::Result<()> + Send + 'static,
  {
    Self::layer(move |mailbox| serve(mailbox, Placement::Scripted(Box::new(make()))))
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "a reusable layer retains the immutable factory while the acquired owner launches"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this builds a lazy compute recipe. Dispatch and resource failures surface when the recipe runs"
    )
  )]
  fn layer<E>(
    drive: impl Fn(&Mailbox) -> Result<(), Never> + Send + Sync + 'static,
  ) -> AsyncLayer<Self, E>
  where
    E: From<ComputeError> + Send + 'static,
  {
    let run_owner = Arc::new(drive);
    let open = Effect::from_async(move |_| {
      let run = Arc::clone(&run_owner);
      async move { Self::start(run).map_err(|error| E::from(ComputeError::from(error))) }
    });
    AsyncLayer::scoped(open, |service| async move {
      service.close().await.map_err(E::from)
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the owner thread and scoped service hold the two sides of the compute mailbox"
    )
  )]
  fn start(
    drive: Arc<impl Fn(&Mailbox) -> Result<(), Never> + Send + Sync + 'static>,
  ) -> io::Result<Self> {
    let mailbox = Arc::new(Mailbox {
      closed: AtomicBool::new(false),
      jobs: Mutex::new(State::Open(VecDeque::new())),
      ready: Condvar::new(),
    });
    let receiving = Arc::clone(&mailbox);
    let Ok((done, stopped)) = deferred();
    let builder = thread::Builder::new().name(String::from("console-compute"));
    let thread = console_program_lifetime::threads::spawn(builder, move || {
      let owner = Owner { mailbox: receiving };
      let Ok(()) = drive(&owner.mailbox);
      let Ok(()) = owner.mailbox.close();
      let Ok(()) = done.send(());
    });
    let worker = console_program_lifetime::threads::LocalThreads::run(thread)?;
    let Ok(()) = console_program_lifetime::threads::let_go(worker);

    Ok(Self {
      owner: Owner { mailbox },
      stopped: Mutex::new(Some(stopped)),
    })
  }

  async fn close(&self) -> Result<(), ComputeError> {
    let Ok(()) = self.owner.mailbox.close();
    let stopped = self.stopped.lock().take();

    match stopped {
      Some(ended) => ended.await.ok_or(ComputeError::Closed),
      None => Ok(()),
    }
  }

  #[doc = "Submit reusable, owned work through the selected service. The closure runs on the compute owner."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the immutable recipe can submit work repeatedly and the owner holds the pending work until dispatch"
    )
  )]
  pub fn execute<T>(
    workload: Workload,
    work: impl Fn(Target<'_>) -> io::Result<T> + Send + Sync + 'static,
  ) -> Effect<T, ComputeError, Self>
  where
    T: Send + 'static,
  {
    Self::execute_with(workload, work, Arc::clone, core::convert::identity)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the request retains the projected compute service and the reusable operation until dispatch finishes"
    )
  )]
  pub(super) fn execute_with<T, E, R>(
    workload: Workload,
    work: impl Fn(Target<'_>) -> io::Result<T> + Send + Sync + 'static,
    compute: fn(&Arc<R>) -> Arc<Self>,
    failure: fn(ComputeError) -> E,
  ) -> Effect<T, E, R>
  where
    T: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let operation = Arc::new(work);
    Effect::from_async(move |services: Arc<R>| {
      let service = compute(&services);
      let requested = Arc::clone(&operation);
      async move { service.request(workload, requested).await.map_err(failure) }
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the caller and compute worker share a cancellation token for this request only"
    )
  )]
  async fn request<T>(
    &self,
    workload: Workload,
    work: Arc<impl Fn(Target<'_>) -> io::Result<T> + Send + Sync + 'static>,
  ) -> Result<T, ComputeError>
  where
    T: Send + 'static,
  {
    let Ok((send, reply)) = deferred();
    let ticket = Arc::new(Ticket::default());
    let job = Task {
      ticket: Arc::clone(&ticket),
      execute: Box::new(move |backend, current_ticket| {
        let result = backend
          .run(workload, current_ticket, &*work)
          .map_err(ComputeError::from);
        let answer = match current_ticket.check() {
          Ok(()) => result,
          Err(interrupted) => Err(ComputeError::from(interrupted)),
        };
        let Ok(()) = send.send(answer);
      }),
    };
    self.owner.mailbox.submit(job)?;
    let mut request = Request {
      mailbox: &self.owner.mailbox,
      ticket: Some(ticket),
    };
    let answer = reply.await;
    drop(request.ticket.take());

    answer.ok_or(ComputeError::Closed)?
  }
}

fn serve(mailbox: &Mailbox, mut placement: Placement<'_>) -> Result<(), Never> {
  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the owning worker ends when the scoped compute service closes its mailbox"
    )
  )]
  let pending = core::iter::from_fn(|| {
    let Ok(job) = mailbox.take();

    job
  });

  for job in pending {
    match job.ticket.check() {
      Ok(()) => (job.execute)(&mut placement, &job.ticket),
      Err(_cancelled) => drop(job),
    }
  }

  Ok(())
}

#[doc = "A portable map program with an owned shader path."]
pub struct Program {
  pub kernel: &'static MapKernel,
  pub spirv: Option<PathBuf>,
}

impl Program {
  fn borrowed(&self) -> Result<MapProgram<'_>, Never> {
    Ok(MapProgram {
      kernel: self.kernel,
      spirv: self.spirv.as_deref(),
    })
  }
}

pub struct MapWork {
  pub workload: Workload,
  pub program: Program,
  pub input: Vec<u32>,
  pub dimensions: [u32; 3],
  pub parameters: [u32; 2],
}

impl MapWork {
  fn borrowed(&self) -> Result<Map<'_>, Never> {
    let Ok(program) = self.program.borrowed();

    Ok(Map {
      program,
      input: &self.input,
      dimensions: self.dimensions,
      parameters: self.parameters,
    })
  }
}

pub struct Stage {
  pub program: Program,
  pub parameters: [u32; 2],
}

pub fn map(work: MapWork) -> Effect<Vec<u32>, ComputeError, Compute> {
  map_pipeline(work, Vec::new())
}

#[doc = "Dispatch all stages in a single batch with a single final readback."]
pub fn map_pipeline(
  work: MapWork,
  stages: Vec<Stage>,
) -> Effect<Vec<u32>, ComputeError, Compute> {
  Compute::execute(work.workload, move |target| {
    let pipeline: Vec<_> = stages
      .iter()
      .map(|stage| {
        let Ok(program) = stage.program.borrowed();

        MapStage {
          program,
          parameters: stage.parameters,
        }
      })
      .collect();
    let Ok(mapped) = work.borrowed();

    super::map_pipeline(target, mapped, &pipeline)
  })
}

pub fn map_reduce(
  work: MapWork,
  pairs: Program,
  empty: u32,
) -> Effect<u32, ComputeError, Compute> {
  Compute::execute(work.workload, move |target| {
    let Ok(mapped) = work.borrowed();
    let Ok(reducing) = pairs.borrowed();

    super::map_reduce(
      target,
      mapped,
      Reduction {
        pairs: reducing,
        empty,
      },
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the test needs the same cancellation ticket in the queue and the dropping request"
    )
  )]
  fn cancellation_while_the_queue_is_locked_still_frees_capacity() -> Result<(), ComputeError> {
    let mailbox = Mailbox {
      closed: AtomicBool::new(false),
      jobs: Mutex::new(State::Open(VecDeque::new())),
      ready: Condvar::new(),
    };
    let job = || Task {
      ticket: Arc::new(Ticket::default()),
      execute: Box::new(|_, _| {}),
    };
    let first = job();
    let request = Request {
      mailbox: &mailbox,
      ticket: Some(Arc::clone(&first.ticket)),
    };
    mailbox.submit(first)?;

    for _ in 1..MAX_PENDING {
      mailbox.submit(job())?;
    }

    assert!(matches!(
      mailbox.submit(job()),
      Err(ComputeError::QueueFull)
    ));
    let held = mailbox.jobs.lock();
    drop(request);
    drop(held);
    mailbox.submit(job())?;
    assert!(matches!(
      mailbox.submit(job()),
      Err(ComputeError::QueueFull)
    ));

    Ok(())
  }
}
