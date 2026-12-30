//! The production execution loop, with the world and its clock handed in.
//!
//! A platform supplies arrivals and carries effects. Linux blocks on a channel;
//! a simulation advances to its next scripted arrival or deadline. Both run
//! these same turns, timer subscriptions, queued replies and stopping rules.
//! A bounded run refuses to pass when its turns run out, and a clock moving
//! backwards is a fault rather than a timer silently moved into the future.
//! The clock supplies monotonic time relative to the start of the run.
//!
//! A run owns its job scope before starting the platform. This makes even a
//! partial startup responsible for cleanup. The waits machine owns event
//! registrations and indexes timers by key and deadline. It chooses one
//! action from an observed time, the run cutoff and the remaining sources.
//!
//! The loop keeps each fork's invocation live until its matching reply arrives. This also
//! keeps a program alive while it awaits its last job. The platform runs and
//! interrupts the job. `Platform::start` opens the platform for one run.
//! `Platform::finish` runs after every outcome, including failed startup or
//! initialization. When cleanup fails, the error retains the run's outcome.
//! `Platform::perform` receives the invocation for each fork. Asynchronous
//! replies return it in `Wake::ForkReply`. The loop stamps immediate replies.
//! Providing a platform binds the program and its execution limit. Effects
//! begin when that program runs.
//! An executor receives each transition's state and request together and
//! returns the next state and ordered effects before the loop continues.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;

use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, MultiEffectMachine, SingleEffectMachine, Transition,
};
use console_program_contract::{
  Answer, Effect, EffectKind, Elapsed, Event, Exit, Subscription, Task, Timer,
};

mod admission;
mod rotation;
mod waits;

use admission::{Admission, Charge};
use rotation::{Probe, Rotation};

use crate::jobs::{StartError, Tasks};
use crate::{Invocation, ReplyStatus, Subscribed};
use waits::{Action, Cadence, Mode, Request, Waits};

type RunResult<State, PlatformError, TransitionError> =
  Result<Completed<State>, ExecutionError<PlatformError, TransitionError>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wake<E> {
  Event(Event<E>),
  ForkReply(Invocation, Answer),
  Deadline,
  Disconnected,
  Stop(Exit),
}

impl<E> Wake<E> {
  pub(crate) fn from_effect(
    event: Event<E>,
    invocation: Option<Invocation>,
  ) -> Result<Self, Never> {
    Ok(match (event, invocation) {
      (Event::Replied(answer), Some(fork)) => {
        let Ok(status) = ReplyStatus::for_job(fork.job, answer.job);

        match status {
          ReplyStatus::Accepted => Wake::ForkReply(fork, answer),
          ReplyStatus::Stale => Wake::Event(Event::Replied(answer)),
        }
      }
      (event_2, _) => Wake::Event(event_2),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
  Unbounded,
  Turns(u64),
  #[doc = "Deadline uses the platform's elapsed clock and is exclusive. Checks are"]
  #[doc = "cooperative. The platform must respect the deadline passed to receive."]
  #[doc = "Count offered effects across the run and simultaneous pending wakes."]
  #[doc = "The queue bound excludes platform storage and payload allocations."]
  Budget {
    turns: u64,
    deadline: Elapsed,
    effects: u64,
    queued: u32,
  },
}

pub trait Clock {
  fn elapsed(&self) -> Result<Elapsed, Never>;
}

pub trait Platform: Clock {
  type Event;
  type Effect: EffectDependencies;
  type Error;

  fn start(&mut self) -> Result<(), Self::Error> {
    Ok(())
  }

  fn listening(&self) -> Result<Subscribed, Never>;

  #[doc = "Take at most one ready arrival without waiting or advancing the clock."]
  #[doc = "Platforms with an external inbox implement this to prevent starvation during reply bursts."]
  fn try_receive(&mut self) -> Result<Option<Wake<Self::Event>>, Self::Error> {
    Ok(None)
  }

  fn receive(&mut self, deadline: Option<Elapsed>) -> Result<Wake<Self::Event>, Self::Error>;

  fn perform(
    &mut self,
    effect: &Effect<Self::Effect>,
    invocation: Option<Invocation>,
  ) -> Result<Vec<Event<Self::Event>>, Self::Error>;

  fn tick(
    &mut self,
    _timer: &Timer,
    _elapsed: Elapsed,
  ) -> Result<Vec<Event<Self::Event>>, Self::Error> {
    Ok(Vec::new())
  }

  fn event(&mut self, _event: &Event<Self::Event>) -> Result<(), Never> {
    Ok(())
  }

  fn effects(&mut self, _effects: &[Effect<Self::Effect>]) -> Result<(), Never> {
    Ok(())
  }

  fn finish(&mut self, _jobs: &BTreeMap<Task, Invocation>) -> Result<(), Self::Error> {
    Ok(())
  }
}

pub trait TransitionExecutor<M: MultiEffectMachine> {
  type Error;

  fn initialize(
    &mut self,
    input: &M::Input,
  ) -> Result<Transition<M::State, M::Effect>, Self::Error>;

  fn transition(
    &mut self,
    state: M::State,
    request: M::Request,
  ) -> Result<Transition<M::State, M::Effect>, Self::Error>;
}

pub struct Inline;

impl<M: MultiEffectMachine> TransitionExecutor<M> for Inline {
  type Error = Never;

  fn initialize(&mut self, input: &M::Input) -> Result<Transition<M::State, M::Effect>, Never> {
    M::initial_transition(input, None)
  }

  fn transition(
    &mut self,
    state: M::State,
    request: M::Request,
  ) -> Result<Transition<M::State, M::Effect>, Never> {
    M::transition(state, request)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completed<S> {
  pub state: S,
  pub exit: Exit,
  pub turns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionError<E, T = Never> {
  Start(E),
  ServiceStart {
    service: &'static str,
    detail: String,
  },
  Receive(E),
  Perform {
    effect: EffectKind,
    error: E,
  },
  Tick {
    timer: Timer,
    error: E,
  },
  Cleanup {
    error: E,
    outcome: Result<Exit, Box<Self>>,
  },
  Transition(T),
  TurnLimit(u64),
  Deadline(Elapsed),
  EffectLimit(u64),
  QueueLimit(u32),
  ClockBackwards {
    previous: Elapsed,
    current: Elapsed,
  },
  InvalidTimer(Timer),
  DuplicateJob(Task),
  JobInvocationsExhausted,
}

enum Queued<E> {
  Reply(Wake<E>),
  Callback(Event<E>),
}

struct Execution<'a, S, P: Platform> {
  state: S,
  platform: &'a mut P,
  queue: VecDeque<Queued<P::Event>>,
  waits: Waits,
  rotation: Rotation,
  jobs: &'a mut Tasks,
  admission: Admission,
}

type Turn<'a, S, P, T> =
  Result<Step<Execution<'a, S, P>, Completed<S>>, ExecutionError<<P as Platform>::Error, T>>;

#[must_use = "this effect does nothing until it is run"]
pub fn execute<MachineDriver, ProgramPlatform>(
  input: &MachineDriver::Input,
  limit: Limit,
) -> impl crate::Effect<
  Completed<MachineDriver::State>,
  ExecutionError<ProgramPlatform::Error>,
  ProgramPlatform,
>
where
  ProgramPlatform: Platform,
  MachineDriver: MultiEffectMachine<
      Request = Event<ProgramPlatform::Event>,
      Effect = Effect<ProgramPlatform::Effect>,
    >,
{
  move |platform: &mut ProgramPlatform| {
    drive::<MachineDriver, ProgramPlatform, _>(input, platform, limit, &mut Inline)
  }
}

#[doc = "Select the event and effect provider from the execution environment."]
pub struct PlatformRole;

#[doc = "Select the machine executor independently of the platform."]
pub struct TransitionRole;

console_core_effect::service_bundle! {
  pub struct Services<'dependency, ProgramPlatform, TransitionRunner> {
    pub platform: &'dependency mut ProgramPlatform => PlatformRole,
    pub transitions: &'dependency mut TransitionRunner => TransitionRole,
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn execute_with<'dependency, MachineDriver, ProgramPlatform, TransitionRunner>(
  input: &MachineDriver::Input,
  limit: Limit,
) -> impl crate::Effect<
  Completed<MachineDriver::State>,
  ExecutionError<ProgramPlatform::Error, TransitionRunner::Error>,
  Services<'dependency, ProgramPlatform, TransitionRunner>,
>
where
  ProgramPlatform: Platform,
  MachineDriver: MultiEffectMachine<
      Request = Event<ProgramPlatform::Event>,
      Effect = Effect<ProgramPlatform::Effect>,
    >,
  TransitionRunner: TransitionExecutor<MachineDriver>,
{
  move |services: &mut Services<'dependency, ProgramPlatform, TransitionRunner>| {
    drive::<MachineDriver, ProgramPlatform, TransitionRunner>(
      input,
      services.platform,
      limit,
      services.transitions,
    )
  }
}

fn drive<M, P, X>(
  input: &M::Input,
  platform: &mut P,
  limit: Limit,
  transitions: &mut X,
) -> RunResult<M::State, P::Error, X::Error>
where
  P: Platform,
  M: MultiEffectMachine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let Ok(outcome) = console_core_state_machine::scope::run(
    &mut (platform, transitions),
    |_| Ok(Tasks::default()),
    |(host, runner), jobs| {
      host.start().map_err(ExecutionError::Start)?;
      run_loop::<M, P, X>(input, host, jobs, limit, runner)
    },
    |(host, _), jobs, result| match host.finish(&jobs.live) {
      Ok(()) => result,
      Err(error) => Err(ExecutionError::Cleanup {
        error,
        outcome: result.map(|completed| completed.exit).map_err(Box::new),
      }),
    },
  );
  outcome
}

fn finish_steps<State, PlatformError, TransitionError, Failure>(
  stepped: Result<RunResult<State, PlatformError, TransitionError>, Failure>,
) -> RunResult<State, PlatformError, TransitionError> {
  match stepped {
    Ok(result) => result,
    Err(_unreachable_end) => Err(ExecutionError::TurnLimit(u64::MAX)),
  }
}

fn run_loop<M, P, X>(
  input: &M::Input,
  platform: &mut P,
  jobs: &mut Tasks,
  limit: Limit,
  transitions: &mut X,
) -> RunResult<M::State, P::Error, X::Error>
where
  P: Platform,
  M: MultiEffectMachine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let initialized = transitions
    .initialize(input)
    .map_err(ExecutionError::Transition)?;
  let Ok(previous) = platform.elapsed();
  let Ok(admission) = Admission::initialize(&(limit, previous), None);
  let mut execution = Execution {
    state: initialized.state,
    platform,
    queue: VecDeque::new(),
    waits: Waits::default(),
    rotation: Rotation::default(),
    jobs,
    admission: admission.state,
  };
  let ending = execution.carry(&initialized.effects)?;

  match ending {
    Some(exit) => {
      let Ok(completed) = execution.into_outcome(exit);

      return Ok(completed);
    }
    None => {}
  }

  execution.enqueue(Wake::Event(Event::Opened))?;

  let stepped = console_core_iteration::iterate((execution, transitions), |(running, runner)| {
    Ok(match turn::<M, P, X>(running, runner) {
      Ok(Step::Again(next)) => Step::Again((next, runner)),
      Ok(Step::Halt(completed)) => Step::Halt(Ok(completed)),
      Err(error) => Step::Halt(Err(error)),
    })
  });

  finish_steps(stepped)
}

enum TurnState {
  Running,
  Stopping,
}

impl From<bool> for TurnState {
  fn from(stopping: bool) -> Self {
    match stopping {
      true => Self::Stopping,
      false => Self::Running,
    }
  }
}

enum Arrived<E> {
  Wake(Wake<E>),
  Again,
}

enum Heard<E> {
  Again,
  Event(Event<E>, Option<Exit>),
}

fn wake_when_idle<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let Ok(_no_probe) = execution.rotation.observe(rotation::Request::Idle);
  let now = execution.now()?;
  let Ok(platform) = execution.platform.listening();
  let Ok(cutoff) = execution.admission.cutoff();
  let jobs = match execution.jobs.live.len() {
    0 => Subscribed::No,
    1.. => Subscribed::Yes,
  };
  let request = Request::Poll {
    now,
    mode: Mode::Idle {
      cutoff,
      platform,
      jobs,
    },
  };
  execution.wait_action(request)
}

fn next_wake<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match execution.queue.front() {
    None => wake_when_idle(execution),
    Some(Queued::Reply(_)) => execution.next_queued(rotation::Request::Next),
    Some(Queued::Callback(_)) => execution.next_queued(rotation::Request::Callback),
  }
}

fn event_wake<E>(rotation: &mut Rotation, event: Event<E>) -> Result<Heard<E>, Never> {
  Ok(match event {
    Event::Replied(Answer { job: Some(_), .. }) => Heard::Again,
    Event::Opened => {
      let Ok(_no_probe) = rotation.observe(rotation::Request::Opened);
      Heard::Event(event, None)
    }
    Event::Modified(_)
    | Event::Tick(..)
    | Event::Replied(Answer { job: None, .. })
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping
    | Event::Custom(_) => Heard::Event(event, None),
  })
}

fn fork_reply<S, P: Platform>(
  execution: &mut Execution<'_, S, P>,
  invocation: Invocation,
  answer: Answer,
) -> Result<Heard<P::Event>, Never> {
  let Ok(status) = execution.jobs.complete_reply(invocation, answer.job);

  match status {
    ReplyStatus::Accepted => Ok(Heard::Event(Event::Replied(answer), None)),
    ReplyStatus::Stale => Ok(Heard::Again),
  }
}

fn event_of_wake<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  wake: Wake<P::Event>,
) -> Result<Heard<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match wake {
    Wake::Event(event) => {
      let Ok(returned) = event_wake(&mut execution.rotation, event);

      Ok(returned)
    }
    Wake::ForkReply(invocation, answer) => {
      let Ok(heard) = fork_reply(execution, invocation, answer);

      Ok(heard)
    }
    Wake::Deadline => Ok(Heard::Again),
    Wake::Disconnected => Ok(Heard::Event(Event::Stopping, None)),
    Wake::Stop(exit) => Ok(Heard::Event(Event::Stopping, Some(exit))),
  }
}

fn advance_turn<'a, M, P, X>(
  execution: Execution<'a, M::State, P>,
  transitions: &mut X,
  event: Event<P::Event>,
  interrupted: Option<Exit>,
) -> Turn<'a, M::State, P, X::Error>
where
  P: Platform,
  M: MultiEffectMachine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let turn_state = TurnState::from(matches!(event, Event::Stopping));
  let Ok(()) = execution.platform.event(&event);
  let Transition { state, effects } = transitions
    .transition(execution.state, event)
    .map_err(ExecutionError::Transition)?;
  let mut advanced = Execution { state, ..execution };
  let ending = advanced.carry(&effects)?;
  let exit = interrupted.or(ending);

  match (exit, turn_state) {
    (Some(exit_2), TurnState::Running | TurnState::Stopping) => {
      let Ok(completed) = advanced.into_outcome(exit_2);

      Ok(Step::Halt(completed))
    }
    (None, TurnState::Stopping) => {
      let Ok(completed) = advanced.into_outcome(Exit::Success);

      Ok(Step::Halt(completed))
    }
    (None, TurnState::Running) => Ok(Step::Again(advanced)),
  }
}

fn apply_wake<'a, M, P, X>(
  mut execution: Execution<'a, M::State, P>,
  transitions: &mut X,
  arrived: Arrived<P::Event>,
) -> Turn<'a, M::State, P, X::Error>
where
  P: Platform,
  M: MultiEffectMachine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let heard = match arrived {
    Arrived::Again => return Ok(Step::Again(execution)),
    Arrived::Wake(wake) => wake,
  };
  let decided = event_of_wake(&mut execution, heard)?;

  match decided {
    Heard::Again => Ok(Step::Again(execution)),
    Heard::Event(event, interrupted) => advance_turn(execution, transitions, event, interrupted),
  }
}

fn turn<'a, M, P, X>(
  mut execution: Execution<'a, M::State, P>,
  transitions: &mut X,
) -> Turn<'a, M::State, P, X::Error>
where
  P: Platform,
  M: MultiEffectMachine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  execution.admission.admit(Charge::Turn)?;
  execution.check_time()?;
  let arrived = next_wake(&mut execution)?;
  execution.check_time()?;

  apply_wake(execution, transitions, arrived)
}

enum Carried {
  Stop(Exit),
  Skip,
  Ready(Option<Invocation>),
}

impl<E, T> From<StartError> for ExecutionError<E, T> {
  fn from(fault: StartError) -> Self {
    match fault {
      StartError::Active(job) => ExecutionError::DuplicateJob(job),
      StartError::Exhausted => ExecutionError::JobInvocationsExhausted,
    }
  }
}

fn fork_invocation<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  job: Task,
) -> Result<Carried, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let started = execution.jobs.start(job)?;

  Ok(Carried::Ready(Some(started)))
}

fn prepare<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  effect: &Effect<P::Effect>,
) -> Result<Carried, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match effect {
    Effect::Stop(exit) => Ok(Carried::Stop(exit.clone())),
    Effect::Fork(fork) => fork_invocation(execution, fork.job),
    Effect::Subscribe(source) => execution.subscribe(source),
    Effect::Unsubscribe(source) => execution.unsubscribe(source),
    Effect::Run(_)
    | Effect::Stream(_)
    | Effect::Interrupt(_)
    | Effect::Prompt(_)
    | Effect::Spawn(_)
    | Effect::Write(_)
    | Effect::Notify(_)
    | Effect::Print(_)
    | Effect::Custom(_) => Ok(Carried::Ready(None)),
  }
}

impl<S, P: Platform> Execution<'_, S, P> {
  fn reserve_wake<T>(&mut self) -> Result<(), ExecutionError<P::Error, T>> {
    self.admission.admit(Charge::Enqueue {
      pending: u32::try_from(self.queue.len()),
    })?;
    Ok(())
  }

  fn enqueue<T>(&mut self, wake: Wake<P::Event>) -> Result<(), ExecutionError<P::Error, T>> {
    self.reserve_wake()?;
    self.queue.push_back(Queued::Reply(wake));
    Ok(())
  }

  fn check_time<T>(&mut self) -> Result<(), ExecutionError<P::Error, T>> {
    match self.admission.limit {
      Limit::Budget { .. } => self.now().map(|_| ()),
      Limit::Turns(_) | Limit::Unbounded => Ok(()),
    }
  }

  fn into_outcome(self, exit: Exit) -> Result<Completed<S>, Never> {
    let Ok(turns) = self.admission.turns();
    Ok(Completed {
      state: self.state,
      exit,
      turns,
    })
  }

  fn now<T>(&mut self) -> Result<Elapsed, ExecutionError<P::Error, T>> {
    let Ok(current) = self.platform.elapsed();

    self.admission.admit(Charge::Observe(current))?;
    Ok(current)
  }

  fn carry<T>(
    &mut self,
    effects: &[Effect<P::Effect>],
  ) -> Result<Option<Exit>, ExecutionError<P::Error, T>> {
    self.check_time()?;

    self
      .admission
      .admit(Charge::Offer(u64::try_from(effects.len())))?;

    let Ok(()) = self.platform.effects(effects);

    for effect in effects {
      let ending = self.carry_one(effect)?;

      match ending {
        Some(exit) => return Ok(Some(exit)),
        None => {}
      }
    }

    Ok(None)
  }

  fn carry_one<T>(
    &mut self,
    effect: &Effect<P::Effect>,
  ) -> Result<Option<Exit>, ExecutionError<P::Error, T>> {
    self.check_time()?;
    let carried = prepare(self, effect)?;
    let ending = self.dispatch(effect, carried)?;
    self.check_time()?;
    Ok(ending)
  }

  fn dispatch<T>(
    &mut self,
    effect: &Effect<P::Effect>,
    carried: Carried,
  ) -> Result<Option<Exit>, ExecutionError<P::Error, T>> {
    match carried {
      Carried::Stop(exit) => Ok(Some(exit)),
      Carried::Skip => Ok(None),
      Carried::Ready(invocation) => self.perform_ready(effect, invocation),
    }
  }

  fn perform_ready<T>(
    &mut self,
    effect: &Effect<P::Effect>,
    invocation: Option<Invocation>,
  ) -> Result<Option<Exit>, ExecutionError<P::Error, T>> {
    let events = self.platform.perform(effect, invocation).map_err(|error| {
      let Ok(kind) = effect.kind();

      ExecutionError::Perform {
        effect: kind,
        error,
      }
    })?;

    for event in events {
      let Ok(wake) = Wake::from_effect(event, invocation);
      self.enqueue(wake)?;
    }

    Ok(None)
  }

  fn subscribe<T>(
    &mut self,
    source: &Subscription,
  ) -> Result<Carried, ExecutionError<P::Error, T>> {
    match source {
      Subscription::EventGroup(group) => {
        self.registration(Request::Subscribe(group.clone()), Carried::Ready(None))
      }
      Subscription::Timer(timer) => self.schedule(*timer, Cadence::Repeating),
      Subscription::Once(timer) => self.schedule(*timer, Cadence::Once),
    }
  }

  fn unsubscribe<T>(
    &mut self,
    source: &Subscription,
  ) -> Result<Carried, ExecutionError<P::Error, T>> {
    match source {
      Subscription::EventGroup(group) => {
        self.registration(Request::Unsubscribe(group.clone()), Carried::Ready(None))
      }
      Subscription::Timer(timer) | Subscription::Once(timer) => {
        self.registration(Request::Cancel(*timer), Carried::Skip)
      }
    }
  }

  fn schedule<T>(
    &mut self,
    timer: Timer,
    cadence: Cadence,
  ) -> Result<Carried, ExecutionError<P::Error, T>> {
    let now = self.now()?;
    self.registration(
      Request::Schedule {
        timer,
        cadence,
        now,
      },
      Carried::Skip,
    )
  }

  fn registration<T>(
    &mut self,
    request: Request,
    carried: Carried,
  ) -> Result<Carried, ExecutionError<P::Error, T>> {
    let arrival = self.wait_action(request)?;

    match arrival {
      Arrived::Wake(wake) => self.enqueue(wake)?,
      Arrived::Again => {}
    }

    Ok(carried)
  }

  fn wait_action<T>(
    &mut self,
    request: Request,
  ) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>> {
    let Ok(action) = Waits::apply_to(&mut self.waits, request);

    match action {
      Some(Action::InvalidTimer(timer)) => Err(ExecutionError::InvalidTimer(timer)),
      Some(Action::Disconnect) => Ok(Arrived::Wake(Wake::Disconnected)),
      Some(Action::Receive(deadline)) => self
        .platform
        .receive(deadline)
        .map(Arrived::Wake)
        .map_err(ExecutionError::Receive),
      Some(Action::Tick(timer, now)) => self.tick(timer, now),
      None => Ok(Arrived::Again),
    }
  }

  fn next_queued<T>(
    &mut self,
    request: rotation::Request,
  ) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>> {
    let arrival = self.probe(request)?;

    match arrival {
      Arrived::Wake(wake) => Ok(Arrived::Wake(wake)),
      Arrived::Again => Ok(self.queue.pop_front().map_or(Arrived::Again, |item| {
        Arrived::Wake(match item {
          Queued::Reply(wake) => wake,
          Queued::Callback(event) => Wake::Event(event),
        })
      })),
    }
  }

  fn probe<T>(
    &mut self,
    request: rotation::Request,
  ) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>> {
    let Ok(probe) = self.rotation.observe(request);

    match probe {
      Some(Probe::Inbox) => self
        .platform
        .try_receive()
        .map(|wake| wake.map_or(Arrived::Again, Arrived::Wake))
        .map_err(ExecutionError::Receive),
      Some(Probe::Timers) => {
        let now = self.now()?;
        self.wait_action(Request::Poll {
          now,
          mode: Mode::Busy,
        })
      }
      None => Ok(Arrived::Again),
    }
  }

  fn tick<T>(
    &mut self,
    timer: Timer,
    now: Elapsed,
  ) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>> {
    let events = self
      .platform
      .tick(&timer, now)
      .map_err(|error| ExecutionError::Tick { timer, error })?;

    self.reserve_wake()?;
    self
      .queue
      .push_front(Queued::Callback(Event::Tick(timer, now)));

    for event in events.into_iter().rev() {
      self.reserve_wake()?;
      self.queue.push_front(Queued::Callback(event));
    }

    Ok(Arrived::Again)
  }
}

fn cleanup_fault<E: fmt::Display, T: fmt::Display>(
  error: &E,
  outcome: &Result<Exit, Box<ExecutionError<E, T>>>,
  to: &mut fmt::Formatter<'_>,
) -> fmt::Result {
  match outcome {
    Ok(Exit::Success) => write!(to, "program cleanup failed: {error}"),
    Ok(Exit::Failure(failure)) => {
      write!(to, "{failure}. Program cleanup also failed: {error}")
    }
    Err(failure) => write!(to, "{failure}. Program cleanup also failed: {error}"),
  }
}

impl<E: fmt::Display, T: fmt::Display> fmt::Display for ExecutionError<E, T> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ExecutionError::Tick {
        timer,
        error: error_2,
      } => write!(to, "timer {} failed: {error}", timer.name, error = error_2),
      ExecutionError::Cleanup {
        error: error_3,
        outcome,
      } => cleanup_fault(error_3, outcome, to),
      ExecutionError::Transition(error_4) => {
        write!(to, "a machine transition failed: {error}", error = error_4)
      }
      ExecutionError::Deadline(deadline) => {
        write!(to, "execution reached its deadline of {deadline:?}")
      }
      ExecutionError::EffectLimit(limit) => {
        write!(to, "execution exceeded {limit} offered effects")
      }
      ExecutionError::QueueLimit(limit) => write!(to, "execution exceeded {limit} pending wakes"),
      ExecutionError::TurnLimit(limit) => {
        write!(to, "the execution exhausted its limit of {limit} turns")
      }
      ExecutionError::Start(error_2) => {
        write!(to, "platform startup failed: {error}", error = error_2)
      }
      ExecutionError::ServiceStart { service, detail } => {
        write!(to, "starting {service}: {detail}")
      }
      ExecutionError::Receive(error_3) => {
        write!(to, "receiving an event failed: {error}", error = error_3)
      }
      ExecutionError::Perform {
        effect,
        error: error_4,
      } => {
        write!(to, "performing {effect:?} failed: {error}", error = error_4)
      }
      ExecutionError::ClockBackwards { previous, current } => write!(
        to,
        "the clock moved backwards from {previous:?} to {current:?}"
      ),
      ExecutionError::InvalidTimer(timer) => {
        write!(to, "timer {} has no future deadline", timer.name)
      }
      ExecutionError::DuplicateJob(job) => {
        write!(
          to,
          "job {} for {} is already in flight",
          job.id.0, job.owner.0
        )
      }
      ExecutionError::JobInvocationsExhausted => {
        to.write_str("the execution exhausted its fork invocation IDs")
      }
    }
  }
}

impl<E: Error + 'static, T: Error + 'static> Error for ExecutionError<E, T> {
  fn source(&self) -> Option<&(dyn Error + 'static)> {
    match self {
      Self::Start(error)
      | Self::Receive(error)
      | Self::Perform { error, .. }
      | Self::Tick { error, .. }
      | Self::Cleanup {
        error,
        outcome: Ok(_),
      } => Some(error),
      Self::Cleanup {
        outcome: Err(failure),
        ..
      } => Some(failure.as_ref()),
      Self::Transition(error) => Some(error),
      Self::TurnLimit(_)
      | Self::Deadline(_)
      | Self::EffectLimit(_)
      | Self::QueueLimit(_)
      | Self::ServiceStart { .. }
      | Self::ClockBackwards { .. }
      | Self::InvalidTimer(_)
      | Self::DuplicateJob(_)
      | Self::JobInvocationsExhausted => None,
    }
  }
}
