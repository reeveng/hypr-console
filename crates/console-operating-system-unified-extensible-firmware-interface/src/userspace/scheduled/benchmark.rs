//! Timed ring-3 handoffs using the same context and scheduler as channel IPC.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use super::{
  Address, AddressSpace, Cause, Channel, ChannelPath, Completions, Error, Experiment,
  Observations, ReplyRegisters, RequestIdentifier, Reserved, Role, Runtime, Serial, Status, Task,
  programs, run,
};
use crate::acpi;
use crate::userspace::paging::BENCHMARK_RING_BYTES;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_state_machine::portable::Effect;
use core::fmt::Write;

pub(super) const WARMUP: u32 = 1_000;
pub(super) const EXCHANGES: u32 = 20_000;
pub(super) const DISPATCH_LIMIT: u32 = 200_000;
const TOTAL: u32 = WARMUP + EXCHANGES;
const TRIALS: u32 = 7;
pub(super) const RING_CAPACITY: u32 = 64;

#[derive(Clone, Copy)]
enum RingBatch {
  One,
  Four,
  Eight,
  Forty,
}

impl RingBatch {
  fn entries(self) -> Result<u32, Never> {
    Ok(match self {
      Self::One => 1,
      Self::Four => 4,
      Self::Eight => 8,
      Self::Forty => 40,
    })
  }
}

pub(super) const BEGIN: u64 = 10;
pub(super) const END: u64 = 11;
pub(super) const READY: u64 = 13;
pub(super) const HANDOFF: u64 = 14;

#[derive(Debug)]
pub(crate) enum Failure {
  Clock,
  UnexpectedCommand,
  IncorrectExchange,
  Incomplete,
}

pub(super) enum Command {
  Begin,
  End,
  Ready,
  Handoff,
}

pub(super) struct Echo {
  pub(super) identifier: RequestIdentifier,
  pub(super) value: u64,
}

impl Command {
  pub(super) fn decode(number: u64) -> Result<Option<Self>, Never> {
    Ok(match number {
      BEGIN => Some(Self::Begin),
      END => Some(Self::End),
      READY => Some(Self::Ready),
      HANDOFF => Some(Self::Handoff),
      _ => None,
    })
  }
}

#[derive(Clone, Copy)]
enum AddressSpaces {
  Shared,
  Private,
}

#[derive(Clone, Copy)]
enum Mode {
  Handoff(AddressSpaces),
  Ipc(ChannelPath),
  Ring(RingBatch),
  StalledRing,
}

fn channel_name(path: ChannelPath) -> Result<&'static str, Never> {
  Ok(match path {
    ChannelPath::Queued => "channel-queued",
    ChannelPath::Direct => "channel-direct",
  })
}

impl Mode {
  fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Handoff(AddressSpaces::Shared) => "handoff-shared",
      Self::Handoff(AddressSpaces::Private) => "handoff-private",
      Self::Ipc(path) => return channel_name(path),
      Self::Ring(_) => "shared-rings",
      Self::StalledRing => "shared-rings-stalled",
    })
  }

  fn batch(self) -> Result<u32, Never> {
    match self {
      Self::Ring(batch) => batch.entries(),
      Self::StalledRing => RingBatch::Forty.entries(),
      Self::Handoff(_) | Self::Ipc(_) => Ok(1),
    }
  }
}

const MODES: [Mode; 8] = [
  Mode::Handoff(AddressSpaces::Shared),
  Mode::Handoff(AddressSpaces::Private),
  Mode::Ipc(ChannelPath::Queued),
  Mode::Ipc(ChannelPath::Direct),
  Mode::Ring(RingBatch::One),
  Mode::Ring(RingBatch::Four),
  Mode::Ring(RingBatch::Eight),
  Mode::Ring(RingBatch::Forty),
];

#[must_use]
pub(crate) fn check(
  stack: Address,
  hardware_description: Option<acpi::Root>,
) -> impl Effect<(), Cause<Error>, Reserved> {
  move |memory: &mut Reserved| check_with_memory(memory, stack, hardware_description)
}

fn check_with_memory(
  memory: &mut Reserved,
  stack: Address,
  hardware_description: Option<acpi::Root>,
) -> Result<(), Cause<Error>> {
  let mut description_tables = hardware_description.ok_or(Cause::Fail(Error::Experiment(
    super::ExperimentError::Benchmark(Failure::Clock),
  )))?;
  let clock = Clock::start()
    .run(&mut description_tables)
    .map_err(|error| Cause::Fail(Error::Experiment(super::ExperimentError::Benchmark(error))))?;

  measure_pair(memory, stack, &clock)?;

  run_trial(memory, stack, Mode::StalledRing, 0, clock.counter)?;
  let _written = writeln!(
    Serial,
    "console-kernel: IPC benchmark completed all trials\r"
  );
  Ok(())
}

fn measure_pair(
  memory: &mut Reserved,
  stack: Address,
  clock: &Clock,
) -> Result<(), Cause<Error>> {
  for trial in 0..TRIALS {
    let mut order = MODES;

    match trial.rem_euclid(2) {
      0 => {}
      _ => order.reverse(),
    }

    for mode in order {
      run_trial(memory, stack, mode, trial, clock.counter)?;
    }
  }

  Ok(())
}

fn run_trial(
  memory: &mut Reserved,
  stack: Address,
  mode: Mode,
  trial: u32,
  counter: Counter,
) -> Result<(), Cause<Error>> {
  let Ok(batch) = Batch::new(mode, trial, counter);
  let runtime = Runtime::start(memory, Experiment::Benchmark(batch)).map_err(Cause::Fail)?;
  let result = run(runtime, stack);
  let [server, client, _] = &mut memory.scheduled;
  let Ok(()) = client.clear_benchmark_stack();
  let Ok(()) = server.clear_benchmark_stack();
  result
}

enum Turn {
  BeforeReady,
  Client,
  Server(RequestIdentifier),
  Finished,
}

enum Timing {
  Warmup,
  Running {
    at: u64,
    direct: DirectCount,
  },
  Measured {
    elapsed_ns: u64,
    direct: DirectCount,
  },
}

#[derive(Clone, Copy)]
struct DirectCount {
  requests: u32,
  replies: u32,
}

impl DirectCount {
  fn read(observations: &Observations) -> Result<Self, Never> {
    Ok(Self {
      requests: observations.direct_requests,
      replies: observations.direct_replies,
    })
  }

  fn since(self, start: Self) -> Result<Self, Never> {
    Ok(Self {
      requests: self.requests.within_limits_subtract(start.requests),
      replies: self.replies.within_limits_subtract(start.replies),
    })
  }
}

pub(super) struct Batch {
  mode: Mode,
  trial: u32,
  counter: Counter,
  turn: Turn,
  handoffs: u32,
  stalled_preemptions: u32,
  timing: Timing,
}

impl Batch {
  fn new(mode: Mode, trial: u32, counter: Counter) -> Result<Self, Never> {
    Ok(Self {
      mode,
      trial,
      counter,
      turn: Turn::BeforeReady,
      handoffs: 0,
      stalled_preemptions: 0,
      timing: Timing::Warmup,
    })
  }

  pub(super) fn channel_path(&self) -> Result<ChannelPath, Never> {
    Ok(match self.mode {
      Mode::Ipc(path) => path,
      Mode::Handoff(_) | Mode::Ring(_) | Mode::StalledRing => ChannelPath::Queued,
    })
  }

  pub(super) fn prepare_tasks(
    &self,
    (client, server): (&mut Task, &mut Task),
    (client_space, server_space): (&mut AddressSpace, &mut AddressSpace),
    ring_frame: u64,
  ) -> Result<(), Error> {
    match self.mode {
      Mode::Ipc(_) => server.context.registers.rsi = 1,
      Mode::Ring(_) | Mode::StalledRing => {
        let Ok(entries) = self.mode.batch();
        self.prepare_ring_pages((client, server), (client_space, server_space), ring_frame)?;
        client.context.registers.r13 = u64::from(entries);
        server.context.registers.r13 = u64::from(entries);
        client.status = Status::WaitingForHandoff;
      }
      Mode::Handoff(spaces) => {
        client.context.registers.rsi = 2;
        server.context.registers.rsi = 3;
        client.status = Status::WaitingForHandoff;

        prepare_stacks(client, server, client_space, server_space, spaces)?;
      }
    }

    Ok(())
  }

  fn prepare_ring_pages(
    &self,
    (client, server): (&mut Task, &mut Task),
    (client_space, server_space): (&mut AddressSpace, &mut AddressSpace),
    ring_frame: u64,
  ) -> Result<(), Error> {
    let () = server_space.map_benchmark_page(ring_frame)?;
    let () = client_space.map_benchmark_page(ring_frame)?;
    client.context.registers.rsi = 4;
    server.context.registers.rsi = match self.mode {
      Mode::StalledRing => 6,
      Mode::Ring(_) | Mode::Handoff(_) | Mode::Ipc(_) => 5,
    };
    Ok(())
  }

  fn ready(&mut self, client: &mut Task, server: &mut Task) -> Result<(), Failure> {
    match (&self.mode, &self.turn, client.status) {
      (
        Mode::Handoff(_) | Mode::Ring(_) | Mode::StalledRing,
        Turn::BeforeReady,
        Status::WaitingForHandoff,
      ) => {
        server.status = Status::WaitingForHandoff;
        client.status = Status::Runnable;
        self.turn = Turn::Client;
        Ok(())
      }
      _ => Err(Failure::UnexpectedCommand),
    }
  }

  pub(super) fn observe_preemption(&mut self, role: Role, client: Status) -> Result<(), Never> {
    match (self.mode, role, client, &self.turn, self.handoffs) {
      (Mode::StalledRing, Role::Server, Status::WaitingForHandoff, Turn::Server(_), 0) => {
        self.stalled_preemptions = self.stalled_preemptions.within_limits_add(1);
      }
      _ => {}
    }

    Ok(())
  }

  fn handoff(
    &mut self,
    role: Role,
    Echo { identifier, value }: Echo,
    client: &mut Task,
    server: &mut Task,
  ) -> Result<(), Failure> {
    let handoff = self.handoffs.within_limits_add(1);

    let Ok(batch) = self.mode.batch();
    let exchanges = handoff.within_limits_multiply(batch);

    match (
      Equality::from(identifier.0 == u64::from(handoff) && value == identifier.0),
      exchanges.cmp(&TOTAL),
    ) {
      (Equality::Equal, core::cmp::Ordering::Less | core::cmp::Ordering::Equal) => {}
      _unexpected => return Err(Failure::IncorrectExchange),
    }

    self.answer_benchmark(role, (identifier, value), (client, server), handoff)
  }

  fn answer_benchmark(
    &mut self,
    role: Role,
    (identifier, value): (RequestIdentifier, u64),
    (client, server): (&mut Task, &mut Task),
    handoff: u32,
  ) -> Result<(), Failure> {
    match (
      &self.turn,
      role,
      (server.status == Status::WaitingForHandoff).then_some(()),
      (client.status == Status::WaitingForHandoff).then_some(()),
    ) {
      (Turn::Client, Role::Client, Some(()), None) => {
        client.status = Status::WaitingForHandoff;
        let Ok(()) = server.receive_result(ReplyRegisters {
          status: programs::OK,
          value: identifier.0,
        });
        server.context.registers.rsi = value;
        self.turn = Turn::Server(identifier);
      }
      (Turn::Server(request), Role::Server, None, Some(())) => {
        match Equality::from(*request == identifier) {
          Equality::Equal => {}
          Equality::Unequal => return Err(Failure::IncorrectExchange),
        }

        server.status = Status::WaitingForHandoff;
        let Ok(()) = client.receive_result(ReplyRegisters {
          status: programs::OK,
          value,
        });
        self.handoffs = handoff;
        self.turn = Turn::Client;
      }
      _ => return Err(Failure::UnexpectedCommand),
    }

    Ok(())
  }

  fn begin(&mut self, observations: &Observations) -> Result<(), Failure> {
    match &self.timing {
      Timing::Warmup => {}
      Timing::Running { .. } | Timing::Measured { .. } => return Err(Failure::UnexpectedCommand),
    }

    let completed = match self.mode {
      Mode::Ipc(_) => observations.refunded,
      Mode::Handoff(_) => self.handoffs,
      Mode::Ring(_) | Mode::StalledRing => {
        let Ok(batch) = self.mode.batch();
        self.handoffs.within_limits_multiply(batch)
      }
    };

    self.start_handoff(observations, completed)
  }

  fn start_handoff(
    &mut self,
    observations: &Observations,
    completed: u32,
  ) -> Result<(), Failure> {
    match Equality::from(completed == WARMUP) {
      Equality::Equal => {}
      Equality::Unequal => return Err(Failure::Incomplete),
    }

    match (self.mode, self.stalled_preemptions) {
      (Mode::StalledRing, 0) => return Err(Failure::Incomplete),
      _ => {}
    }

    let Ok(direct) = DirectCount::read(observations);
    let Ok(at) = Counter::sample().run(&mut self.counter);
    self.timing = Timing::Running { at, direct };
    Ok(())
  }

  fn end(&mut self, server: &mut Task, observations: &Observations) -> Result<(), Failure> {
    let Ok(end) = Counter::sample().run(&mut self.counter);
    let (start, before) = match self.timing {
      Timing::Running { at, direct } => (at, direct),
      Timing::Warmup | Timing::Measured { .. } => return Err(Failure::UnexpectedCommand),
    };

    self.finish_handoff(server, observations, (end, start), before)
  }

  fn finish_handoff(
    &mut self,
    server: &mut Task,
    observations: &Observations,
    (end, start): (u64, u64),
    before: DirectCount,
  ) -> Result<(), Failure> {
    match (&self.mode, &self.turn, server.status) {
      (
        Mode::Handoff(_) | Mode::Ring(_) | Mode::StalledRing,
        Turn::Client,
        Status::WaitingForHandoff,
      ) => {
        let Ok(()) = server.receive_result(ReplyRegisters {
          status: programs::PEER_EXITED,
          value: 0,
        });
        self.turn = Turn::Finished;
      }
      (Mode::Ipc(_), _, _) => {}
      (Mode::Handoff(_) | Mode::Ring(_) | Mode::StalledRing, _, _) => {
        return Err(Failure::UnexpectedCommand);
      }
    }

    let elapsed_ns = self.counter.elapsed_ns(end.wrapping_sub(start))?;
    let Ok(after) = DirectCount::read(observations);
    let Ok(direct) = after.since(before);
    self.timing = Timing::Measured { elapsed_ns, direct };

    Ok(())
  }

  pub(super) fn finish(
    &self,
    channel: &Channel,
    observations: &Observations,
    finished: Completions,
    server: Status,
  ) -> Result<(), Error> {
    let (elapsed, direct) = match self.timing {
      Timing::Measured { elapsed_ns, direct } => (elapsed_ns, direct),
      Timing::Warmup | Timing::Running { .. } => {
        return Err(Error::Experiment(super::ExperimentError::Benchmark(
          Failure::Incomplete,
        )));
      }
    };
    let Ok(reserved) = channel.reserved();
    let Ok(batch) = self.mode.batch();
    self.check_completion(observations, batch)?;
    self.check_direct(direct)?;
    self.check_exits(reserved, finished, server)?;
    self.report_trial((elapsed, batch))
  }

  fn check_direct(&self, direct: DirectCount) -> Result<(), Error> {
    let expected_direct = match self.mode {
      Mode::Handoff(_) | Mode::Ring(_) | Mode::StalledRing | Mode::Ipc(ChannelPath::Queued) => 0,
      Mode::Ipc(ChannelPath::Direct) => EXCHANGES,
    };
    (direct.requests == expected_direct && direct.replies == expected_direct)
      .then_some(())
      .ok_or(Error::Experiment(super::ExperimentError::Benchmark(
        Failure::Incomplete,
      )))
  }

  fn check_exits(
    &self,
    reserved: u8,
    finished: Completions,
    server: Status,
  ) -> Result<(), Error> {
    (reserved == 0 && finished == Completions::Both && server == Status::Exited)
      .then_some(())
      .ok_or(Error::Experiment(super::ExperimentError::Benchmark(
        Failure::Incomplete,
      )))
  }

  fn check_completion(&self, observations: &Observations, batch: u32) -> Result<(), Error> {
    let completed = match self.mode {
      Mode::Handoff(_) => (self.handoffs, observations.refunded) == (TOTAL, 0),
      Mode::Ipc(_) => (observations.refunded, observations.reserved) == (TOTAL, TOTAL),
      Mode::Ring(_) | Mode::StalledRing => {
        self.handoffs.within_limits_multiply(batch) == TOTAL && observations.refunded == 0
      }
    };

    completed
      .then_some(())
      .ok_or(Error::Experiment(super::ExperimentError::Benchmark(
        Failure::Incomplete,
      )))
  }

  fn report_trial(&self, (elapsed, batch): (u64, u32)) -> Result<(), Error> {
    let Ok(mode) = self.mode.name();
    let (pinned_bytes, batch_payload_bytes) = match self.mode {
      Mode::Ring(_) | Mode::StalledRing => (BENCHMARK_RING_BYTES, batch.within_limits_multiply(8)),
      Mode::Handoff(_) | Mode::Ipc(_) => (0, 0),
    };
    let trial = self.trial;
    let stalled_preemptions = self.stalled_preemptions;
    let _written = writeln!(
      Serial,
      "console-kernel: IPC {mode} trial={trial} exchanges={EXCHANGES} elapsed_ns={elapsed} batch={batch} pinned_bytes={pinned_bytes} batch_payload_bytes={batch_payload_bytes} stalled_preemptions={stalled_preemptions}\r",
    );

    Ok(())
  }
}

fn prepare_stacks(
  client: &mut Task,
  server: &mut Task,
  client_space: &mut AddressSpace,
  server_space: &mut AddressSpace,
  spaces: AddressSpaces,
) -> Result<(), Error> {
  Ok(match spaces {
    AddressSpaces::Shared => {
      client_space.share_benchmark_stack(server_space)?;
      server.root = client.root;
      let Ok(()) = server.context.use_benchmark_stack();
    }
    AddressSpaces::Private => {}
  })
}

impl Runtime<'_> {
  pub(super) fn benchmark_syscall(
    &mut self,
    role: Role,
    command: Command,
    echo: Echo,
  ) -> Result<(), Error> {
    let batch = match &mut self.experiment {
      Experiment::Benchmark(batch) => batch,
      Experiment::Smoke => {
        return Err(Error::Experiment(super::ExperimentError::Benchmark(
          Failure::UnexpectedCommand,
        )));
      }
    };
    Self::measure_handoff(
      (role, command, echo),
      batch,
      &self.observations,
      &mut self.client,
      &mut self.server.task,
    )
  }

  fn measure_handoff(
    (role, command, echo): (Role, Command, Echo),
    batch: &mut Batch,
    observations: &super::Observations,
    client: &mut super::Task,
    server: &mut super::Task,
  ) -> Result<(), Error> {
    let result = match (role, command) {
      (Role::Client, Command::Begin) => batch.begin(observations),
      (Role::Client, Command::End) => batch.end(server, observations),
      (Role::Server, Command::Ready) => batch.ready(client, server),
      (Role::Client | Role::Server, Command::Handoff) => {
        batch.handoff(role, echo, client, server)
      }
      _ => Err(Failure::UnexpectedCommand),
    };

    result.map_err(|fault| Error::Experiment(super::ExperimentError::Benchmark(fault)))
  }
}

enum Register {
  Capabilities,
  Configuration,
  Counter,
}

impl Register {
  fn offset(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Capabilities => 0,
      Self::Configuration => 0x10,
      Self::Counter => 0xf0,
    })
  }
}

const ENABLED: u64 = 1;
const COUNTER_64_BIT: u64 = 1 << 13;

#[derive(Clone, Copy)]
struct Counter {
  base: u64,
  femtoseconds: u64,
}

impl Counter {
  #[must_use]
  fn sample() -> impl Effect<u64, Never, Self> {
    |counter: &mut Self| counter.read(Register::Counter)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "a checked HPET register is read through the firmware identity mapping"
    )
  )]
  fn read(self, register: Register) -> Result<u64, Never> {
    let Ok(offset) = register.offset();
    let address = self.base.wrapping_add(offset);
    let Ok(location) = index(address);
    let pointer = core::ptr::with_exposed_provenance::<u64>(location);

    // SAFETY: the checked ACPI table locates this identity-mapped HPET page.
    Ok(unsafe { pointer.read_volatile() })
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the timing effect temporarily owns the validated HPET configuration register"
    )
  )]
  fn configure(self, configuration: u64) -> Result<(), Never> {
    let Ok(offset) = Register::Configuration.offset();
    let address = self.base.wrapping_add(offset);
    let Ok(location) = index(address);
    let pointer = core::ptr::with_exposed_provenance_mut::<u64>(location);

    // SAFETY: the benchmark owns the bootstrap processor and restores this
    // HPET configuration on exit. The address names the aligned register.
    unsafe { pointer.write_volatile(configuration) };

    Ok(())
  }

  fn elapsed_ns(self, ticks: u64) -> Result<u64, Failure> {
    let elapsed = u128::from(ticks).within_limits_multiply(u128::from(self.femtoseconds));
    u64::try_from(elapsed.div_euclid(1_000_000)).map_err(|_| Failure::Clock)
  }
}

struct Clock {
  counter: Counter,
  configuration: u64,
}

impl Clock {
  #[must_use]
  fn start() -> impl Effect<Self, Failure, acpi::Root> {
    |hardware_description: &mut acpi::Root| Self::start_from_tables(hardware_description)
  }

  fn start_from_tables(hardware_description: &mut acpi::Root) -> Result<Self, Failure> {
    let address = acpi::high_precision_event_timer_address()
      .run(hardware_description)
      .map_err(|_| Failure::Clock)?;
    let base = address.ok_or(Failure::Clock)?;
    let _end = base.checked_add(4095).ok_or(Failure::Clock)?;
    let mut counter = Counter {
      base,
      femtoseconds: 0,
    };
    let Ok(capabilities) = counter.read(Register::Capabilities);
    counter.femtoseconds = capabilities.wrapping_shr(32);

    match (capabilities & COUNTER_64_BIT, counter.femtoseconds) {
      (1.., 1..=100_000_000) => {}
      (0, _) | (_, 0 | 100_000_001..) => return Err(Failure::Clock),
    }

    let Ok(configuration) = counter.read(Register::Configuration);
    let Ok(()) = counter.configure(configuration | ENABLED);

    Ok(Self {
      counter,
      configuration,
    })
  }
}

impl Drop for Clock {
  fn drop(&mut self) {
    let Ok(()) = self.counter.configure(self.configuration);
  }
}
