//! VirtIO block experiments for QEMU's transitional PCI transport.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
mod interrupts;
mod measure;
#[cfg(feature = "virtio-block-recovery")]
pub(super) mod recovery;

use console_core_computer_concepts::Equality;
use core::fmt;
use core::sync::atomic::{Ordering, fence};

use console_core_effect::{Cause, Exit, acquire_release};
use console_core_state_machine::portable::Effect;
use console_core_state_machine::{Never, SingleEffectMachine};
use console_kernel::paravirtual_devices::block::split_queue::{
  AVAILABLE, AVAILABLE_INDEX, AVAILABLE_READS, DMA_BYTES, DescriptorHead, DmaBase, PAGE_BYTES,
  QUEUE_SIZE, SectorData, SlotLayout, USED_INDEX, UsedReads,
};
use console_kernel::paravirtual_devices::block::{
  Batch, BlockError, Read, Request, Sectors, Slot, State,
};

use crate::amd_vi;
use crate::pci::{self, Function, LocalConfiguration, Master, Scope};
use crate::timer;
use crate::userspace;

use self::interrupts::{Interrupt, Route, Wake, timestamp};
use crate::virtio::{Dma, LocalDeviceAccess, Ports, Register};

const READ_ONLY: u32 = 1 << 5;
const ACKNOWLEDGE_AND_DRIVER: u32 = 3;
const DRIVER_READY: u32 = 7;
const NO_INTERRUPTS: u16 = 1;
const LAST_PORT: u16 = 23;
const RESET_POLLS: u32 = 100_000;
const READ_POLLS: u32 = 5_000_000;
const DEADLINE_TICKS: u64 = 512;
pub(super) const INTERRUPT_NUMBER: u64 =
  u64::from_le_bytes([interrupts::NUMBER, 0, 0, 0, 0, 0, 0, 0]);

#[must_use = "run with the block device that raised the interrupt"]
pub(super) fn interrupt<Storage: BlockStorage>() -> impl Effect<(), Never, Storage> {
  Storage::interrupt
}

#[derive(Debug)]
pub(super) enum Error {
  Discovery,
  Ports,
  Reset,
  ReadOnly,
  Queue,
  Interrupt,
  Quiescence,
  AlreadyCompleted,
  ReusedPagesChanged,
  SubmissionBudget,
  Allocation(amd_vi::Error),
  Read(BlockError),
  Userspace(userspace::Error),
  Media(MediaError),
}

#[derive(Debug)]
pub(crate) enum MediaError {
  #[cfg(any(feature = "native-session", feature = "installed-generation"))]
  UnapprovedImage,
  #[cfg(feature = "virtio-block-recovery")]
  Flush,
  #[cfg(feature = "virtio-block-recovery")]
  Record,
  #[cfg(feature = "native-hibernation")]
  Image(console_kernel::hibernation::Invalid),
  Content,
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Discovery => out.write_str("expected one QEMU VirtIO block device"),
      Self::Ports => out.write_str("invalid VirtIO block I/O port range"),
      Self::Reset => out.write_str("VirtIO block reset did not complete"),
      Self::ReadOnly => out.write_str("expected a read-only VirtIO block device"),
      Self::Queue
      | Self::Interrupt
      | Self::Quiescence
      | Self::AlreadyCompleted
      | Self::ReusedPagesChanged
      | Self::SubmissionBudget
      | Self::Allocation(..)
      | Self::Read(BlockError::Completion)
      | Self::Read(BlockError::Device)
      | Self::Read(BlockError::Timeout)
      | Self::Userspace(..)
      | Self::Media(..) => self.write_queue_error(out),
    }
  }
}

impl Error {
  fn write_queue_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Queue => out.write_str("VirtIO block did not provide the preview queue"),
      Self::Interrupt => out.write_str("VirtIO block interrupt was unavailable or missing"),
      Self::Quiescence => out.write_str("VirtIO block did not retire the queue before DMA reuse"),
      Self::AlreadyCompleted => {
        out.write_str("both block requests completed before the outstanding-request probe")
      }
      Self::Discovery
      | Self::Ports
      | Self::Reset
      | Self::ReadOnly
      | Self::ReusedPagesChanged
      | Self::SubmissionBudget
      | Self::Allocation(..)
      | Self::Read(BlockError::Completion)
      | Self::Read(BlockError::Device)
      | Self::Read(BlockError::Timeout)
      | Self::Userspace(..)
      | Self::Media(..) => self.write_retirement_error(out),
    }
  }
}

impl Error {
  fn write_retirement_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::ReusedPagesChanged => {
        out.write_str("the retired queue's former DMA pages changed during reuse")
      }
      Self::SubmissionBudget => out.write_str("VirtIO block submission left a pending effect"),
      Self::Allocation(error) => write!(out, "could not reserve block DMA pages: {error}"),
      Self::Read(BlockError::Completion) => out.write_str("invalid VirtIO block completion"),
      Self::Discovery
      | Self::Ports
      | Self::Reset
      | Self::ReadOnly
      | Self::Queue
      | Self::Interrupt
      | Self::Quiescence
      | Self::AlreadyCompleted
      | Self::Read(BlockError::Device)
      | Self::Read(BlockError::Timeout)
      | Self::Userspace(..)
      | Self::Media(..) => self.write_completion_error(out),
    }
  }
}

impl Error {
  fn write_completion_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Read(BlockError::Device) => {
        out.write_str("VirtIO block device reported a read error")
      }
      Self::Read(BlockError::Timeout) => out.write_str("VirtIO block reads timed out"),
      Self::Userspace(error) => write!(out, "user tasks failed: {error}"),
      Self::Media(fault) => fmt::Display::fmt(fault, out),
      Self::Discovery
      | Self::Ports
      | Self::Reset
      | Self::ReadOnly
      | Self::Queue
      | Self::Interrupt
      | Self::Quiescence
      | Self::AlreadyCompleted
      | Self::ReusedPagesChanged
      | Self::SubmissionBudget
      | Self::Allocation(..)
      | Self::Read(BlockError::Completion) => Err(fmt::Error),
    }
  }
}

impl fmt::Display for MediaError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      #[cfg(any(feature = "native-session", feature = "installed-generation"))]
      Self::UnapprovedImage => out.write_str("unapproved service image"),
      #[cfg(feature = "virtio-block-recovery")]
      Self::Flush => out.write_str("VirtIO block lacks durable flush support"),
      #[cfg(feature = "virtio-block-recovery")]
      Self::Record => {
        out.write_str("the durable document record is corrupt or conflicts with the retry")
      }
      #[cfg(feature = "native-hibernation")]
      Self::Image(reason) => {
        write!(out, "invalid hibernation image ({reason:?})")
      }
      Self::Content => out.write_str("VirtIO block read the wrong sector contents"),
    }
  }
}

struct Device {
  function: Option<Function>,
  ports: Ports,
  dma: Dma,
  route: Option<Route>,
}

struct Pending {
  device: Device,
  state: State,
  submitted: u64,
}

#[derive(Clone, Copy)]
enum Completion {
  Polling,
  Interrupt,
}

#[derive(Clone, Copy)]
enum Media {
  ReadOnly,
  #[cfg(feature = "virtio-block-recovery")]
  Writable,
}

pub(super) trait BlockStorage {
  fn interrupt(&mut self) -> Result<(), Never>;

  fn run_during<Context>(
    &mut self,
    context: &mut Context,
    work: impl FnOnce(&mut Context) -> Result<(), userspace::Error>,
  ) -> Result<(), Cause<Error>>;

  #[cfg(feature = "virtio-block-recovery")]
  fn recover(&mut self) -> Result<recovery::Outcome, Error>;
}

pub(super) struct LocalBlockStorage;

impl LocalBlockStorage {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl BlockStorage for LocalBlockStorage {
  fn interrupt(&mut self) -> Result<(), Never> {
    interrupts::arrived()
  }

  fn run_during<Context>(
    &mut self,
    context: &mut Context,
    work: impl FnOnce(&mut Context) -> Result<(), userspace::Error>,
  ) -> Result<(), Cause<Error>> {
    run_on_device(context, work)
  }

  #[cfg(feature = "virtio-block-recovery")]
  fn recover(&mut self) -> Result<recovery::Outcome, Error> {
    recovery::check_local()
  }
}

pub(super) fn run_during<Context, Storage: BlockStorage>(
  context: &mut Context,
  work: impl FnOnce(&mut Context) -> Result<(), userspace::Error>,
) -> impl Effect<(), Cause<Error>, Storage> {
  move |storage: &mut Storage| storage.run_during(context, work)
}

fn run_on_device<Context>(
  context: &mut Context,
  work: impl FnOnce(&mut Context) -> Result<(), userspace::Error>,
) -> Result<(), Cause<Error>> {
  let base = dma_base().map_err(Cause::Fail)?;
  let function = select_device().map_err(Cause::Fail)?;
  let Ok(mut early) = Wake::arm();
  let mut latched = start(function, base, Completion::Interrupt).map_err(Cause::Fail)?;
  let () = latched.finish_latched(&mut early).map_err(Cause::Fail)?;
  let () = latched.device.close().map_err(Cause::Fail)?;

  service_read(context, work, base, function)
}

fn service_read<Context>(
  context: &mut Context,
  work: impl FnOnce(&mut Context) -> Result<(), userspace::Error>,
  base: u64,
  function: Function,
) -> Result<(), Cause<Error>> {
  let Ok(scope) = acquire_release(
    |_: &mut Context| start(function, base, Completion::Interrupt),
    |mut pending: Pending, _: &Exit<(), Error>| pending.device.close(),
  );
  let outcome = scope.scoped(context, |borrowed, pending| {
    let Ok(mut late) = Wake::arm();
    let result = pending.finish_parked(&mut late, borrowed, |waiting, running| {
      let () = waiting.require_outstanding()?;
      work(running).map_err(Error::Userspace)
    });

    match result {
      Ok(_) => Exit::Success(()),
      Err(error) => Exit::Failure(Cause::Fail(error)),
    }
  });

  verify_read(base, function, outcome)
}

fn verify_read(
  base: u64,
  function: Function,
  outcome: Exit<(), Error>,
) -> Result<(), Cause<Error>> {
  let () = match outcome {
    Exit::Success(()) => (),
    Exit::Failure(cause) => return Err(cause),
  };
  check_dma_retirement(function, base).map_err(Cause::Fail)?;
  let (poll, irq) = measure::compare(function, base).map_err(Cause::Fail)?;
  let _written = core::fmt::Write::write_fmt(
    &mut crate::serial::Serial,
    format_args!(
      "console-kernel: VirtIO two-read latency (TSC cycles): polling median={} p95={}, IRQ median={} p95={}; {} polls, {} halts; cycles outside HLT windows: polling={}, IRQ={}\r\n",
      poll.median,
      poll.p95,
      irq.median,
      irq.p95,
      poll.wait_calls,
      irq.wait_calls,
      poll.outside_wait,
      irq.outside_wait,
    ),
  );
  Ok(())
}

fn dma_base() -> Result<u64, Error> {
  amd_vi::reserve(DMA_BYTES).map_err(Error::Allocation)
}

fn select_device() -> Result<Function, Error> {
  let candidates = LocalConfiguration::run(pci::controllers(Scope::VirtualBlock))
    .map_err(|_too_many| Error::Discovery);
  let found = candidates?;
  let Ok(mut functions) = found.all();

  match (functions.next(), functions.next()) {
    (Some(function), None) => Ok(function),
    (None, _) | (Some(_), Some(_)) => Err(Error::Discovery),
  }
}

fn start(function: Function, base: u64, completion: Completion) -> Result<Pending, Error> {
  let mut device = Device::open(function, base, completion, Media::ReadOnly)?;
  let Ok(initial) = Batch::initialize(
    &Sectors {
      first: 0,
      second: 1,
    },
    None,
  );

  let Ok(submitted) = timestamp();
  let started = Batch::resume(initial, 1, |Read(sectors)| {
    let publish = move |target: &mut Device| target.publish(sectors);
    publish.map(|()| Request::Submitted)
  })
  .run(&mut device);
  let state = match started {
    Ok(reading @ State::Reading(_)) => reading,
    Ok(State::Submitting | State::Complete) => return Err(Error::Queue),
    Ok(State::Failed(fault)) => return Err(Error::Read(fault)),
    Err(_pending_effect) => return Err(Error::SubmissionBudget),
  };

  Ok(Pending {
    device,
    state,
    submitted,
  })
}

fn check_dma_retirement(function: Function, base: u64) -> Result<(), Error> {
  let mut abandoned = start(function, base, Completion::Polling)?;
  let () = abandoned.require_outstanding()?;
  let () = abandoned.device.close()?;
  drop(abandoned);
  verify_retired_dma(function, base)
}

fn verify_retired_dma(function: Function, base: u64) -> Result<(), Error> {
  let mut released = Dma(base);
  let Ok(()) = LocalDeviceAccess::run(released.fill(0x5a5a_5a5a));
  let ticks =
    timer::LocalInterruptTimer::run(timer::count(128)).map_err(|_unavailable| Error::Interrupt);
  let _elapsed = ticks?;
  let Ok(untouched) = LocalDeviceAccess::run(released.filled_with(0x5a5a_5a5a));
  let () = untouched.ok_or(Error::ReusedPagesChanged)?;
  let mut replacement = start(function, base, Completion::Polling)?;
  let _polls = replacement.finish_polling()?;
  replacement.device.close()
}

impl Pending {
  fn require_outstanding(&self) -> Result<(), Error> {
    let Ok(completed) = LocalDeviceAccess::run(self.device.dma.read::<u16, _>(USED_INDEX));

    match completed {
      0..=1 => Ok(()),
      _ => Err(Error::AlreadyCompleted),
    }
  }

  fn finish_latched(&mut self, wake: &mut Wake) -> Result<(), Error> {
    let _polls = self.finish_polling()?;

    for _attempt in 0..READ_POLLS {
      let Ok(()) = timer::allow_delivery();

      match wake.take() {
        Ok(Interrupt::Arrived) => return Ok(()),
        Ok(Interrupt::Pending) => core::hint::spin_loop(),
      }
    }

    Err(Error::Interrupt)
  }

  fn finish_parked<Context>(
    &mut self,
    wake: &mut Wake,
    context: &mut Context,
    work_after_park: impl FnOnce(&Self, &mut Context) -> Result<(), Error>,
  ) -> Result<(u64, u64), Error> {
    let timer = timer::LocalInterruptTimer::run(timer::SchedulingTimer::start())
      .map_err(|_unavailable| Error::Interrupt);
    let armed = timer?;
    self.wait_parked((&armed, wake), context, work_after_park)
  }

  fn wait_parked<Context>(
    &mut self,
    (armed, wake): (&timer::SchedulingTimer, &mut Wake),
    context: &mut Context,
    work_after_park: impl FnOnce(&Self, &mut Context) -> Result<(), Error>,
  ) -> Result<(u64, u64), Error> {
    let Ok(before) = timer::LocalInterruptTimer::run(timer::ticks());
    let mut during_wait = 0_u64;
    let mut after_park = Some(work_after_park);

    for halts in 1..=DEADLINE_TICKS.within_limits_multiply(8) {
      let Ok(parked) = timestamp();
      let Ok(()) = armed.park();
      let Ok(resumed) = timestamp();
      during_wait = during_wait.within_limits_add(resumed.wrapping_sub(parked));

      let progress = self.poll_parked_read(wake, context, &mut after_park)?;

      match progress {
        Progress::Complete => return Ok((during_wait, halts)),
        Progress::Waiting => {}
      }

      check_deadline(before)?;
    }

    Err(Error::Read(BlockError::Timeout))
  }

  fn poll_parked_read<Context>(
    &mut self,
    wake: &mut Wake,
    context: &mut Context,
    after_park: &mut Option<impl FnOnce(&Pending, &mut Context) -> Result<(), Error>>,
  ) -> Result<Progress, Error> {
    self.take_parked_result(context, after_park)?;
    let Ok(delivered) = wake.take();

    match delivered {
      Interrupt::Arrived => self.read_available(),
      Interrupt::Pending => Ok(Progress::Waiting),
    }
  }

  fn take_parked_result<Context>(
    &mut self,
    context: &mut Context,
    after_park: &mut Option<impl FnOnce(&Pending, &mut Context) -> Result<(), Error>>,
  ) -> Result<(), Error> {
    match after_park.take() {
      Some(work) => work(self, context),
      None => Ok(()),
    }
  }

  fn finish_polling(&mut self) -> Result<u32, Error> {
    for polls in 1..=READ_POLLS {
      let progress = self.read_available()?;

      match progress {
        Progress::Complete => return Ok(polls),
        Progress::Waiting => core::hint::spin_loop(),
      }
    }

    let Ok(timed_out) = Batch::handle(self.state, Request::Failed(BlockError::Timeout));

    check_poll_result(timed_out)
  }

  fn read_available(&mut self) -> Result<Progress, Error> {
    for _slot in 0..2 {
      let request = self.next_read()?;
      let progress = self.read_progress(request)?;

      match progress {
        Some(done) => return Ok(done),
        None => {}
      }
    }

    Err(Error::Read(BlockError::Completion))
  }

  fn read_progress(&mut self, request: Option<Request>) -> Result<Option<Progress>, Error> {
    match request {
      Some(current) => self.accept_read(current),
      None => Ok(Some(Progress::Waiting)),
    }
  }

  fn next_read(&mut self) -> Result<Option<Request>, Error> {
    let device = &mut self.device;
    let completed = match self.state {
      State::Reading(completed) => completed,
      State::Submitting | State::Complete | State::Failed(_) => return Err(Error::Queue),
    };
    let request = match device.poll(UsedReads::from(completed)) {
      Ok(Some(slot)) => Request::Received(slot),
      Ok(None) => return Ok(None),
      Err(fault) => Request::Failed(fault),
    };
    Ok(Some(request))
  }

  fn accept_read(&mut self, request: Request) -> Result<Option<Progress>, Error> {
    let Ok(transition) = Batch::handle(self.state, request);
    self.state = match transition.state {
      State::Complete => {
        let () = self.device.check_contents()?;
        return Ok(Some(Progress::Complete));
      }
      State::Failed(fault) => return Err(Error::Read(fault)),
      reading @ State::Reading(_) => reading,
      State::Submitting => return Err(Error::Queue),
    };
    Ok(None)
  }
}

fn check_deadline(before: u64) -> Result<(), Error> {
  let Ok(now) = timer::LocalInterruptTimer::run(timer::ticks());
  (now.within_limits_subtract(before) < DEADLINE_TICKS)
    .then_some(())
    .ok_or(Error::Read(BlockError::Timeout))
}

fn check_poll_result(
  timed_out: console_core_state_machine::SingleTransition<State, Read>,
) -> Result<u32, Error> {
  match timed_out.state {
    State::Failed(fault) => Err(Error::Read(fault)),
    State::Submitting | State::Reading(_) | State::Complete => {
      Err(Error::Read(BlockError::Completion))
    }
  }
}

enum Progress {
  Waiting,
  Complete,
}

impl Device {
  fn open(
    function: Function,
    base: u64,
    completion: Completion,
    media: Media,
  ) -> Result<Self, Error> {
    let Ok(bar_address) = LocalConfiguration::run(function.io_bar());
    let port = bar_address
      .reject(|port_base| port_base.checked_add(LAST_PORT).is_none())
      .ok_or(Error::Ports)?;
    let queue_frame = u32::try_from(base.div_euclid(PAGE_BYTES)).map_err(|_too_far| Error::Queue);
    let page = queue_frame?;
    let mut device = Self {
      function: Some(function),
      ports: Ports(port),
      dma: Dma(base),
      route: None,
    };
    let Ok(()) = LocalConfiguration::run(function.io_master(Master::Disabled));
    let () = device.reset()?;
    let Ok(()) = LocalDeviceAccess::run(device.dma.fill(0));
    let Ok(()) =
      LocalDeviceAccess::run(device.ports.write(Register::STATUS, ACKNOWLEDGE_AND_DRIVER));
    negotiate_device(function, completion, media, page, device)
  }

  fn reset(&self) -> Result<(), Error> {
    let Ok(()) = LocalDeviceAccess::run(self.ports.write(Register::STATUS, 0));

    for _poll in 0..RESET_POLLS {
      match LocalDeviceAccess::run(self.ports.read(Register::STATUS)) {
        Ok(0) => return Ok(()),
        Ok(_) => core::hint::spin_loop(),
      }
    }

    Err(Error::Reset)
  }

  fn close(&mut self) -> Result<(), Error> {
    let function = match self.function.take() {
      Some(open) => open,
      None => return Ok(()),
    };
    let reset = self.reset();
    let Ok(()) = LocalConfiguration::run(function.io_master(Master::Disabled));
    let route = self.route.take();

    match route {
      Some(retired) => {
        drop(retired);
        let Ok(()) = timer::allow_delivery();
      }
      None => {}
    }

    let () = reset?;
    let Ok(page) = LocalDeviceAccess::run(self.ports.read(Register::QUEUE_PAGE));
    let Ok(command) = LocalConfiguration::run(function.read(4));

    check_reset((page, command))
  }

  fn publish(&mut self, sectors: Sectors) -> Result<(), Never> {
    let Ok(()) = self.prepare(Slot::First, sectors.first);
    let Ok(()) = self.prepare(Slot::Second, sectors.second);
    fence(Ordering::SeqCst);
    let Ok(()) = LocalDeviceAccess::run(self.dma.write(AVAILABLE_INDEX, AVAILABLE_READS));
    fence(Ordering::SeqCst);

    LocalDeviceAccess::run(self.ports.write(Register::QUEUE_NOTIFY, 0))
  }

  fn prepare(&mut self, slot: Slot, sector: u64) -> Result<(), Never> {
    let Ok(layout) = SlotLayout::for_slot(slot);
    let Ok(chain) = layout.chain(DmaBase(self.dma.0), sector);
    let Ok(()) = LocalDeviceAccess::run(self.dma.write(layout.header, chain.header));
    let Ok(()) = LocalDeviceAccess::run(self.dma.write(layout.response, u8::MAX));

    for (offset, descriptor) in chain.descriptors {
      let Ok(()) = LocalDeviceAccess::run(self.dma.write(offset, descriptor));
    }

    LocalDeviceAccess::run(self.dma.write(layout.available, chain.head))
  }

  fn poll(&self, used: UsedReads) -> Result<Option<Slot>, BlockError> {
    let Ok(produced) = LocalDeviceAccess::run(self.dma.read::<u16, _>(USED_INDEX));

    let next = used.next_entry(produced)?;
    let entry = match next {
      Some(offset) => offset,
      None => return Ok(None),
    };
    fence(Ordering::SeqCst);
    let Ok(id) = LocalDeviceAccess::run(self.dma.read::<u32, _>(entry));
    let Ok(written) = LocalDeviceAccess::run(self.dma.read::<u32, _>(entry.within_limits_add(4)));
    let slot = used.slot(DescriptorHead(id), written)?;
    let Ok(layout) = SlotLayout::for_slot(slot);
    let Ok(status) = LocalDeviceAccess::run(self.dma.read::<u8, _>(layout.response));
    let () = UsedReads::check_status(written, status)?;

    Ok(Some(slot))
  }

  fn check_contents(&self) -> Result<(), Error> {
    for (slot, pattern) in [(Slot::First, 0x5a_u8), (Slot::Second, 0xa5)] {
      let Ok(layout) = SlotLayout::for_slot(slot);
      let Ok(block) = LocalDeviceAccess::run(self.dma.read::<SectorData, _>(layout.payload));
      let expected: SectorData = [pattern; 512];

      match Equality::from(block == expected) {
        Equality::Equal => {}
        Equality::Unequal => return Err(Error::Media(MediaError::Content)),
      }
    }

    Ok(())
  }
}

fn negotiate_device(
  function: Function,
  completion: Completion,
  media: Media,
  page: u32,
  device: Device,
) -> Result<Device, Error> {
  let Ok(features) = LocalDeviceAccess::run(device.ports.read(Register::DEVICE_FEATURES));

  let selection = match (media, features & READ_ONLY) {
    (Media::ReadOnly, READ_ONLY) => Ok(READ_ONLY),
    (Media::ReadOnly, _) => Err(Error::ReadOnly),
    #[cfg(feature = "virtio-block-recovery")]
    (Media::Writable, 0) => recovery::require_flush(features),
    #[cfg(feature = "virtio-block-recovery")]
    (Media::Writable, _) => Err(Error::ReadOnly),
  };
  let negotiated = selection?;

  let Ok(()) = LocalDeviceAccess::run(device.ports.write(Register::GUEST_FEATURES, negotiated));
  let Ok(()) = LocalDeviceAccess::run(device.ports.write(Register::QUEUE_SELECT, 0));
  activate_queue(function, completion, page, device)
}

fn activate_queue(
  function: Function,
  completion: Completion,
  page: u32,
  mut device: Device,
) -> Result<Device, Error> {
  let Ok(size) = LocalDeviceAccess::run(device.ports.read(Register::QUEUE_SIZE));
  let Ok(queue_page) = LocalDeviceAccess::run(device.ports.read(Register::QUEUE_PAGE));

  match (size, queue_page) {
    (QUEUE_SIZE, 0) => {}
    _ => return Err(Error::Queue),
  }

  let flags = match completion {
    Completion::Polling => NO_INTERRUPTS,
    Completion::Interrupt => {
      let route = Route::install(function, &device.ports)?;
      device.route = Some(route);
      0
    }
  };
  let Ok(()) = LocalDeviceAccess::run(device.dma.write(AVAILABLE, flags));
  fence(Ordering::SeqCst);
  let Ok(()) = LocalDeviceAccess::run(device.ports.write(Register::QUEUE_PAGE, page));
  let Ok(()) = LocalConfiguration::run(function.io_master(Master::Enabled));
  let Ok(()) = LocalDeviceAccess::run(device.ports.write(Register::STATUS, DRIVER_READY));

  Ok(device)
}

fn check_reset((page, command): (u32, u32)) -> Result<(), Error> {
  match (page, command & 4) {
    (0, 0) => Ok(()),
    _ => Err(Error::Quiescence),
  }
}

impl Drop for Device {
  fn drop(&mut self) {
    let _closed = self.close();
  }
}
