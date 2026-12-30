//! Two-core Q35 only. Reserve the SIPI page, kernel stack and private task
//! mappings before the heap takes ownership. Never recycle them on a late start.
use crate::{
  acpi, exceptions, timer,
  userspace::{
    BootstrapProcessor, IdentityMappedFrames, Reserved,
    scheduled::{Error, terminal::Worker},
  },
};
use console_core_computer_concepts::Membership;
use console_core_iteration::{Step, iterate};
use console_core_state_machine::{Never, SingleEffectMachine, portable::Effect};
use console_kernel::{interrupts::Address, locking::SpinLock, memory::Frames};
use core::arch::x86_64::__cpuid;
mod policy;
mod startup;
use policy::{Event, State, Work};

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "The two CPU entry points share only the dispatch state. A transition returns work after releasing the lock."
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "A late startup interrupt can outlive boot. The two processors require one permanent locked handoff slot."
  )
)]
static CPU: SpinLock<State> = match SpinLock::new(State::Offline) {
  Ok(lock) => lock,
};

fn transition(event: Event) -> Result<(State, Option<Work>), Never> {
  let Ok(mut state) = CPU.lock();
  let Ok(effect) = state.observe(event);
  Ok((*state, effect))
}

pub(super) struct Processor {
  page: u64,
  top: u64,
  memory: &'static mut Reserved,
}

fn secondary(root: Option<acpi::Root>) -> Result<Membership, Error> {
  let cpu = __cpuid(1);
  let table = match (cpu.ecx & 0x8000_0000, cpu.ebx.wrapping_shr(16), root) {
    (0x8000_0000, 2, Some(table)) => table,
    _ => return Ok(Membership::Excluded),
  };
  let power = acpi::q35_power_button(table).map_err(|_| Error::ProcessorControls)?;
  Ok(Membership::from(power.is_some()))
}

fn startup_page(frames: &mut Frames<'_>) -> Result<u64, Error> {
  let page = frames.take(1).map_err(|_| Error::Accounting)?;

  match page {
    0x1000..=0x9f000 => Ok(page),
    _ => Err(Error::ProcessorControls),
  }
}

pub(super) fn reserve(
  frames: &mut Frames<'_>,
  root: Option<acpi::Root>,
) -> Result<Option<Processor>, Error> {
  let supported = secondary(root)?;

  match supported {
    Membership::Excluded => Ok(None),
    Membership::Included => reserve_processor(frames).map(Some),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Only boot can lend the remaining identity-mapped frame cursor before heap handoff."
  )
)]
fn reserve_processor(frames: &mut Frames<'_>) -> Result<Processor, Error> {
  let page = startup_page(frames)?;
  let stack = frames.take(64).map_err(|_| Error::Accounting)?;
  let top = stack.checked_add(262_144).ok_or(Error::Accounting)?;
  // SAFETY: the boot cursor owns conventional identity-mapped RAM until heap handoff.
  // SAFETY REVIEW: owner=boot CPU | bounds=disjoint frames remaining after stack and startup page | lifetime=reservation retained across late startup | synchronization=exclusive borrow before heap takeover
  let Ok(mut identity) = unsafe { IdentityMappedFrames::borrow(frames) };
  let memory = Reserved::take()
    .run(&mut identity)
    .map_err(|_| Error::Accounting)?;
  Ok(Processor { page, top, memory })
}

impl Processor {
  fn await_start() -> Result<(), Never> {
    for _ in 0..2_000_000 {
      let Ok((state, _)) = transition(Event::Demand(None));

      match state {
        State::Offline => core::hint::spin_loop(),
        State::Local
        | State::Parked
        | State::Runnable
        | State::Reporting
        | State::Draining
        | State::Failed => break,
      }
    }

    Ok(())
  }

  pub(super) fn start(self) -> Result<(), Never> {
    match startup::launch(self) {
      Ok(()) => {
        let Ok(()) = Self::await_start();
      }
      Err(_startup_failed) => {}
    }

    let Ok((state, _)) = transition(Event::StartupExpired);

    match state {
      State::Parked => {
        crate::input::detail(format_args!("UI on CPU 0, background worker on CPU 1"))
      }
      State::Offline
      | State::Local
      | State::Failed
      | State::Runnable
      | State::Reporting
      | State::Draining => crate::input::detail(format_args!("Background processor unavailable")),
    }
  }
}

#[doc = "Only CPU 0 writes the diagnostic port, including the worker notice."]
fn report() -> Result<(), Never> {
  crate::input::detail(format_args!(
    "Worker preempted and resumed while Editor waited"
  ))
}

fn demand(pending: Option<()>) -> Result<State, Never> {
  let Ok((state, work)) = transition(Event::Demand(pending));

  match work {
    Some(Work::Report) => {
      let Ok(()) = report();
    }
    Some(Work::Park | Work::Slice | Work::Stop) | None => {}
  }

  Ok(state)
}

pub(super) fn dispatch(
  local: &mut Worker,
  pending: Option<()>,
  memory: &mut Reserved,
  stack: Address,
) -> Result<(), Error> {
  let Ok(state) = demand(pending);

  match state {
    State::Offline | State::Local => {
      let progress = local.turn(pending, memory, stack)?;

      let Ok(_reported) = progress.map(|()| report()).transpose();

      Ok(())
    }
    State::Failed => Err(Error::ProcessorControls),
    State::Parked | State::Runnable | State::Reporting | State::Draining => local.stop(),
  }
}

pub(super) fn stop(local: &mut Worker) -> Result<(), Error> {
  local.stop()?;

  for _ in 0..2_000_000 {
    let Ok(state) = demand(None);

    match state {
      State::Offline | State::Local | State::Parked => return Ok(()),
      State::Failed => return Err(Error::ProcessorControls),
      State::Runnable | State::Reporting | State::Draining => core::hint::spin_loop(),
    }
  }

  Err(Error::DispatchLimit)
}

extern "sysv64" fn enter(memory: &'static mut Reserved) -> ! {
  let _result = serve(memory);
  let Ok(_) = transition(Event::Fault);
  crate::boot::halt()
}

fn serve(memory: &mut Reserved) -> Result<(), Error> {
  let stack = memory.trap_stack().map_err(|_| Error::ProcessorControls)?;
  BootstrapProcessor::run(exceptions::install(stack)).map_err(|_| Error::ProcessorControls)?;
  BootstrapProcessor::run(memory.prepare())?;
  let Ok(()) = timer::enable_secondary();
  let Ok((online, _)) = transition(Event::Online);

  match online {
    State::Parked => run_worker(memory, stack),
    State::Offline
    | State::Local
    | State::Failed
    | State::Runnable
    | State::Reporting
    | State::Draining => Ok(()),
  }
}

fn run_worker(memory: &mut Reserved, stack: Address) -> Result<(), Error> {
  let mut worker = Worker::Idle;
  iterate((&mut worker, memory), |(local, pages)| {
    Ok(match dispatch_secondary(local, pages, stack) {
      Ok(()) => Step::Again((local, pages)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })
  .map_err(|_| Error::DispatchLimit)
  .flatten()
}

fn dispatch_secondary(
  worker: &mut Worker,
  memory: &mut Reserved,
  stack: Address,
) -> Result<(), Error> {
  let Ok((_, effect)) = transition(Event::Dispatch);

  match effect {
    Some(Work::Slice) => {
      let progress = worker.turn(Some(()), memory, stack)?;
      let Ok(_observed) = progress.map(|()| transition(Event::Progress)).transpose();
      Ok(())
    }
    Some(Work::Stop) => reap(worker),
    Some(Work::Park) => park(),
    Some(Work::Report) | None => Err(Error::ProcessorControls),
  }
}

fn reap(worker: &mut Worker) -> Result<(), Error> {
  worker.stop()?;
  let Ok(_) = transition(Event::Reaped);
  Ok(())
}

fn park() -> Result<(), Error> {
  let timer =
    timer::LocalInterruptTimer::run(timer::SchedulingTimer::start()).map_err(Error::Timer)?;
  let Ok(()) = timer.park();
  Ok(())
}

pub(super) fn remote(pending: Option<()>) -> Result<Option<()>, Never> {
  let Ok(state) = demand(pending);
  Ok(match state {
    State::Offline | State::Local | State::Failed => None,
    State::Parked | State::Runnable | State::Reporting | State::Draining => Some(()),
  })
}
