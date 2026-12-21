//! Single-core native task scheduling and interprocess communication experiment. On each trap the kernel continuation
//! resumes, completes one bounded turn and selects another runnable context.

#[cfg(feature = "native-ipc-benchmark")]
pub(crate) mod benchmark;
mod channel;
mod context;
#[cfg(feature = "native-hibernation")]
pub(crate) mod hibernation;
mod programs;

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
use console_kernel::interprocess_communication::system_call::{
  Arguments, Caller, Client, Command, Server, decode,
};
use console_kernel::interprocess_communication::{
  self, Event, Outcome, Packet, RequestIdentifier, Slot,
};
use console_kernel::interrupts::scheduled::{InvalidReturn, TaskTrap, classify};
use console_kernel::interrupts::{Address, Vector};
use console_kernel::scheduling::{RoundRobin, RunSlot, RunnableSlots};
use console_kernel::handles::{
  Boot, Budget, ByteCount, ChannelHandle, CreatedProcess, HandleError, HandleValue, Kernel,
  ProcessId, Right, Rights, Share,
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
const LAST_SERVICE_GENERATION: u64 = 2;
const REQUIRED_WORKER_TURNS: u32 = 3;

#[derive(Debug)]
pub(crate) enum Error {
  Paging(PagingError),
  Handle(HandleError),
  Timer(TimerError),
  Program,
  Transport,
  InvalidSlot,
  UserExit {
    role: Role,
    status: u64,
  },
  UserFault {
    role: Role,
    vector: u64,
    code: u64,
  },
  UserReturn {
    role: Role,
    reason: InvalidReturn,
  },
  ProcessorControls,
  Accounting,
  Publication,
  Quiescent,
  DispatchLimit,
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
      Self::Transport => out.write_str("channel packet did not match the reserved request"),
      Self::InvalidSlot => out.write_str("scheduler selected an unadmitted task"),
      Self::UserExit { role, status } => write!(out, "{role:?} exited with status {status}"),
      Self::UserFault { role, vector, code } => {
        write!(out, "{role:?} fault {vector} with code {code}")
      }
      Self::UserReturn { role, reason } => {
        write!(out, "{role:?} supplied an invalid return frame: {reason:?}")
      }
      Self::ProcessorControls => {
        out.write_str("the scheduler did not restore the processor controls")
      }
      Self::Accounting => {
        out.write_str("request or capability budget did not return to its starting balance")
      }
      Self::Publication => out.write_str("unexpected document publication or recovery outcome"),
      Self::Quiescent => {
        out.write_str("scheduler ran out of runnable contexts before completion")
      }
      Self::DispatchLimit => out.write_str("scheduler experiment exceeded its dispatch budget"),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::Benchmark(error) => write!(out, "IPC benchmark: {error:?}"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
  Server,
  Client,
  Worker,
}

const ROLES: [Role; 3] = [Role::Server, Role::Client, Role::Worker];

impl Role {
  fn slot(self) -> Result<RunSlot, Error> {
    let index = match self {
      Self::Server => 0,
      Self::Client => 1,
      Self::Worker => 2,
    };
    RunSlot::within(index).map_err(|_| Error::InvalidSlot)
  }

  fn from_slot(slot: RunSlot) -> Result<Self, Error> {
    let Ok(index) = slot.index();

    match index {
      0 => Ok(Self::Server),
      1 => Ok(Self::Client),
      2 => Ok(Self::Worker),
      _ => Err(Error::InvalidSlot),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
  Runnable,
  WaitingForRequest,
  WaitingForReply(RequestIdentifier),
  #[cfg(feature = "native-ipc-benchmark")]
  WaitingForHandoff,
  Exited,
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
    let Ok(context) = Context::initial(generation);
    let handles = kernel.handles(process.id)?;
    let bootstrap = match handles.as_slice() {
      [bootstrap] => *bootstrap,
      _ => return Err(Error::Transport),
    };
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
  process: ProcessId,
  root_job: HandleValue,
  client_job: HandleValue,
  service_job: HandleValue,
  worker_job: HandleValue,
  document: HandleValue,
  initial_budget: Budget,
  initial_objects: u64,
}

struct Service {
  task: Task,
  publication: HandleValue,
  generation: u64,
}

#[derive(Default)]
struct Observations {
  reserved: u32,
  refunded: u32,
  published: u32,
  recovered: u32,
  preemptions_while_serving: u32,
  worker_progress: u32,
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
  server_space: &'space mut AddressSpace,
  stall_instructions: Range<u64>,
  selector: RoundRobin,
  finished: Completions,
  observations: Observations,
  task_failure: Option<Error>,
}

#[must_use]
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

  match outcome {
    Exit::Success(()) => Ok(()),
    Exit::Failure(cause) => Err(cause),
  }
}

impl<'space> Runtime<'space> {
  fn start(memory: &'space mut Reserved, experiment: Experiment) -> Result<Self, Error> {
    let Boot {
      mut kernel,
      root,
      root_job,
      executable_resource: _,
    } = Kernel::boot_with_memory_backing(ROOT_BUDGET, ByteCount(RECORD_BYTES), 1)?;
    let parent = Parent::reserve(&mut kernel, root, root_job)?;
    #[cfg(feature = "native-ipc-benchmark")]
    let Ok(ring_frame) = memory.prepare_benchmark_ring();
    let [server_space, client_space, worker_space] = &mut memory.scheduled;
    let (client_program, server_program, worker_program, channel_path) = match &experiment {
      Experiment::Smoke => (
        Program::Client,
        Program::Server,
        Program::Worker,
        ChannelPath::Direct,
      ),
      #[cfg(feature = "native-ipc-benchmark")]
      Experiment::Benchmark(batch) => {
        let Ok(path) = batch.channel_path();
        (
          Program::Benchmark,
          Program::Benchmark,
          Program::BenchmarkExit,
          path,
        )
      }
    };
    let client_process = spawn(&mut kernel, root, parent.client_job)?;
    let worker_process = spawn(&mut kernel, root, parent.worker_job)?;
    let client = Task::start(&mut kernel, client_process, client_space, client_program, 0)?;
    let worker = Task::start(&mut kernel, worker_process, worker_space, worker_program, 0)?;
    kernel.close(worker.process.id, worker.bootstrap)?;
    let server = Service::start(&mut kernel, &parent, server_space, server_program, 0)?;
    let first = Role::Server.slot()?;
    let stall_instructions = programs::stall_instructions()?;
    let Ok(selector) = RoundRobin::starting_at(first);
    let mut runtime = Self {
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
    runtime.connect()?;

    #[cfg(feature = "native-ipc-benchmark")]
    match &runtime.experiment {
      Experiment::Smoke => {}
      Experiment::Benchmark(batch) => {
        batch.prepare_tasks(
          &mut runtime.client,
          &mut runtime.server.task,
          client_space,
          runtime.server_space,
          ring_frame,
        )?;
      }
    }

    Ok(runtime)
  }

  fn connect(&mut self) -> Result<(), Error> {
    let root = self.parent.process;
    let (near, far) = self.kernel.create_channel(root)?;
    let near_grant = transfer_endpoint(&mut self.kernel, root, near, &self.client)?;
    let far_grant = transfer_endpoint(&mut self.kernel, root, far, &self.server.task)?;
    let Ok(()) = self.client.grant_channel(near_grant);
    let Ok(()) = self.server.task.grant_channel(far_grant);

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

    for _ in 0..limit {
      self.wake_waiters()?;
      let runnable = self.runnable()?;
      let Ok(selected) = self.selector.dispatch(runnable);
      let slot = match selected {
        Some(slot) => slot,
        None => return self.finish(),
      };
      let role = Role::from_slot(slot)?;
      let Ok(task) = self.task(role);

      match task.context.restore(task.root, stack).run(controls) {
        Ok(trap) => self.handle_trap(role, trap)?,
        Err(reason) => {
          self.end_task(role)?;
          let Ok(()) = self.report_failure(Error::UserReturn { role, reason });
        }
      }
    }

    Err(Error::DispatchLimit)
  }

  fn runnable(&mut self) -> Result<RunnableSlots, Error> {
    let mut slots = RunnableSlots::EMPTY;

    for role in ROLES {
      let Ok(task) = self.task(role);

      match task.status {
        Status::Runnable => {
          let slot = role.slot()?;
          let Ok(next) = slots.wake(slot);
          slots = next;
        }
        Status::WaitingForRequest | Status::WaitingForReply(_) | Status::Exited => {}
        #[cfg(feature = "native-ipc-benchmark")]
        Status::WaitingForHandoff => {}
      }
    }

    Ok(slots)
  }

  fn task(&mut self, role: Role) -> Result<&mut Task, Never> {
    Ok(match role {
      Role::Server => &mut self.server.task,
      Role::Client => &mut self.client,
      Role::Worker => &mut self.worker,
    })
  }

  fn handle_trap(&mut self, role: Role, trap: Trap) -> Result<(), Error> {
    let Ok(arrival) = classify(Vector(trap.reason));

    match arrival {
      TaskTrap::Timer => {
        let Ok(()) = timer::LocalInterruptTimer::run(timer::tick());

        #[cfg(feature = "native-ipc-benchmark")]
        match &mut self.experiment {
          Experiment::Benchmark(batch) => {
            let Ok(()) = batch.observe_preemption(role, self.client.status);
          }
          Experiment::Smoke => {}
        }

        let Ok(slot) = self.channel.slot();
        let stalled = role == Role::Server
          && matches!(
            slot,
            Slot::Received(Packet {
              identifier: RequestIdentifier(1),
              ..
            })
          )
          && self.client.status == Status::WaitingForReply(RequestIdentifier(1))
          && self
            .stall_instructions
            .contains(&self.server.task.context.instruction);

        self.observations.preemptions_while_serving = self
          .observations
          .preemptions_while_serving
          .saturating_add(u32::from(stalled));

        Ok(())
      }
      TaskTrap::Spurious => Ok(()),
      TaskTrap::SystemCall => self.syscall(role),
      TaskTrap::InvalidOpcode => match role {
        Role::Server => self.restart_storage(trap),
        Role::Client | Role::Worker => self.contain_fault(role, Vector(trap.reason), trap.value),
      },
      TaskTrap::Exception(vector) => self.contain_fault(role, vector, trap.value),
    }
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

    let Ok(calling_task) = self.task(role);
    let Ok(channel) = calling_task.endpoint.wire_number();
    let Ok(publication) = self.server.publication.wire_number();
    let caller = match role {
      Role::Client => Caller::Client { channel },
      Role::Server => Caller::Server {
        channel,
        publication,
      },
      Role::Worker => Caller::Worker,
    };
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

    match command {
      Command::Exit(status) => {
        self.end_task(role)?;

        match status {
          0 => {}
          1.. => {
            let Ok(()) = self.report_failure(Error::UserExit { role, status });
          }
        }
      }
      Command::Heartbeat => {
        let Ok(()) = self.heartbeat();
      }
      Command::Client(request) => self.client_syscall(request)?,
      Command::Server(request) => self.server_syscall(request)?,
      Command::Rejected => {
        let Ok(rejected) = self.task(role);
        rejected.context.registers.rax = programs::REJECTED;
      }
    }

    Ok(())
  }

  fn client_syscall(&mut self, request: Client) -> Result<(), Error> {
    let status = match request {
      Client::Call(packet) | Client::Submit(packet) => {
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
            return Ok(());
          }
          _ => status,
        }
      }
      Client::Cancel(identifier) => {
        let Ok(server) = self.server.task.endpoint();
        let effect = self
          .channel
          .end(&mut self.kernel, server, Event::Cancel(identifier))?;
        self.refund(effect, "refunded a request credit after cancellation")?
      }
      Client::Take(identifier) => {
        self.client.context.registers.rax = programs::REJECTED;
        return self.take(identifier);
      }
    };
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
        self.observations.reserved = self.observations.reserved.saturating_add(1);
        let Ok(()) = self.trace(packet.identifier, packet.operation, "accepted");

        match delivery {
          Delivery::Direct => {
            #[cfg(feature = "native-ipc-benchmark")]
            {
              self.observations.direct_requests =
                self.observations.direct_requests.saturating_add(1);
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
    let response = match request {
      Server::Receive => return self.receive(),
      Server::Commit(identifier) => return self.commit(identifier),
      Server::RequestLive(identifier) => {
        let Ok(received) = received_request(slot, identifier);

        received
          .as_ref()
          .map_or(programs::REJECTED, |_| programs::OK)
      }
      Server::Reply { identifier, value } => self.reply(identifier, value, slot)?,
      Server::ReplyAndReceive { identifier, value } => {
        let replied = self.reply(identifier, value, slot)?;

        match replied {
          programs::OK => {
            self.server.task.status = Status::WaitingForRequest;
            return Ok(());
          }
          status => status,
        }
      }
    };
    self.server.task.context.registers.rax = response;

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

    match (&reply, identifier) {
      (None, RequestIdentifier(2)) => {
        self.observations.rejected_cancelled_reply =
          self.observations.rejected_cancelled_reply.saturating_add(1);
        let Ok(()) = self.trace(identifier, operation, "rejected late reply");
      }
      _unrelated => {}
    }

    let status = self.refund(
      reply.as_ref().map(|(effect, _)| *effect),
      "refunded a request credit after reply",
    )?;

    match reply {
      Some((_, Delivery::Direct)) => {
        #[cfg(feature = "native-ipc-benchmark")]
        {
          self.observations.direct_replies = self.observations.direct_replies.saturating_add(1);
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
        self.observations.refunded = self.observations.refunded.saturating_add(1);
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

impl Runtime<'_> {
  fn heartbeat(&mut self) -> Result<(), Never> {
    let Ok(slot) = self.channel.slot();
    let Ok(pending) = received_request(slot, RequestIdentifier(1));
    let response = match (
      self.client.status,
      pending,
      self.observations.preemptions_while_serving,
    ) {
      (Status::Exited, _, _) => programs::STOP,
      (Status::WaitingForReply(RequestIdentifier(1)), Some(_), 1..) => {
        self.observations.worker_progress = self.observations.worker_progress.saturating_add(1);

        match self.observations.worker_progress {
          REQUIRED_WORKER_TURNS => {
            let Ok(()) = trace(
              RequestIdentifier(1),
              None,
              "third ring-3 task ran three times while the server stalled and the client slept",
            );
            programs::STOP
          }
          _ => programs::OK,
        }
      }
      _ => programs::OK,
    };
    self.worker.context.registers.rax = response;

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
    let process = self.server.task.process.id;
    let handle = self.server.publication;
    let mut store = read_store(&mut self.kernel, process, handle)?;
    let Ok(commit) = store.commit(Document { operation, bytes });

    match commit {
      Commit::Published => {
        let Ok(record) = store.record();
        let storage = self.kernel.write_memory(process, handle)?;
        let destination = <&mut [u8; 16]>::try_from(storage).map_err(|_| Error::Publication)?;
        *destination = record;
        self.observations.published = self.observations.published.saturating_add(1);
        let Ok(()) = trace(
          identifier,
          Some(operation),
          "published document and receipt",
        );
      }
      Commit::Recovered => {
        self.observations.recovered = self.observations.recovered.saturating_add(1);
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

  fn restart_storage(&mut self, trap: Trap) -> Result<(), Error> {
    let Ok(slot) = self.channel.slot();
    let can_restart = (self.server.generation < LAST_SERVICE_GENERATION).then_some(());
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

    let generation = self.server.generation.saturating_add(1);
    let published = self.parent.published(&mut self.kernel)?;
    let status = published.as_ref().map_or(
      "storage service faulted before publication",
      |_| "storage service faulted after publication and before reply",
    );
    let Ok(()) = trace(packet.identifier, packet.operation, status);
    self.end_task(Role::Server)?;
    self
      .kernel
      .close(self.client.process.id, self.client.endpoint)?;
    let replacement = Service::start(
      &mut self.kernel,
      &self.parent,
      self.server_space,
      Program::Server,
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
    let Ok(task) = self.task(role);
    let process = task.process;
    let Ok(server) = self.server.task.endpoint();

    match role {
      Role::Client => {
        let effect = self
          .channel
          .end(&mut self.kernel, server, Event::ClientExit)?;
        let _status = self.refund(effect, "refunded a request credit after client exit")?;
      }
      Role::Server | Role::Worker => {}
    }

    self.kernel.exit(process.id)?;
    self.kernel.close(self.parent.process, process.channel)?;
    self.kernel.close(self.parent.process, process.process)?;
    let Ok(exiting) = self.task(role);
    exiting.status = Status::Exited;

    match role {
      Role::Server => {
        let effect = self
          .channel
          .end(&mut self.kernel, server, Event::ServerExit)?;
        let _status = self.refund(effect, "refunded a request credit after server exit")?;
      }
      Role::Client => {
        let finished = self
          .finished
          .record(pair::Slot::First)
          .map_err(|_| Error::Accounting)?;
        self.finished = finished;
      }
      Role::Worker => {
        let finished = self
          .finished
          .record(pair::Slot::Second)
          .map_err(|_| Error::Accounting)?;
        self.finished = finished;
      }
    }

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

    match (
      self.finished,
      self.server.task.status,
      self.observations.worker_progress,
    ) {
      (Completions::Both, Status::Exited, REQUIRED_WORKER_TURNS) => {}
      _ => return Err(Error::Quiescent),
    }

    let Ok(reserved) = self.channel.reserved();

    match (
      reserved,
      self.observations.reserved,
      self.observations.refunded,
      self.observations.rejected_cancelled_reply,
    ) {
      (0, 6, 6, 1) => {}
      _ => return Err(Error::Accounting),
    }

    let Ok(save) = OperationIdentifier::from_wire(programs::SAVE_OPERATION);
    let expected = save.map(|operation| Document {
      operation,
      bytes: programs::DOCUMENT_BYTES,
    });
    let published = self.parent.published(&mut self.kernel)?;

    match (
      (published == expected).then_some(()),
      self.observations.published,
      self.observations.recovered,
      self.server.generation,
    ) {
      (Some(()), 1, 1, LAST_SERVICE_GENERATION) => {}
      _ => return Err(Error::Publication),
    }

    self.parent.release(&mut self.kernel)?;
    let _written = writeln!(
      Serial,
      "console-kernel: native task scheduling and interprocess communication settled six requests, refunded six credits and published one document\r"
    );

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
  fn reserve(
    kernel: &mut Kernel,
    process: ProcessId,
    root_job: HandleValue,
  ) -> Result<Self, Error> {
    let initial_budget = kernel.budget(process, root_job)?;
    let initial_objects = kernel.object_count()?;
    let document = kernel.create_memory(process, ByteCount(RECORD_BYTES))?;
    let client_job = kernel.create_job(process, root_job, TASK_SHARE)?;
    let service_job = kernel.create_job(process, root_job, TASK_SHARE)?;
    let worker_job = kernel.create_job(process, root_job, TASK_SHARE)?;
    Ok(Self {
      process,
      root_job,
      client_job,
      service_job,
      worker_job,
      document,
      initial_budget,
      initial_objects,
    })
  }

  fn published(&self, kernel: &mut Kernel) -> Result<Option<Document>, Error> {
    let store = read_store(kernel, self.process, self.document)?;
    let Ok(document) = store.published();

    Ok(document)
  }

  fn release(&self, kernel: &mut Kernel) -> Result<(), Error> {
    for job in [self.client_job, self.service_job, self.worker_job] {
      kernel.kill(self.process, job)?;
      kernel.close(self.process, job)?;
    }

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

impl Service {
  fn start(
    kernel: &mut Kernel,
    parent: &Parent,
    space: &mut AddressSpace,
    program: Program,
    generation: u64,
  ) -> Result<Self, Error> {
    let process = spawn(kernel, parent.process, parent.service_job)?;
    let mut task = Task::start(kernel, process, space, program, generation)?;
    let publication = grant(kernel, parent.process, parent.document, process)?;
    let Ok(number) = publication.wire_number();
    task.context.registers.r13 = number;

    Ok(Self {
      task,
      publication,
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
  let record = <[u8; 16]>::try_from(memory).map_err(|_| Error::Publication)?;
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
