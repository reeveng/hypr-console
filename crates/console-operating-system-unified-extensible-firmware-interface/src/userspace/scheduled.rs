//! Single-core native task scheduling and interprocess communication experiment. On each trap the kernel continuation
//! resumes, completes one bounded turn and selects another runnable context.
//! The smoke client also supervises storage. Its separate Destroy grant names
//! one instance. Voluntary exits and kills retire the same request window.

use console_core_arithmetic::WithinLimitsAdd;
#[cfg(feature = "native-ipc-benchmark")]
pub(crate) mod benchmark;
mod channel;
#[cfg(any(feature = "native-session", feature = "consoleos"))]
mod children;
mod context;
#[cfg(feature = "consoleos")]
pub(crate) mod desktop;
#[cfg(any(feature = "native-session", feature = "consoleos"))]
mod foreground;
#[cfg(feature = "native-hibernation")]
pub(crate) mod hibernation;
#[cfg(feature = "consoleos")]
pub(crate) mod probe;
mod programs;
mod progress;
#[cfg(feature = "native-session")]
mod reader;
#[cfg(feature = "native-session")]
mod session;
#[cfg(feature = "consoleos")]
pub(crate) mod terminal;

use console_core_computer_concepts::Equality;
use core::fmt::{self, Write};
use core::ops::Range;

use console_concurrency::pair::{self, Completions};
use console_core_effect::{Cause, Exit, acquire_release};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::document_store::{
  Commit, Document, OperationIdentifier, RECORD_BYTES, REVISION, Store,
};
use console_kernel::handles::{
  Boot, Budget, ByteCount, ChannelHandle, CreatedProcess, HandleError, HandleValue, Kernel,
  ProcessId, Right, Rights, Share,
};
use console_kernel::interrupts::scheduled::{InvalidReturn, TaskTrap, classify};
use console_kernel::interrupts::{Address, Vector};
use console_kernel::scheduling::{RoundRobin, RunSlot, RunnableSlots};
#[cfg(feature = "native-session")]
use console_operating_system_consoleos::interprocess_communication::storage::{
  Access, Submission,
};
use console_operating_system_consoleos::interprocess_communication::system_call::{
  Arguments, Caller, Client, Command, Server, decode,
};
use console_operating_system_consoleos::interprocess_communication::{
  self, Event, Outcome, Packet, RequestIdentifier, Slot,
};

use crate::serial::Serial;
use crate::timer::{self, SchedulingTimer, TimerError};

use super::paging::{AddressSpace, PagingError, Reserved};
use super::{BootstrapProcessor, Trap};

use self::channel::{Channel, Delivery, Receive, ReplyTarget};
use self::context::{Context, Registers, RestrictedExecution};
use self::programs::Program;

const ROOT_BUDGET: ByteCount = ByteCount(262_144);
const TASK_SHARE: ByteCount = ByteCount(8192);
const DISPATCH_LIMIT: u32 = 20_000;
const FAULT_RESTART_LIMIT: u32 = 2;

#[derive(Debug)]
pub(crate) enum Error {
  Paging(PagingError),
  Handle(HandleError),
  Timer(TimerError),
  Program,
  Transport,
  InvalidSlot,
  UserExit { role: Role, status: u64 },
  UserFault { role: Role, vector: u64, code: u64 },
  UserReturn { role: Role, reason: InvalidReturn },
  ProcessorControls,
  Accounting,
  Quiescent,
  DispatchLimit,
  Experiment(ExperimentError),
}

#[derive(Debug)]
pub(crate) enum ExperimentError {
  Publication,
  #[cfg(feature = "native-session")]
  Storage(crate::virtio_block::Error),
  #[cfg(feature = "native-session")]
  Admission(console_kernel::programs::Fault),
  #[cfg(feature = "native-ipc-benchmark")]
  Benchmark(benchmark::Failure),
}

impl From<PagingError> for Error {
  fn from(error: PagingError) -> Self {
    Self::Paging(error)
  }
}

impl From<HandleError> for Error {
  fn from(error: HandleError) -> Self {
    Self::Handle(error)
  }
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Paging(error) => write!(out, "{error}"),
      Self::Handle(error) => write!(out, "{error}"),
      Self::Timer(error) => write!(out, "scheduling timer: {error:?}"),
      Self::Program => out.write_str("invalid native program extent"),
      Self::Transport
      | Self::InvalidSlot
      | Self::UserExit { .. }
      | Self::UserFault { .. }
      | Self::UserReturn { .. }
      | Self::ProcessorControls
      | Self::Accounting
      | Self::Quiescent
      | Self::DispatchLimit
      | Self::Experiment(..) => self.write_task_error(out),
    }
  }
}

impl Error {
  fn write_task_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Transport => out.write_str("channel packet did not match the reserved request"),
      Self::InvalidSlot => out.write_str("scheduler selected an unadmitted task"),
      Self::UserExit { role, status } => write!(out, "{role:?} exited with status {status}"),
      Self::UserFault { role, vector, code } => {
        write!(out, "{role:?} fault {vector} with code {code}")
      }
      Self::Paging(..)
      | Self::Handle(..)
      | Self::Timer(..)
      | Self::Program
      | Self::UserReturn { .. }
      | Self::ProcessorControls
      | Self::Accounting
      | Self::Quiescent
      | Self::DispatchLimit
      | Self::Experiment(..) => self.write_exit_error(out),
    }
  }
}

impl Error {
  fn write_exit_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UserReturn { role, reason } => {
        write!(out, "{role:?} supplied an invalid return frame: {reason:?}")
      }
      Self::ProcessorControls => {
        out.write_str("the scheduler did not restore the processor controls")
      }
      Self::Accounting => {
        out.write_str("request or capability budget did not return to its starting balance")
      }
      Self::Quiescent => {
        out.write_str("scheduler ran out of runnable contexts before completion")
      }
      Self::Paging(..)
      | Self::Handle(..)
      | Self::Timer(..)
      | Self::Program
      | Self::Transport
      | Self::InvalidSlot
      | Self::UserExit { .. }
      | Self::UserFault { .. }
      | Self::DispatchLimit
      | Self::Experiment(..) => self.write_schedule_error(out),
    }
  }
}

impl Error {
  fn write_schedule_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::DispatchLimit => out.write_str("scheduler experiment exceeded its dispatch budget"),
      Self::Experiment(fault) => fmt::Display::fmt(fault, out),
      Self::Paging(..)
      | Self::Handle(..)
      | Self::Timer(..)
      | Self::Program
      | Self::Transport
      | Self::InvalidSlot
      | Self::UserExit { .. }
      | Self::UserFault { .. }
      | Self::UserReturn { .. }
      | Self::ProcessorControls
      | Self::Accounting
      | Self::Quiescent => Err(fmt::Error),
    }
  }
}

impl fmt::Display for ExperimentError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      #[cfg(feature = "native-session")]
      Self::Storage(error) => write!(out, "{error}"),
      #[cfg(feature = "native-session")]
      Self::Admission(error) => write!(out, "{error}"),
      Self::Publication => out.write_str("unexpected document publication or recovery outcome"),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::Benchmark(error) => {
        write!(out, "IPC benchmark: {error:?}")
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
  Server,
  Client,
  Worker,
  #[cfg(feature = "native-session")]
  Reader,
}

const ROLES: &[Role] = &[
  Role::Server,
  Role::Client,
  Role::Worker,
  #[cfg(feature = "native-session")]
  Role::Reader,
];

impl Role {
  fn slot(self) -> Result<RunSlot, Error> {
    let index = match self {
      Self::Server => 0,
      Self::Client => 1,
      Self::Worker => 2,
      #[cfg(feature = "native-session")]
      Self::Reader => 3,
    };
    RunSlot::within(index).map_err(|_| Error::InvalidSlot)
  }

  fn from_slot(slot: RunSlot) -> Result<Self, Error> {
    let Ok(index) = slot.index();

    match index {
      0 => Ok(Self::Server),
      1 => Ok(Self::Client),
      2 => Ok(Self::Worker),
      #[cfg(feature = "native-session")]
      3 => Ok(Self::Reader),
      _ => Err(Error::InvalidSlot),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
  Runnable,
  WaitingForRequest,
  #[cfg(feature = "native-session")]
  WaitingForCommit,
  #[cfg(feature = "native-session")]
  WaitingForReader,
  WaitingForReply(RequestIdentifier),
  #[cfg(feature = "native-ipc-benchmark")]
  WaitingForHandoff,
  Exited,
}

impl Status {
  fn schedule(self, role: Role, slots: RunnableSlots) -> Result<RunnableSlots, Error> {
    match self {
      Self::Runnable => {
        let slot = role.slot()?;
        let Ok(next) = slots.wake(slot);
        Ok(next)
      }
      #[cfg(feature = "native-session")]
      Self::WaitingForCommit | Self::WaitingForReader => Ok(slots),
      Self::WaitingForRequest | Self::WaitingForReply(_) | Self::Exited => Ok(slots),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::WaitingForHandoff => Ok(slots),
    }
  }

  fn waiting(self) -> Result<Option<RequestIdentifier>, Never> {
    Ok(match self {
      Self::WaitingForReply(id) => Some(id),
      #[cfg(feature = "native-session")]
      Self::WaitingForCommit | Self::WaitingForReader => None,
      Self::Runnable | Self::WaitingForRequest | Self::Exited => None,
      #[cfg(feature = "native-ipc-benchmark")]
      Self::WaitingForHandoff => None,
    })
  }
}

struct Task {
  process: CreatedProcess,
  bootstrap: HandleValue,
  endpoint: HandleValue,
  root: u64,
  context: Context,
  status: Status,
}

struct ReplyRegisters {
  status: u64,
  value: u64,
}

impl Task {
  fn start(
    kernel: &mut Kernel,
    process: CreatedProcess,
    space: &mut AddressSpace,
    program: Program,
    generation: u64,
  ) -> Result<Self, Error> {
    let bytes = program.bytes()?;
    let root = space.load(bytes)?;
    let bootstrap = Self::bootstrap(kernel, process)?;
    let Ok(context) = Context::initial(generation);
    Self::loaded(bootstrap, process, root, context)
  }

  fn bootstrap(kernel: &mut Kernel, process: CreatedProcess) -> Result<HandleValue, Error> {
    let handles = kernel.handles(process.id)?;

    match handles.as_slice() {
      [bootstrap] => Ok(*bootstrap),
      _ => Err(Error::Transport),
    }
  }

  fn loaded(
    bootstrap: HandleValue,
    process: CreatedProcess,
    root: u64,
    context: Context,
  ) -> Result<Self, Error> {
    Ok(Self {
      process,
      bootstrap,
      endpoint: bootstrap,
      root,
      context,
      status: Status::Runnable,
    })
  }

  fn endpoint(&self) -> Result<ChannelHandle, Never> {
    Ok(ChannelHandle {
      process: self.process.id,
      handle: self.endpoint,
    })
  }

  fn grant_channel(&mut self, handle: HandleValue) -> Result<(), Never> {
    self.endpoint = handle;
    let Ok(number) = handle.wire_number();
    self.context.registers.rbx = number;

    Ok(())
  }

  fn receive_result(
    &mut self,
    ReplyRegisters { status, value }: ReplyRegisters,
  ) -> Result<(), Never> {
    self.context.registers.rax = status;
    self.context.registers.rdx = value;
    self.status = Status::Runnable;

    Ok(())
  }
}

struct Parent {
  #[cfg(feature = "native-session")]
  installed: Option<session::Installed>,
  process: ProcessId,
  root_job: HandleValue,
  client_job: HandleValue,
  service_job: HandleValue,
  worker_job: HandleValue,
  #[cfg(feature = "native-session")]
  reader_job: HandleValue,
  document: HandleValue,
  initial_budget: Budget,
  initial_objects: u64,
}

enum Replacement {
  Requested,
  Fault,
}

struct Service {
  task: Task,
  publication: HandleValue,
  restart_grant: Option<HandleValue>,
  generation: u64,
}

#[derive(Default)]
struct Observations {
  #[cfg(feature = "native-session")]
  denied: Option<Access>,
  reserved: u32,
  refunded: u32,
  published: u32,
  recovered: u32,
  fault_restarts: u32,
  requested_restarts: u32,
  worker_progress: progress::Progress,
  rejected_cancelled_reply: u32,
  #[cfg(feature = "native-ipc-benchmark")]
  direct_requests: u32,
  #[cfg(feature = "native-ipc-benchmark")]
  direct_replies: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChannelPath {
  Direct,
  #[cfg(feature = "native-ipc-benchmark")]
  Queued,
}

enum Experiment {
  Smoke,
  #[cfg(feature = "native-ipc-benchmark")]
  Benchmark(benchmark::Batch),
}

struct Runtime<'space> {
  kernel: Kernel,
  parent: Parent,
  channel: Channel,
  channel_path: ChannelPath,
  experiment: Experiment,
  client: Task,
  server: Service,
  worker: Task,
  #[cfg(feature = "native-session")]
  reader: reader::Reader,
  server_space: &'space mut AddressSpace,
  stall_instructions: Range<u64>,
  selector: RoundRobin,
  finished: Completions,
  observations: Observations,
  task_failure: Option<Error>,
}

#[must_use = "provide the reserved task address spaces for scheduling"]
pub(crate) fn check(stack: Address) -> impl Effect<(), Cause<Error>, Reserved> {
  move |memory: &mut Reserved| {
    let runtime = Runtime::start(memory, Experiment::Smoke).map_err(Cause::Fail)?;
    run(runtime, stack)
  }
}

fn run(mut runtime: Runtime<'_>, stack: Address) -> Result<(), Cause<Error>> {
  let Ok(original_controls) = BootstrapProcessor::run(context::processor_controls());
  let Ok(scheduling) = acquire_release(
    |_: &mut Runtime<'_>| {
      let timer =
        timer::LocalInterruptTimer::run(SchedulingTimer::start()).map_err(Error::Timer)?;
      let Ok(controls) = BootstrapProcessor::run(RestrictedExecution::acquire());

      Ok((timer, controls))
    },
    |(timer, controls): (SchedulingTimer, RestrictedExecution), _: &Exit<(), Error>| {
      drop(timer);
      drop(controls);
      Ok(())
    },
  );

  let outcome = scheduling.scoped(&mut runtime, |active, (_, controls)| {
    match active.dispatch(stack, controls) {
      Ok(()) => Exit::Success(()),
      Err(error) => Exit::Failure(Cause::Fail(error)),
    }
  });
  let Ok(restored_controls) = BootstrapProcessor::run(context::processor_controls());

  match Equality::from(restored_controls == original_controls) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Cause::Fail(Error::ProcessorControls)),
  }

  check_outcome(outcome)
}

fn check_outcome(outcome: Exit<(), Error>) -> Result<(), Cause<Error>> {
  match outcome {
    Exit::Success(()) => Ok(()),
    Exit::Failure(cause) => Err(cause),
  }
}

impl<'space> Runtime<'space> {
  fn start(memory: &'space mut Reserved, experiment: Experiment) -> Result<Self, Error> {
    let (kernel, parent) = Parent::boot(&experiment)?;
    launch_tasks(memory, experiment, kernel, parent)
  }

  fn connect(&mut self) -> Result<(), Error> {
    let root = self.parent.process;
    let (near, far) = self.kernel.create_channel(root)?;
    let near_grant = transfer_endpoint(&mut self.kernel, root, near, &self.client)?;
    let far_grant = transfer_endpoint(&mut self.kernel, root, far, &self.server.task)?;
    let Ok(()) = self.client.grant_channel(near_grant);
    let Ok(()) = self.server.task.grant_channel(far_grant);
    self.grant_supervision(root)
  }

  fn grant_supervision(&mut self, root: ProcessId) -> Result<(), Error> {
    match self.experiment {
      Experiment::Smoke => {
        let Ok(rights) = Rights::from_rights(&[Right::Destroy]);
        let grant = self.kernel.share(
          root,
          Share {
            source: self.server.task.process.process,
            target: self.client.process.process,
            rights,
          },
        )?;
        let Ok(number) = grant.wire_number();
        self.client.context.registers.r13 = number;
        self.server.restart_grant = Some(grant);
      }
      #[cfg(feature = "native-ipc-benchmark")]
      Experiment::Benchmark(_) => {}
    }

    Ok(())
  }

  fn dispatch(
    &mut self,
    stack: Address,
    controls: &mut RestrictedExecution,
  ) -> Result<(), Error> {
    let limit = match &self.experiment {
      Experiment::Smoke => DISPATCH_LIMIT,
      #[cfg(feature = "native-ipc-benchmark")]
      Experiment::Benchmark(_) => benchmark::DISPATCH_LIMIT,
    };

    self.dispatch_ready(stack, controls, limit)
  }

  fn dispatch_ready(
    &mut self,
    stack: Address,
    controls: &mut RestrictedExecution,
    limit: u32,
  ) -> Result<(), Error> {
    for _ in 0..limit {
      let runnable = self.collect_runnable()?;
      let Ok(selected) = self.selector.dispatch(runnable);
      let slot = match selected {
        Some(slot) => slot,
        None => return self.finish_dispatch(stack, controls),
      };
      self.run_selected(stack, controls, slot)?;
    }

    Err(Error::DispatchLimit)
  }

  fn finish_dispatch(
    &mut self,
    _stack: Address,
    _controls: &mut RestrictedExecution,
  ) -> Result<(), Error> {
    self.finish()?;

    #[cfg(feature = "native-session")]
    match (&self.parent.installed, self.observations.denied) {
      (Some(_), None) => self.check_children(_stack, _controls),
      (None, _) | (_, Some(_)) => Ok(()),
    }

    #[cfg(not(feature = "native-session"))]
    Ok(())
  }

  fn collect_runnable(&mut self) -> Result<RunnableSlots, Error> {
    self.wake_waiters()?;
    let runnable = self.runnable()?;
    Ok(runnable)
  }

  fn run_selected(
    &mut self,
    stack: Address,
    controls: &mut RestrictedExecution,
    slot: RunSlot,
  ) -> Result<(), Error> {
    let role = Role::from_slot(slot)?;
    let Ok(task) = self.task(role);

    match task.context.restore(task.root, stack).run(controls) {
      Ok(trap) => self.handle_trap(role, trap),
      Err(reason) => {
        self.end_task(role)?;
        let Ok(()) = self.report_failure(Error::UserReturn { role, reason });
        Ok(())
      }
    }
  }

  fn runnable(&mut self) -> Result<RunnableSlots, Error> {
    let mut slots = RunnableSlots::EMPTY;

    for &role in ROLES {
      let Ok(task) = self.task(role);

      let next = task.status.schedule(role, slots)?;
      slots = next;
    }

    Ok(slots)
  }

  fn task(&mut self, role: Role) -> Result<&mut Task, Never> {
    Ok(match role {
      Role::Server => &mut self.server.task,
      Role::Client => &mut self.client,
      Role::Worker => &mut self.worker,
      #[cfg(feature = "native-session")]
      Role::Reader => &mut self.reader.task,
    })
  }

  fn handle_trap(&mut self, role: Role, trap: Trap) -> Result<(), Error> {
    let Ok(arrival) = classify(Vector(trap.reason));

    match arrival {
      TaskTrap::Timer => self.timer_trap(role),
      TaskTrap::Spurious => Ok(()),
      TaskTrap::SystemCall => self.syscall(role),
      TaskTrap::InvalidOpcode => self.invalid_opcode(role, trap),
      TaskTrap::Exception(vector) => self.contain_fault(role, vector, trap.value),
    }
  }

  fn invalid_opcode(&mut self, role: Role, trap: Trap) -> Result<(), Error> {
    match role {
      Role::Server => self.restart_storage(trap),
      Role::Worker | Role::Client => self.contain_fault(role, Vector(trap.reason), trap.value),
      #[cfg(feature = "native-session")]
      Role::Reader => self.contain_fault(role, Vector(trap.reason), trap.value),
    }
  }

  fn timer_trap(&mut self, role: Role) -> Result<(), Error> {
    let Ok(()) = timer::LocalInterruptTimer::run(timer::tick());

    #[cfg(feature = "native-ipc-benchmark")]
    match &mut self.experiment {
      Experiment::Benchmark(batch) => {
        let Ok(()) = batch.observe_preemption(role, self.client.status);
      }
      Experiment::Smoke => {}
    }

    let Ok(slot) = self.channel.slot();
    let Ok(waiting) = self.client.status.waiting();
    let instruction = self.server.task.context.instruction;

    match (role, self.stall_instructions.contains(&instruction)) {
      (Role::Server, true) => {
        let Ok(()) = self.observations.worker_progress.preempt(slot, waiting);
      }
      _ => {}
    }

    Ok(())
  }

  fn syscall(&mut self, role: Role) -> Result<(), Error> {
    let Ok(task) = self.task(role);
    let Registers {
      rax: number,
      rdi: handle,
      rsi: identifier,
      rdx: operation,
      rcx: value,
      ..
    } = task.context.registers;

    #[cfg(feature = "native-ipc-benchmark")]
    match self.experiment {
      Experiment::Smoke => {}
      Experiment::Benchmark(_) => {
        let Ok(parsed) = benchmark::Command::decode(number);

        match parsed {
          Some(command) => {
            return self.benchmark_syscall(
              role,
              command,
              benchmark::Echo {
                identifier: RequestIdentifier(identifier),
                value,
              },
            );
          }
          None => {}
        }
      }
    }

    let Ok(caller) = self.caller(role);
    let Ok(command) = decode(
      caller,
      Arguments {
        number,
        handle,
        identifier,
        operation,
        value,
      },
    );

    self.execute(role, command)
  }

  fn caller(&mut self, role: Role) -> Result<Caller, Never> {
    let Ok(calling_task) = self.task(role);
    let Ok(channel) = calling_task.endpoint.wire_number();
    let Ok(publication) = self.server.publication.wire_number();
    let caller = match role {
      Role::Client => return self.client_caller(channel),
      Role::Server => Caller::Server {
        channel,
        publication,
      },
      Role::Worker => Caller::Worker,
      #[cfg(feature = "native-session")]
      Role::Reader => Caller::Client { channel },
    };

    Ok(caller)
  }

  fn client_caller(&self, channel: u64) -> Result<Caller, Never> {
    match self.server.restart_grant {
      Some(grant) => {
        let Ok(service) = grant.wire_number();
        Ok(Caller::Supervisor { channel, service })
      }
      None => Ok(Caller::Client { channel }),
    }
  }

  fn execute(&mut self, role: Role, command: Command) -> Result<(), Error> {
    match command {
      Command::Exit(status) => self.exit_with_status(role, status),
      Command::Heartbeat => {
        let Ok(()) = self.heartbeat();
        Ok(())
      }
      Command::Client(request) => self.route_client(role, request),
      Command::Server(request) => self.server_syscall(request),
      Command::Rejected => {
        let Ok(rejected) = self.task(role);
        rejected.context.registers.rax = programs::REJECTED;
        Ok(())
      }
    }
  }

  fn route_client(&mut self, role: Role, request: Client) -> Result<(), Error> {
    match role {
      Role::Client => self.client_syscall(request),
      #[cfg(feature = "native-session")]
      Role::Reader => self.reader_request(request),
      Role::Server | Role::Worker => Err(Error::Transport),
    }
  }

  fn exit_with_status(&mut self, role: Role, status: u64) -> Result<(), Error> {
    self.end_task(role)?;

    match status {
      0 => {}
      1.. => {
        let Ok(()) = self.report_failure(Error::UserExit { role, status });
      }
    }

    Ok(())
  }

  fn client_syscall(&mut self, request: Client) -> Result<(), Error> {
    match request {
      Client::Restart => self.request_restart(),
      Client::Call(packet) | Client::Submit(packet) => self.send_request(request, packet),
      Client::Cancel(identifier) => self.cancel(identifier),
      Client::Take(identifier) => {
        self.client.context.registers.rax = programs::REJECTED;
        self.take(identifier)
      }
    }
  }

  #[cfg(feature = "native-session")]
  fn review(&mut self, packet: Packet) -> Result<Option<u64>, Error> {
    let installed = match &mut self.parent.installed {
      Some(installed) => installed,
      None => return Ok(None),
    };
    let Ok(submission) = self.channel.review(packet);
    Self::review_submission(installed, submission, &mut self.observations)
  }

  #[cfg(feature = "native-session")]
  fn review_submission(
    installed: &mut session::Installed,
    submission: Submission,
    observations: &mut Observations,
  ) -> Result<Option<u64>, Error> {
    match submission {
      Submission::Invalid => Ok(Some(programs::REJECTED)),
      Submission::Message => Ok(None),
      Submission::Document(request) => {
        let admission = installed.authorize(request)?;

        Self::submission_status(admission, request.access, observations)
      }
    }
  }

  #[cfg(feature = "native-session")]
  fn submission_status(
    admission: session::Admission,
    access: Access,
    observations: &mut Observations,
  ) -> Result<Option<u64>, Error> {
    match admission {
      session::Admission::Allowed => Ok(None),
      session::Admission::Denied => {
        observations.denied = Some(access);
        Ok(Some(programs::DOCUMENT_DENIED))
      }
    }
  }

  fn send_request(&mut self, request: Client, packet: Packet) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    let reviewed = self.review(packet)?;

    #[cfg(feature = "native-session")]
    match reviewed {
      Some(status) => {
        self.client.context.registers.rax = status;
        return Ok(());
      }
      None => {}
    }

    #[cfg(feature = "native-session")]
    match (
      &self.parent.installed,
      request,
      packet.operation,
      packet.value,
    ) {
      (Some(_), Client::Call(_), None, programs::OPEN_DOCUMENT) => {
        return self.queue_read(packet);
      }
      _ => {}
    }

    self.deliver_to_client(request, packet)
  }

  #[cfg(feature = "native-session")]
  fn queue_read(&mut self, packet: Packet) -> Result<(), Error> {
    let status = self.submit(packet, None)?;

    match status {
      programs::OK => self.admit_read(packet),
      _ => {
        self.client.context.registers.rax = status;
        Ok(())
      }
    }
  }

  #[cfg(feature = "native-session")]
  fn admit_read(&mut self, packet: Packet) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();
    let installed = self.parent.installed.as_mut().ok_or(Error::Transport)?;

    let admission = installed.queued_read(slot)?;

    match admission {
      session::Admission::Allowed => {
        self.client.status = Status::WaitingForReply(packet.identifier);
        Ok(())
      }
      session::Admission::Denied => self.revoke_read(packet),
    }
  }

  #[cfg(feature = "native-session")]
  fn revoke_read(&mut self, packet: Packet) -> Result<(), Error> {
    self.cancel(packet.identifier)?;
    self.confirm_cancellation(packet)?;
    self.observations.denied = Some(Access::Read);
    let Ok(()) = self.client.receive_result(ReplyRegisters {
      status: programs::DOCUMENT_DENIED,
      value: 0,
    });
    let Ok(()) = self.trace(packet.identifier, None, "queued read revoked once");
    Ok(())
  }

  #[cfg(feature = "native-session")]
  fn confirm_cancellation(&mut self, packet: Packet) -> Result<(), Error> {
    let taken = self.channel.take(packet.identifier)?;
    let receipt = taken.ok_or(Error::Accounting)?;
    let duplicate = self.channel.take(packet.identifier)?;
    ((receipt.packet, receipt.outcome, duplicate) == (packet, Outcome::Cancelled, None))
      .then_some(())
      .ok_or(Error::Accounting)
  }

  fn deliver_to_client(&mut self, request: Client, packet: Packet) -> Result<(), Error> {
    let waiting = match (
      request,
      self.channel_path,
      self.server.task.status,
      packet.operation,
    ) {
      (Client::Call(_), ChannelPath::Direct, Status::WaitingForRequest, None) => {
        let Ok(server) = self.server.task.endpoint();
        Some(server)
      }
      _ => None,
    };
    let status = self.submit(packet, waiting)?;

    match (request, status) {
      (Client::Call(_), programs::OK) => {
        self.client.status = Status::WaitingForReply(packet.identifier);
      }
      _ => self.client.context.registers.rax = status,
    }

    Ok(())
  }

  fn cancel(&mut self, identifier: RequestIdentifier) -> Result<(), Error> {
    let Ok(server) = self.server.task.endpoint();
    let effect = self
      .channel
      .end(&mut self.kernel, server, Event::Cancel(identifier))?;
    let status = self.refund(effect, "refunded a request credit after cancellation")?;
    self.client.context.registers.rax = status;
    Ok(())
  }

  fn submit(&mut self, packet: Packet, waiting: Option<ChannelHandle>) -> Result<u64, Error> {
    let Ok(client) = self.client.endpoint();

    match self
      .channel
      .submit(&mut self.kernel, client, packet, waiting)
    {
      Ok(Some(delivery)) => {
        self.observations.reserved = self.observations.reserved.within_limits_add(1);
        let Ok(()) = self.trace(packet.identifier, packet.operation, "accepted");

        match delivery {
          Delivery::Direct => {
            #[cfg(feature = "native-ipc-benchmark")]
            {
              self.observations.direct_requests =
                self.observations.direct_requests.within_limits_add(1);
            }

            let Ok(()) = self.deliver_request(packet);
          }
          Delivery::Queued => {}
        }

        Ok(programs::OK)
      }
      Ok(None)
      | Err(Error::Handle(
        HandleError::PeerClosed
        | HandleError::ChannelFull
        | HandleError::OverBudget
        | HandleError::NoResources,
      )) => Ok(programs::REJECTED),
      Err(error) => Err(error),
    }
  }

  fn server_syscall(&mut self, request: Server) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();

    match request {
      Server::Receive => self.receive(),
      Server::Commit(identifier) => self.commit(identifier),
      Server::ReadDocument(identifier) => self.read_document(slot, identifier),
      Server::RequestLive(identifier) => {
        let Ok(received) = received_request(slot, identifier);
        self.server.task.context.registers.rax = received
          .as_ref()
          .map_or(programs::REJECTED, |_| programs::OK);
        Ok(())
      }
      Server::Reply { .. } | Server::ReplyAndReceive { .. } => self.server_reply(request, slot),
    }
  }

  fn server_reply(&mut self, request: Server, slot: Slot) -> Result<(), Error> {
    let (identifier, value, receive) = match request {
      Server::Reply { identifier, value } => (identifier, value, None),
      Server::ReplyAndReceive { identifier, value } => (identifier, value, Some(())),
      Server::Receive | Server::Commit(_) | Server::ReadDocument(_) | Server::RequestLive(_) => {
        return Err(Error::Transport);
      }
    };
    let result = self.reply(identifier, value, slot)?;
    self.after_reply(result, receive)
  }

  fn after_reply(&mut self, result: u64, receive: Option<()>) -> Result<(), Error> {
    match (result, receive) {
      (programs::OK, Some(())) => self.server.task.status = Status::WaitingForRequest,
      _ => self.server.task.context.registers.rax = result,
    }

    Ok(())
  }

  fn contain_fault(
    &mut self,
    role: Role,
    Vector(vector): Vector,
    code: u64,
  ) -> Result<(), Error> {
    self.end_task(role)?;
    let Ok(()) = self.report_failure(Error::UserFault { role, vector, code });

    Ok(())
  }

  fn report_failure(&mut self, failure: Error) -> Result<(), Never> {
    let _written = writeln!(
      Serial,
      "console-kernel: contained task failure: {failure}\r"
    );

    let _first_failure = self.task_failure.get_or_insert(failure);

    Ok(())
  }

  fn reply(
    &mut self,
    identifier: RequestIdentifier,
    value: u64,
    slot: Slot,
  ) -> Result<u64, Error> {
    let Ok(received) = received_request(slot, identifier);
    let operation = match received {
      Some(Packet {
        operation: Some(operation),
        value: contents,
        ..
      }) => {
        let published = self.parent.published(&mut self.kernel)?;
        let requested = Document {
          operation,
          bytes: contents.to_le_bytes(),
        };

        match (Equality::from(published == Some(requested)), value) {
          (Equality::Equal, REVISION) => Some(operation),
          _unexpected => return Ok(programs::REJECTED),
        }
      }
      Some(Packet {
        operation: None, ..
      })
      | None => None,
    };
    self.forward_reply(identifier, value, operation)
  }

  fn forward_reply(
    &mut self,
    identifier: RequestIdentifier,
    value: u64,
    operation: Option<OperationIdentifier>,
  ) -> Result<u64, Error> {
    let reply = self.route_reply(identifier, value, operation)?;

    match (&reply, identifier) {
      (None, RequestIdentifier(2)) => {
        self.observations.rejected_cancelled_reply = self
          .observations
          .rejected_cancelled_reply
          .within_limits_add(1);
        let Ok(()) = self.trace(identifier, operation, "rejected late reply");
      }
      _unrelated => {}
    }

    self.settle_reply(identifier, reply)
  }

  fn route_reply(
    &mut self,
    identifier: RequestIdentifier,
    value: u64,
    operation: Option<OperationIdentifier>,
  ) -> Result<Option<(interprocess_communication::Effect, Delivery)>, Error> {
    let Ok(server) = self.server.task.endpoint();
    let Ok(client) = self.client.endpoint();
    let target = match (self.channel_path, self.client.status, operation) {
      (ChannelPath::Direct, Status::WaitingForReply(waiting), None) => {
        match Equality::from(waiting == identifier) {
          Equality::Equal => ReplyTarget::Waiting(client),
          Equality::Unequal => ReplyTarget::Deferred(client),
        }
      }
      _ => ReplyTarget::Deferred(client),
    };
    let reply = self.channel.reply(
      &mut self.kernel,
      server,
      target,
      Packet {
        identifier,
        operation,
        value,
      },
    )?;
    Ok(reply)
  }

  fn settle_reply(
    &mut self,
    identifier: RequestIdentifier,
    reply: Option<(interprocess_communication::Effect, Delivery)>,
  ) -> Result<u64, Error> {
    let status = self.refund(
      reply.as_ref().map(|(effect, _)| *effect),
      "refunded a request credit after reply",
    )?;

    match reply {
      Some((_, Delivery::Direct)) => {
        #[cfg(feature = "native-ipc-benchmark")]
        {
          self.observations.direct_replies =
            self.observations.direct_replies.within_limits_add(1);
        }

        self.take(identifier)?;
      }
      None | Some((_, Delivery::Queued)) => {}
    }

    Ok(status)
  }

  fn receive(&mut self) -> Result<(), Error> {
    let Ok(server) = self.server.task.endpoint();
    let delivery = self.channel.receive(&mut self.kernel, server)?;

    match delivery {
      Receive::Arrived(packet) => {
        let Ok(()) = self.deliver_request(packet);
      }
      Receive::Closed => {
        let Ok(()) = self.server.task.receive_result(ReplyRegisters {
          status: programs::PEER_EXITED,
          value: 0,
        });
      }
      Receive::Wait => self.server.task.status = Status::WaitingForRequest,
    }

    Ok(())
  }

  fn deliver_request(&mut self, packet: Packet) -> Result<(), Never> {
    let Ok(()) = self.server.task.receive_result(ReplyRegisters {
      status: programs::OK,
      value: packet.identifier.0,
    });
    let operation = match packet.operation {
      Some(operation) => {
        let Ok(number) = operation.wire_number();
        number
      }
      None => 0,
    };
    self.server.task.context.registers.rcx = operation;
    self.server.task.context.registers.rsi = packet.value;
    let Ok(()) = self.trace(packet.identifier, packet.operation, "received");

    Ok(())
  }

  fn take(&mut self, identifier: RequestIdentifier) -> Result<(), Error> {
    let taken = self.channel.take(identifier)?;
    let receipt = match taken {
      None => return Ok(()),
      Some(receipt) => receipt,
    };
    self.deliver_reply(identifier, receipt)
  }

  fn deliver_reply(
    &mut self,
    identifier: RequestIdentifier,
    receipt: interprocess_communication::Receipt,
  ) -> Result<(), Error> {
    let (status, value, event) = match (receipt.outcome, receipt.packet.operation) {
      (Outcome::Reply(value), Some(_)) => (
        programs::OK,
        value,
        "returned the saved revision to the client",
      ),
      (Outcome::Reply(value), None) => (programs::OK, value, "returned the reply to the client"),
      (Outcome::Cancelled, _) => (
        programs::CANCELLED,
        0,
        "returned cancellation to the client",
      ),
      (Outcome::PeerExited, _) => (programs::PEER_EXITED, 0, "returned peer exit to the client"),
    };
    let Ok(()) = self.client.receive_result(ReplyRegisters { status, value });
    let Ok(()) = self.trace(identifier, receipt.packet.operation, event);

    Ok(())
  }

  fn wake_waiters(&mut self) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();

    match (self.server.task.status, slot, self.client.status) {
      (Status::WaitingForRequest, Slot::Queued(_), _)
      | (Status::WaitingForRequest, _, Status::Exited) => self.receive()?,
      _ => {}
    }

    self.wake_reply(slot)
  }

  fn wake_reply(&mut self, slot: Slot) -> Result<(), Error> {
    match (self.client.status, slot) {
      (Status::WaitingForReply(identifier), Slot::Ready(receipt)) => {
        match Equality::from(identifier == receipt.packet.identifier) {
          Equality::Equal => self.take(identifier)?,
          Equality::Unequal => {}
        }
      }
      _ => {}
    }

    Ok(())
  }

  fn refund(
    &mut self,
    effect: Option<interprocess_communication::Effect>,
    reason: &'static str,
  ) -> Result<u64, Error> {
    match effect {
      Some(interprocess_communication::Effect::Refunded { receipt, .. }) => {
        #[cfg(feature = "native-session")]
        match &mut self.parent.installed {
          Some(installed) => {
            let Ok(()) = installed.clear_request();
          }
          None => {}
        }

        self.observations.refunded = self.observations.refunded.within_limits_add(1);
        let Ok(()) = self.trace(receipt.packet.identifier, receipt.packet.operation, reason);
        Ok(programs::OK)
      }
      None => Ok(programs::REJECTED),
      Some(
        interprocess_communication::Effect::Reserved
        | interprocess_communication::Effect::Received
        | interprocess_communication::Effect::Claimed(_),
      ) => Err(Error::Accounting),
    }
  }

  fn trace(
    &self,
    identifier: RequestIdentifier,
    operation: Option<OperationIdentifier>,
    event: &str,
  ) -> Result<(), Never> {
    match self.experiment {
      Experiment::Smoke => trace(identifier, operation, event),
      #[cfg(feature = "native-ipc-benchmark")]
      Experiment::Benchmark(_) => Ok(()),
    }
  }
}

fn launch_tasks<'space>(
  memory: &'space mut Reserved,
  experiment: Experiment,
  mut kernel: Kernel,
  parent: Parent,
) -> Result<Runtime<'space>, Error> {
  let root = parent.process;
  #[cfg(feature = "native-ipc-benchmark")]
  let Ok(ring_frame) = memory.prepare_benchmark_ring();
  let [server_space, client_space, worker_space] = &mut memory.scheduled;
  let Ok((client_program, server_program, worker_program, channel_path)) =
    task_programs(&experiment);
  let (client, worker) = launch_clients(
    &mut kernel,
    &parent,
    root,
    (client_space, worker_space),
    (client_program, worker_program),
  )?;
  let server = Service::start(&mut kernel, &parent, server_space, server_program, 0)?;
  let (first, stall_instructions) = first_task()?;
  let Ok(selector) = RoundRobin::starting_at(first);
  #[cfg(feature = "native-session")]
  let reader = reader::Reader::start(&mut kernel, &parent, &mut memory.reader)?;
  let mut runtime = Runtime {
    #[cfg(feature = "native-session")]
    reader,
    kernel,
    parent,
    channel: Channel::EMPTY,
    channel_path,
    experiment,
    client,
    server,
    worker,
    server_space,
    stall_instructions,
    selector,
    finished: Completions::Waiting,
    observations: Observations::default(),
    task_failure: None,
  };
  #[cfg(not(feature = "native-ipc-benchmark"))]
  runtime.connect()?;
  #[cfg(feature = "native-ipc-benchmark")]
  connect_benchmark(ring_frame, client_space, &mut runtime)?;
  Ok(runtime)
}

fn launch_clients(
  kernel: &mut Kernel,
  parent: &Parent,
  root: ProcessId,
  (client_space, worker_space): (&mut AddressSpace, &mut AddressSpace),
  (client_program, worker_program): (Program, Program),
) -> Result<(Task, Task), Error> {
  let client_process = spawn(kernel, root, parent.client_job)?;
  let worker_process = spawn(kernel, root, parent.worker_job)?;
  let Ok(initial) = parent.initial();
  let revision = initial.map_or(0, |_| REVISION);
  let client = Task::start(
    kernel,
    client_process,
    client_space,
    client_program,
    revision,
  )?;
  let worker = Task::start(kernel, worker_process, worker_space, worker_program, 0)?;
  kernel.close(worker.process.id, worker.bootstrap)?;
  Ok((client, worker))
}

fn first_task() -> Result<(RunSlot, Range<u64>), Error> {
  let first = Role::Server.slot()?;
  let stall_instructions = programs::stall_instructions()?;
  Ok((first, stall_instructions))
}

#[cfg(feature = "native-ipc-benchmark")]
fn connect_benchmark(
  ring_frame: u64,
  client_space: &mut AddressSpace,
  runtime: &mut Runtime<'_>,
) -> Result<(), Error> {
  runtime.connect()?;

  match &runtime.experiment {
    Experiment::Smoke => {}
    Experiment::Benchmark(batch) => {
      batch.prepare_tasks(
        (&mut runtime.client, &mut runtime.server.task),
        (client_space, runtime.server_space),
        ring_frame,
      )?;
    }
  }

  Ok(())
}

impl Runtime<'_> {
  fn heartbeat(&mut self) -> Result<(), Never> {
    let Ok(slot) = self.channel.slot();
    let response = match (self.server.task.status, self.client.status) {
      #[cfg(feature = "native-session")]
      (Status::WaitingForReader, _) => programs::STOP,
      (_, Status::Exited) => programs::STOP,
      (_, client) => {
        let Ok(waiting) = client.waiting();
        let Ok(step) = self.observations.worker_progress.heartbeat(slot, waiting);
        let Ok(response) = self.worker_response(step);
        response
      }
    };
    self.worker.context.registers.rax = response;
    Ok(())
  }

  fn worker_response(&mut self, step: progress::Step) -> Result<u64, Never> {
    match step {
      progress::Step::Continue => Ok(programs::OK),
      progress::Step::Finish => {
        let Ok(()) = trace(
          RequestIdentifier(1),
          None,
          "third ring-3 task ran three times while the server stalled and the client slept",
        );

        #[cfg(feature = "native-session")]
        {
          self.worker.status = Status::WaitingForCommit;
          Ok(programs::OK)
        }

        #[cfg(not(feature = "native-session"))]
        Ok(programs::STOP)
      }
    }
  }

  fn read_document(&mut self, slot: Slot, identifier: RequestIdentifier) -> Result<(), Error> {
    let Ok(received) = received_request(slot, identifier);
    let task = &mut self.server.task;

    match received {
      Some(Packet {
        operation: None,
        value: programs::OPEN_DOCUMENT,
        ..
      }) => {}
      Some(Packet { .. }) | None => {
        task.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
    }

    #[cfg(feature = "native-session")]
    match self.parent.claim(slot, Access::Read) {
      Ok(()) => {}
      Err(_denied) => {
        task.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
    }

    self.return_document(identifier)
  }

  fn return_document(&mut self, identifier: RequestIdentifier) -> Result<(), Error> {
    let task = &mut self.server.task;
    let store = read_store(&mut self.kernel, task.process.id, self.server.publication)?;
    let Ok(published) = store.published();
    let (status, value) = match published {
      Some(document) => (programs::OK, u64::from_le_bytes(document.bytes)),
      None => (programs::MISSING, 0),
    };
    let Ok(()) = task.receive_result(ReplyRegisters { status, value });
    let Ok(()) = trace(
      identifier,
      None,
      "opened the document through the storage grant",
    );
    Ok(())
  }

  fn commit(&mut self, identifier: RequestIdentifier) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();
    let Ok(received) = received_request(slot, identifier);
    let (operation, bytes) = match received {
      Some(Packet {
        operation: Some(operation),
        value,
        ..
      }) => (operation, value.to_le_bytes()),
      Some(Packet {
        operation: None, ..
      })
      | None => {
        self.server.task.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
    };

    #[cfg(feature = "native-session")]
    match self.parent.claim(slot, Access::Write) {
      Ok(()) => {}
      Err(_denied) => {
        self.server.task.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
    }

    self.commit_reviewed(identifier, Document { operation, bytes })
  }

  fn commit_reviewed(
    &mut self,
    identifier: RequestIdentifier,
    request: Document,
  ) -> Result<(), Error> {
    let operation = request.operation;
    let commit = self.publish(request)?;
    let Ok(()) = self.report_commit(identifier, operation, commit);
    #[cfg(feature = "native-session")]
    self.hold_commit(identifier)?;
    Ok(())
  }

  fn report_commit(
    &mut self,
    identifier: RequestIdentifier,
    operation: OperationIdentifier,
    commit: Commit,
  ) -> Result<(), Never> {
    match commit {
      Commit::Published => {
        self.observations.published = self.observations.published.within_limits_add(1);
        let Ok(()) = trace(
          identifier,
          Some(operation),
          "published document and receipt",
        );
      }
      Commit::Recovered => {
        self.observations.recovered = self.observations.recovered.within_limits_add(1);
        let Ok(()) = trace(
          identifier,
          Some(operation),
          "recovered the existing publication receipt",
        );
      }
      Commit::Conflict => {
        self.server.task.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
    }

    let Ok(()) = self.server.task.receive_result(ReplyRegisters {
      status: programs::OK,
      value: REVISION,
    });

    Ok(())
  }

  fn publish(&mut self, request: Document) -> Result<Commit, Error> {
    let process = self.server.task.process.id;
    let handle = self.server.publication;
    let mut store = read_store(&mut self.kernel, process, handle)?;
    let Ok(commit) = store.commit(request);

    match commit {
      Commit::Published => self.write_record(request, &store).map(|()| commit),
      Commit::Recovered => self.parent.verify_record().map(|()| commit),
      Commit::Conflict => Ok(commit),
    }
  }

  fn write_record(&mut self, request: Document, store: &Store) -> Result<(), Error> {
    let process = self.server.task.process.id;
    let storage = self.kernel.write_memory(process, self.server.publication)?;
    let destination = <&mut [u8; 16]>::try_from(storage)
      .map_err(|_| Error::Experiment(ExperimentError::Publication))?;
    let Ok(record) = store.record();

    #[cfg(feature = "native-session")]
    match &mut self.parent.installed {
      Some(installed) => installed.publish(request, store)?,
      None => {}
    }

    #[cfg(not(feature = "native-session"))]
    let _unused = request;
    *destination = record;
    Ok(())
  }

  fn request_restart(&mut self) -> Result<(), Error> {
    let grant = self.server.restart_grant.ok_or(Error::Transport)?;

    match self.kernel.kill(self.client.process.id, grant) {
      Ok(()) => {}
      Err(HandleError::BadHandle | HandleError::AccessDenied(_)) => {
        self.client.context.registers.rax = programs::REJECTED;
        return Ok(());
      }
      Err(error) => return Err(Error::Handle(error)),
    }

    self.replace_storage(Replacement::Requested)?;
    self.observations.requested_restarts =
      self.observations.requested_restarts.within_limits_add(1);
    self.client.context.registers.rax = programs::OK;

    Ok(())
  }

  fn restart_storage(&mut self, trap: Trap) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();
    let can_restart = (self.observations.fault_restarts < FAULT_RESTART_LIMIT).then_some(());
    let packet = match (slot, can_restart) {
      (
        Slot::Received(
          packet @ Packet {
            operation: Some(_), ..
          },
        ),
        Some(()),
      ) => packet,
      _ => {
        return self.contain_fault(Role::Server, Vector(trap.reason), trap.value);
      }
    };

    self.recover_request(packet)
  }

  fn recover_request(&mut self, packet: Packet) -> Result<(), Error> {
    let published = self.parent.published(&mut self.kernel)?;
    let status = published.as_ref().map_or(
      "storage service faulted before publication",
      |_| "storage service faulted after publication and before reply",
    );
    let Ok(()) = trace(packet.identifier, packet.operation, status);
    self.kernel.exit(self.server.task.process.id)?;
    self.observations.fault_restarts = self.observations.fault_restarts.within_limits_add(1);
    self.replace_storage(Replacement::Fault)?;
    #[cfg(feature = "native-session")]
    self.reject_retired_reply(packet)?;
    Ok(())
  }

  fn replace_storage(&mut self, reason: Replacement) -> Result<(), Error> {
    self.close_task(Role::Server)?;
    self.retire_service()?;
    self.parent.replace(reason)?;
    self.reconnect()
  }

  fn reconnect(&mut self) -> Result<(), Error> {
    let generation = self
      .server
      .generation
      .checked_add(1)
      .ok_or(Error::Accounting)?;
    self
      .kernel
      .close(self.client.process.id, self.client.endpoint)?;
    let replacement = Service::start(
      &mut self.kernel,
      &self.parent,
      self.server_space,
      Program::SERVER,
      generation,
    )?;
    self.server = replacement;
    self.connect()?;
    let _written = writeln!(
      Serial,
      "console-kernel: storage service generation {generation} started as {:?}\r",
      self.server.task.process.id
    );

    Ok(())
  }

  fn end_task(&mut self, role: Role) -> Result<(), Error> {
    match role {
      Role::Client => self.end_client(),
      Role::Server => {
        self.exit_task(role)?;
        self.retire_service()
      }
      Role::Worker => self.end_worker(),
      #[cfg(feature = "native-session")]
      Role::Reader => self.end_reader(),
    }
  }

  fn end_worker(&mut self) -> Result<(), Error> {
    self.exit_task(Role::Worker)?;
    self.record_completion(pair::Slot::Second)
  }

  fn end_client(&mut self) -> Result<(), Error> {
    self.disconnect_client()?;
    self.exit_task(Role::Client)?;
    self.retire_client()
  }

  fn disconnect_client(&mut self) -> Result<(), Error> {
    let Ok(server) = self.server.task.endpoint();
    let effect = self
      .channel
      .end(&mut self.kernel, server, Event::ClientExit)?;
    let _status = self.refund(effect, "refunded a request credit after client exit")?;
    Ok(())
  }

  fn exit_task(&mut self, role: Role) -> Result<(), Error> {
    let Ok(task) = self.task(role);
    let process = task.process;
    self.kernel.exit(process.id)?;
    self.close_task(role)
  }

  fn close_task(&mut self, role: Role) -> Result<(), Error> {
    let Ok(task) = self.task(role);
    let process = task.process;
    self.kernel.close(self.parent.process, process.channel)?;
    self.kernel.close(self.parent.process, process.process)?;
    let Ok(exiting) = self.task(role);
    exiting.status = Status::Exited;
    Ok(())
  }

  #[cfg(feature = "native-session")]
  fn end_reader(&mut self) -> Result<(), Error> {
    self.exit_task(Role::Reader)?;
    self.release_commit()
  }

  #[cfg(feature = "native-session")]
  fn retire_waiting_reader(&mut self) -> Result<(), Error> {
    match self.reader.task.status {
      Status::WaitingForCommit => {
        self.end_reader()?;
        self.worker.status = Status::Runnable;
        self.worker.context.registers.rax = programs::STOP;
      }
      Status::Runnable
      | Status::WaitingForReader
      | Status::WaitingForReply(_)
      | Status::WaitingForRequest
      | Status::Exited => {}
      #[cfg(feature = "native-ipc-benchmark")]
      Status::WaitingForHandoff => {}
    }

    Ok(())
  }

  fn retire_client(&mut self) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    self.retire_waiting_reader()?;

    #[cfg(feature = "native-session")]
    match &mut self.parent.installed {
      Some(installed) => installed.end_client()?,
      None => {}
    }

    self.server.restart_grant = None;
    self.record_completion(pair::Slot::First)
  }

  fn record_completion(&mut self, slot: pair::Slot) -> Result<(), Error> {
    let finished = self.finished.record(slot).map_err(|_| Error::Accounting)?;
    self.finished = finished;
    Ok(())
  }

  fn retire_service(&mut self) -> Result<(), Error> {
    match self.server.restart_grant.take() {
      Some(grant) => self.kernel.close(self.client.process.id, grant)?,
      None => {}
    }

    let Ok(server) = self.server.task.endpoint();
    let effect = self
      .channel
      .end(&mut self.kernel, server, Event::ServerExit)?;
    let _status = self.refund(effect, "refunded a request credit after server exit")?;
    Ok(())
  }

  fn finish(&mut self) -> Result<(), Error> {
    match self.task_failure.take() {
      Some(failure) => return Err(failure),
      None => {}
    }

    #[cfg(feature = "native-ipc-benchmark")]
    match &self.experiment {
      Experiment::Smoke => {}
      Experiment::Benchmark(batch) => {
        batch.finish(
          &self.channel,
          &self.observations,
          self.finished,
          self.server.task.status,
        )?;
        return self.parent.release(&mut self.kernel);
      }
    }

    self.finish_smoke()
  }

  #[cfg(feature = "native-session")]
  fn check_denied(&self) -> Result<(), Error> {
    let Ok(reserved) = self.channel.reserved();
    let seen = &self.observations;
    ((
      self.finished,
      self.server.task.status,
      reserved,
      seen.refunded,
    ) == (Completions::Both, Status::Exited, 0, seen.reserved))
      .then_some(())
      .ok_or(Error::Accounting)
  }

  #[cfg(feature = "native-session")]
  fn finish_denied(&mut self, access: Access) -> Result<(), Error> {
    self.check_denied()?;
    let _summary = self.parent.close_service(&mut self.kernel)?;
    self.parent.release(&mut self.kernel)?;
    let _written = writeln!(
      Serial,
      "console-kernel: editor {access:?} denied, channel settled\r"
    );
    Ok(())
  }

  fn finish_smoke(&mut self) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    match self.observations.denied {
      Some(access) => return self.finish_denied(access),
      None => {}
    }

    self.finish_approved()
  }

  fn finish_approved(&mut self) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    self.reader.check()?;
    self.check_accounting()?;
    self.check_publication()?;
    let summary = self.parent.close_service(&mut self.kernel)?;
    self.parent.release(&mut self.kernel)?;
    let _written = writeln!(Serial, "console-kernel: {summary}\r");

    Ok(())
  }

  fn check_accounting(&self) -> Result<(), Error> {
    match (
      self.finished,
      self.server.task.status,
      self.observations.worker_progress,
    ) {
      (Completions::Both, Status::Exited, progress::Progress::Complete) => {}
      _ => return Err(Error::Quiescent),
    }

    let Ok(reserved) = self.channel.reserved();

    match (
      reserved,
      self.observations.reserved,
      self.observations.refunded,
      self.observations.rejected_cancelled_reply,
    ) {
      (0, 8, 8, 1) => {}
      _ => return Err(Error::Accounting),
    }

    Ok(())
  }

  fn check_publication(&mut self) -> Result<(), Error> {
    let Ok(save) = OperationIdentifier::from_wire(programs::SAVE_OPERATION);
    let expected = save.map(|operation| Document {
      operation,
      bytes: programs::DOCUMENT_BYTES,
    });
    let published = self.parent.published(&mut self.kernel)?;
    let Ok(initial) = self.parent.initial();

    match (
      initial,
      (published == expected).then_some(()),
      self.observations.published,
      self.observations.recovered,
      self.observations.fault_restarts,
      self.observations.requested_restarts,
      self.server.generation,
    ) {
      (None, Some(()), 1, 2, FAULT_RESTART_LIMIT, 3, 5)
      | (Some(_), Some(()), 0, 3, FAULT_RESTART_LIMIT, 3, 5) => {}
      _ => return Err(Error::Experiment(ExperimentError::Publication)),
    }

    Ok(())
  }
}

fn received_request(slot: Slot, identifier: RequestIdentifier) -> Result<Option<Packet>, Never> {
  Ok(match slot {
    Slot::Received(packet) => (packet.identifier == identifier).then_some(packet),
    Slot::Free | Slot::Queued(_) | Slot::Ready(_) => None,
  })
}

impl Parent {
  #[cfg(feature = "native-session")]
  fn claim(&mut self, slot: Slot, access: Access) -> Result<(), console_kernel::programs::Fault> {
    match &mut self.installed {
      Some(installed) => installed.claim(slot, access),
      None => Err(console_kernel::programs::Fault::Denied),
    }
  }

  fn boot(experiment: &Experiment) -> Result<(Kernel, Self), Error> {
    let backing = boot_kernel()?;
    let Boot {
      mut kernel,
      root,
      root_job,
      executable_resource,
    } = backing;
    let reserved = Self::reserve(&mut kernel, root, root_job)?;

    #[cfg(feature = "native-session")]
    let parent = match experiment {
      Experiment::Smoke => {
        let installed =
          session::Installed::open(&mut kernel, root, executable_resource, reserved.document)?;
        Self {
          installed: Some(installed),
          ..reserved
        }
      }
      #[cfg(feature = "native-ipc-benchmark")]
      Experiment::Benchmark(_) => reserved,
    };
    #[cfg(not(feature = "native-session"))]
    let parent = {
      let _unused = (experiment, executable_resource);
      reserved
    };

    Ok((kernel, parent))
  }

  fn initial(&self) -> Result<Option<Document>, Never> {
    #[cfg(feature = "native-session")]
    match &self.installed {
      Some(installed) => return installed.initial(),
      None => {}
    }

    Ok(None)
  }

  fn verify_record(&mut self) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    match &mut self.installed {
      Some(installed) => return installed.verify_record(),
      None => {}
    }

    Ok(())
  }

  fn replace(&mut self, reason: Replacement) -> Result<(), Error> {
    #[cfg(feature = "native-session")]
    match &mut self.installed {
      Some(installed) => {
        let exit = match reason {
          Replacement::Requested => console_kernel::programs::Exit::Cancelled,
          Replacement::Fault => console_kernel::programs::Exit::Failed,
        };
        return installed.replace(exit);
      }
      None => {}
    }

    #[cfg(not(feature = "native-session"))]
    let _unused = reason;
    Ok(())
  }

  fn close_service(&mut self, kernel: &mut Kernel) -> Result<&'static str, Error> {
    #[cfg(feature = "native-session")]
    match &mut self.installed {
      Some(installed) => {
        installed.finish(kernel, self.process)?;
        let Ok(initial) = installed.initial();
        return Ok(initial.map_or(
          "supervised storage flushed revision 1 and refunded eight credits",
          |_| "supervised storage reopened revision 1 and refunded eight credits",
        ));
      }
      None => {}
    }

    #[cfg(not(feature = "native-session"))]
    let _unused = kernel;
    Ok(
      "native task scheduling and interprocess communication settled eight requests, refunded eight credits and published one document",
    )
  }

  fn load(
    &self,
    kernel: &mut Kernel,
    space: &mut AddressSpace,
    program: Program,
    generation: u64,
  ) -> Result<Task, Error> {
    let process = spawn(kernel, self.process, self.service_job)?;

    #[cfg(feature = "native-session")]
    match &self.installed {
      Some(installed) => {
        let bootstrap = Task::bootstrap(kernel, process)?;
        let root = installed.load(kernel, self.process, process, space)?;
        let Ok(context) = Context::initial(generation);
        return Task::loaded(bootstrap, process, root, context);
      }
      None => {}
    }

    Task::start(kernel, process, space, program, generation)
  }

  fn reserve(
    kernel: &mut Kernel,
    process: ProcessId,
    root_job: HandleValue,
  ) -> Result<Self, Error> {
    let initial_budget = kernel.budget(process, root_job)?;
    let initial_objects = kernel.object_count()?;
    create_jobs(kernel, process, root_job, (initial_budget, initial_objects))
  }

  fn published(&self, kernel: &mut Kernel) -> Result<Option<Document>, Error> {
    let store = read_store(kernel, self.process, self.document)?;
    let Ok(document) = store.published();

    Ok(document)
  }

  fn release(&self, kernel: &mut Kernel) -> Result<(), Error> {
    for job in [
      self.client_job,
      self.service_job,
      self.worker_job,
      #[cfg(feature = "native-session")]
      self.reader_job,
    ] {
      kernel.kill(self.process, job)?;
      kernel.close(self.process, job)?;
    }

    self.check_released_budget(kernel)
  }

  fn check_released_budget(&self, kernel: &mut Kernel) -> Result<(), Error> {
    kernel.close(self.process, self.document)?;
    let budget = kernel.budget(self.process, self.root_job)?;
    let objects = kernel.object_count()?;

    match (
      budget == self.initial_budget,
      objects == self.initial_objects,
    ) {
      (true, true) => Ok(()),
      _ => Err(Error::Accounting),
    }
  }
}

fn boot_kernel() -> Result<Boot, Error> {
  #[cfg(feature = "native-session")]
  let backing = Kernel::boot_with_memory_backing(
    ROOT_BUDGET,
    ByteCount(RECORD_BYTES.within_limits_add(console_kernel::memory::PAGE)),
    2,
  )?;
  #[cfg(not(feature = "native-session"))]
  let backing = Kernel::boot_with_memory_backing(ROOT_BUDGET, ByteCount(RECORD_BYTES), 1)?;
  Ok(backing)
}

fn create_jobs(
  kernel: &mut Kernel,
  process: ProcessId,
  root_job: HandleValue,
  (initial_budget, initial_objects): (Budget, u64),
) -> Result<Parent, Error> {
  let document = kernel.create_memory(process, ByteCount(RECORD_BYTES))?;
  let client_job = kernel.create_job(process, root_job, TASK_SHARE)?;
  let service_job = kernel.create_job(process, root_job, TASK_SHARE)?;
  let worker_job = kernel.create_job(process, root_job, TASK_SHARE)?;
  #[cfg(feature = "native-session")]
  let reader_job = kernel.create_job(process, root_job, TASK_SHARE)?;
  Ok(Parent {
    #[cfg(feature = "native-session")]
    installed: None,
    process,
    root_job,
    client_job,
    service_job,
    worker_job,
    #[cfg(feature = "native-session")]
    reader_job,
    document,
    initial_budget,
    initial_objects,
  })
}

impl Service {
  fn start(
    kernel: &mut Kernel,
    parent: &Parent,
    space: &mut AddressSpace,
    program: Program,
    generation: u64,
  ) -> Result<Self, Error> {
    let mut task = parent.load(kernel, space, program, generation)?;
    let process = task.process;
    let publication = grant(kernel, parent.process, parent.document, process)?;
    let Ok(number) = publication.wire_number();
    task.context.registers.r13 = number;

    Ok(Self {
      task,
      publication,
      restart_grant: None,
      generation,
    })
  }
}

fn spawn(
  kernel: &mut Kernel,
  root: ProcessId,
  job: HandleValue,
) -> Result<CreatedProcess, Error> {
  let process = kernel.create_process(root, job)?;
  Ok(process)
}

fn transfer_endpoint(
  kernel: &mut Kernel,
  parent: ProcessId,
  endpoint: HandleValue,
  task: &Task,
) -> Result<HandleValue, Error> {
  kernel.write(parent, task.process.channel, &[], &[endpoint])?;
  let message = kernel.read(task.process.id, task.bootstrap)?;

  match (message.bytes.as_slice(), message.handles.as_slice()) {
    ([], [handle]) => Ok(*handle),
    _ => Err(Error::Transport),
  }
}

fn grant(
  kernel: &mut Kernel,
  root: ProcessId,
  source: HandleValue,
  target: CreatedProcess,
) -> Result<HandleValue, Error> {
  let Ok(rights) = Rights::from_rights(&[Right::Read, Right::Write]);
  let handle = kernel.share(
    root,
    Share {
      source,
      target: target.process,
      rights,
    },
  )?;

  Ok(handle)
}

fn read_store(
  kernel: &mut Kernel,
  process: ProcessId,
  handle: HandleValue,
) -> Result<Store, Error> {
  let memory = kernel.read_memory(process, handle)?;
  let record =
    <[u8; 16]>::try_from(memory).map_err(|_| Error::Experiment(ExperimentError::Publication))?;
  let Ok(store) = Store::recover(record);

  Ok(store)
}

fn trace(
  identifier: RequestIdentifier,
  operation: Option<OperationIdentifier>,
  event: &str,
) -> Result<(), Never> {
  let _written = match operation {
    Some(identifier_of_operation) => {
      let Ok(number) = identifier_of_operation.wire_number();
      writeln!(
        Serial,
        "console-kernel: request {} operation {number} {event}\r",
        identifier.0
      )
    }
    None => writeln!(Serial, "console-kernel: request {} {event}\r", identifier.0),
  };

  Ok(())
}

fn task_programs(
  experiment: &Experiment,
) -> Result<(Program, Program, Program, ChannelPath), Never> {
  Ok(match experiment {
    Experiment::Smoke => (
      Program::CLIENT,
      Program::SERVER,
      Program::WORKER,
      ChannelPath::Direct,
    ),
    #[cfg(feature = "native-ipc-benchmark")]
    Experiment::Benchmark(batch) => {
      let Ok(path) = batch.channel_path();
      (
        Program::BENCHMARK,
        Program::BENCHMARK,
        Program::BENCHMARK_EXIT,
        path,
      )
    }
  })
}
