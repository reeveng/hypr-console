//! The production execution loop, with the world and its clock handed in.
//!
//! A platform supplies arrivals and carries effects. Linux blocks on a channel;
//! a simulation advances to its next scripted arrival or deadline. Both run
//! these same turns, timer subscriptions, queued replies and stopping rules.
//! A bounded run refuses to pass when its turns run out, and a clock moving
//! backwards is a fault rather than a timer silently moved into the future.
//! The clock supplies monotonic time relative to the start of the run.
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
use alloc::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};
use alloc::string::String;
use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use core::error::Error;
use core::fmt;

use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Transition};
use console_program_contract::{
  Answer, Effect, EffectKind, Elapsed, Event, EventGroup, Exit, Subscription, Task, Timer,
};

use crate::jobs::{StartError, Tasks};
use crate::{Invocation, ReplyStatus, Subscribed};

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

pub trait TransitionExecutor<M: Machine> {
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

impl<M: Machine> TransitionExecutor<M> for Inline {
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

#[derive(Clone, Copy)]
enum Cadence {
  Once,
  Repeating,
}

#[derive(Clone, Copy)]
struct ScheduledTimer {
  due: Elapsed,
  cadence: Cadence,
}

struct Execution<'a, S, P: Platform> {
  state: S,
  platform: &'a mut P,
  queue: VecDeque<Wake<P::Event>>,
  timers: BTreeMap<(&'static str, Elapsed), ScheduledTimer>,
  subscriptions: BTreeSet<EventGroup>,
  jobs: &'a mut Tasks,
  previous: Elapsed,
  turns: u64,
  offered: u64,
  limit: Limit,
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
  MachineDriver:
    Machine<Request = Event<ProgramPlatform::Event>, Effect = Effect<ProgramPlatform::Effect>>,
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
  MachineDriver:
    Machine<Request = Event<ProgramPlatform::Event>, Effect = Effect<ProgramPlatform::Effect>>,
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
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let mut jobs = Tasks::default();
  let result = match platform.start() {
    Ok(()) => run_loop::<M, P, X>(input, platform, &mut jobs, limit, transitions),
    Err(error) => Err(ExecutionError::Start(error)),
  };

  match platform.finish(&jobs.live) {
    Ok(()) => result,
    Err(error) => Err(ExecutionError::Cleanup {
      error,
      outcome: result.map(|completed| completed.exit).map_err(Box::new),
    }),
  }
}

fn step_turn<'a, 'runner, M, P, X>(
  running: Execution<'a, M::State, P>,
  runner: &'runner mut X,
) -> Result<
  Step<(Execution<'a, M::State, P>, &'runner mut X), RunResult<M::State, P::Error, X::Error>>,
  Never,
>
where
  P: Platform,
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  Ok(match turn::<M, P, X>(running, runner) {
    Ok(Step::Again(next)) => Step::Again((next, runner)),
    Ok(Step::Halt(completed)) => Step::Halt(Ok(completed)),
    Err(error) => Step::Halt(Err(error)),
  })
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
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  let initialized = transitions
    .initialize(input)
    .map_err(ExecutionError::Transition)?;
  let Ok(previous) = platform.elapsed();
  let mut execution = Execution {
    state: initialized.state,
    platform,
    queue: VecDeque::new(),
    timers: BTreeMap::new(),
    subscriptions: BTreeSet::new(),
    jobs,
    previous,
    turns: 0,
    offered: 0,
    limit,
  };
  let ending = execution.carry(&initialized.effects)?;

  match ending {
    Some(exit) => {
      let Ok(completed) = execution.complete(exit);

      return Ok(completed);
    }
    None => {}
  }

  execution.enqueue(Wake::Event(Event::Opened))?;

  let stepped = console_core_iteration::iterate((execution, transitions), |(running, runner)| {
    step_turn::<M, P, X>(running, runner)
  });

  finish_steps(stepped)
}

enum Idle {
  Disconnected,
  Waiting,
}

impl From<bool> for Idle {
  fn from(disconnected: bool) -> Self {
    match disconnected {
      true => Self::Disconnected,
      false => Self::Waiting,
    }
  }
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

fn under_turns<E, T>(
  UnderTurnsArguments { turns, maximum }: UnderTurnsArguments,
) -> Result<(), ExecutionError<E, T>> {
  match turns.cmp(&maximum) {
    core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
      Err(ExecutionError::TurnLimit(maximum))
    }
    core::cmp::Ordering::Less => Ok(()),
  }
}

struct UnderTurnsArguments {
  turns: u64,
  maximum: u64,
}

fn within_limit<S, P, T>(
  execution: &Execution<'_, S, P>,
) -> Result<(), ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match execution.limit {
    Limit::Turns(maximum) | Limit::Budget { turns: maximum, .. } => {
      under_turns(self::UnderTurnsArguments {
        turns: execution.turns,
        maximum,
      })
    }
    Limit::Unbounded => Ok(()),
  }
}

enum Due {
  Fired,
  Idle,
}

enum Arrived<E> {
  Wake(Wake<E>),
  Again,
}

enum Heard<E> {
  Again,
  Event(Event<E>, Option<Exit>),
}

fn fire_due<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Due, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let now = execution.now()?;
  let due = execution
    .timers
    .iter()
    .reject(|(_timer, scheduled)| scheduled.due > now)
    .min_by_key(|(_timer, scheduled)| scheduled.due)
    .map(|((name, interval), scheduled)| {
      let timer = Timer {
        name,
        interval: *interval,
      };

      (timer, scheduled.cadence)
    });

  match due {
    Some((timer, cadence)) => {
      let Ok(()) = execution.fired(timer, cadence, now);
      let events = execution
        .platform
        .tick(&timer, now)
        .map_err(|error| ExecutionError::Tick { timer, error })?;

      for event in events {
        execution.enqueue(Wake::Event(event))?;
      }

      execution.enqueue(Wake::Event(Event::Tick(timer, now)))?;

      Ok(Due::Fired)
    }
    None => Ok(Due::Idle),
  }
}

fn idle_state<S, P: Platform>(
  execution: &Execution<'_, S, P>,
  listening: Subscribed,
) -> Result<Idle, Never> {
  Ok(Idle::from(matches!(
    (
      &(
        execution.timers.len(),
        execution.subscriptions.len(),
        execution.jobs.live.len()
      ),
      listening
    ),
    ((0, 0, 0), Subscribed::No)
  )))
}

fn idle_wake<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Wake<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let Ok(listening) = execution.platform.listening();
  let Ok(idle) = idle_state(execution, listening);

  match idle {
    Idle::Disconnected => Ok(Wake::Disconnected),
    Idle::Waiting => {
      let cutoff = match execution.limit {
        Limit::Budget { deadline, .. } => Some(deadline),
        Limit::Turns(_) | Limit::Unbounded => None,
      };
      let deadline = execution
        .timers
        .values()
        .map(|scheduled| scheduled.due)
        .chain(cutoff)
        .min();

      execution
        .platform
        .receive(deadline)
        .map_err(ExecutionError::Receive)
    }
  }
}

fn wake_when_idle<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let fired = fire_due(execution)?;

  match fired {
    Due::Fired => Ok(Arrived::Again),
    Due::Idle => {
      let wake = idle_wake(execution)?;

      Ok(Arrived::Wake(wake))
    }
  }
}

fn next_wake<S, P, T>(
  execution: &mut Execution<'_, S, P>,
) -> Result<Arrived<P::Event>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match execution.queue.pop_front() {
    Some(wake) => Ok(Arrived::Wake(wake)),
    None => wake_when_idle(execution),
  }
}

fn event_wake<E>(event: Event<E>) -> Result<Heard<E>, Never> {
  Ok(match event {
    Event::Replied(Answer { job: Some(_), .. }) => Heard::Again,
    Event::Opened
    | Event::Modified(_)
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
      let Ok(returned) = event_wake(event);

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
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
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
      let Ok(completed) = advanced.complete(exit_2);

      Ok(Step::Halt(completed))
    }
    (None, TurnState::Stopping) => {
      let Ok(completed) = advanced.complete(Exit::Success);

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
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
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
  M: Machine<Request = Event<P::Event>, Effect = Effect<P::Effect>>,
  X: TransitionExecutor<M>,
{
  within_limit(&execution)?;
  execution.turns = execution.turns.within_limits_add(1);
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

enum TimerAction {
  Schedule(Timer, Cadence),
  Drop(Timer),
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

fn run_timer<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  action: TimerAction,
) -> Result<(), ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match action {
    TimerAction::Schedule(timer, cadence) => execution.schedule(timer, cadence),
    TimerAction::Drop(timer) => {
      let _ = execution.timers.remove(&(timer.name, timer.interval));

      Ok(())
    }
  }
}

fn apply_timer<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  effect: &Effect<P::Effect>,
) -> Result<Option<Carried>, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let action = match effect {
    Effect::Subscribe(Subscription::Timer(timer)) => {
      TimerAction::Schedule(*timer, Cadence::Repeating)
    }
    Effect::Subscribe(Subscription::Once(timer)) => TimerAction::Schedule(*timer, Cadence::Once),
    Effect::Unsubscribe(Subscription::Timer(timer) | Subscription::Once(timer)) => {
      TimerAction::Drop(*timer)
    }
    Effect::Run(_)
    | Effect::Stream(_)
    | Effect::Fork(_)
    | Effect::Interrupt(_)
    | Effect::Prompt(_)
    | Effect::Spawn(_)
    | Effect::Subscribe(Subscription::EventGroup(_))
    | Effect::Unsubscribe(Subscription::EventGroup(_))
    | Effect::Write(_)
    | Effect::Notify(_)
    | Effect::Print(_)
    | Effect::Stop(_)
    | Effect::Custom(_) => return Ok(None),
  };
  run_timer(execution, action)?;

  Ok(Some(Carried::Skip))
}

fn other_effect<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  effect: &Effect<P::Effect>,
) -> Result<Carried, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  match effect {
    Effect::Stop(exit) => Ok(Carried::Stop(exit.clone())),
    Effect::Subscribe(Subscription::EventGroup(group)) => {
      let _ = execution.subscriptions.insert(group.clone());

      Ok(Carried::Ready(None))
    }
    Effect::Unsubscribe(Subscription::EventGroup(group)) => {
      let _ = execution.subscriptions.remove(group);

      Ok(Carried::Ready(None))
    }
    Effect::Fork(fork) => fork_invocation(execution, fork.job),
    Effect::Run(_)
    | Effect::Stream(_)
    | Effect::Interrupt(_)
    | Effect::Prompt(_)
    | Effect::Spawn(_)
    | Effect::Write(_)
    | Effect::Notify(_)
    | Effect::Print(_)
    | Effect::Custom(_)
    | Effect::Subscribe(Subscription::Timer(_) | Subscription::Once(_))
    | Effect::Unsubscribe(Subscription::Timer(_) | Subscription::Once(_)) => {
      Ok(Carried::Ready(None))
    }
  }
}

fn prepare<S, P, T>(
  execution: &mut Execution<'_, S, P>,
  effect: &Effect<P::Effect>,
) -> Result<Carried, ExecutionError<P::Error, T>>
where
  P: Platform,
{
  let skipped = apply_timer(execution, effect)?;

  match skipped {
    Some(carried) => Ok(carried),
    None => other_effect(execution, effect),
  }
}

impl<S, P: Platform> Execution<'_, S, P> {
  fn enqueue<T>(&mut self, wake: Wake<P::Event>) -> Result<(), ExecutionError<P::Error, T>> {
    match self.limit {
      Limit::Budget { queued, .. } => {
        let used =
          u32::try_from(self.queue.len()).map_err(|_| ExecutionError::QueueLimit(queued))?;
        (used < queued)
          .then_some(())
          .ok_or(ExecutionError::QueueLimit(queued))?;
      }
      Limit::Turns(_) | Limit::Unbounded => {}
    }

    self.queue.push_back(wake);
    Ok(())
  }

  fn check_time<T>(&mut self) -> Result<(), ExecutionError<P::Error, T>> {
    match self.limit {
      Limit::Budget { .. } => self.now().map(|_| ()),
      Limit::Turns(_) | Limit::Unbounded => Ok(()),
    }
  }

  fn complete(self, exit: Exit) -> Result<Completed<S>, Never> {
    Ok(Completed {
      state: self.state,
      exit,
      turns: self.turns,
    })
  }

  fn now<T>(&mut self) -> Result<Elapsed, ExecutionError<P::Error, T>> {
    let Ok(current) = self.platform.elapsed();

    match current.cmp(&self.previous) {
      core::cmp::Ordering::Less => Err(ExecutionError::ClockBackwards {
        previous: self.previous,
        current,
      }),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        self.previous = current;

        match self.limit {
          Limit::Budget { deadline, .. } => (current < deadline)
            .then_some(current)
            .ok_or(ExecutionError::Deadline(deadline)),
          Limit::Turns(_) | Limit::Unbounded => Ok(current),
        }
      }
    }
  }

  fn carry<T>(
    &mut self,
    effects: &[Effect<P::Effect>],
  ) -> Result<Option<Exit>, ExecutionError<P::Error, T>> {
    self.check_time()?;

    match self.limit {
      Limit::Budget {
        effects: maximum, ..
      } => {
        let count =
          u64::try_from(effects.len()).map_err(|_| ExecutionError::EffectLimit(maximum))?;
        let offered = self
          .offered
          .checked_add(count)
          .reject(|total| *total > maximum)
          .ok_or(ExecutionError::EffectLimit(maximum))?;
        self.offered = offered;
      }
      Limit::Turns(_) | Limit::Unbounded => {}
    }

    let Ok(()) = self.platform.effects(effects);

    for effect in effects {
      self.check_time()?;
      let ending = self.carry_one(effect)?;
      self.check_time()?;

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
    let carried = prepare(self, effect)?;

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

  fn schedule<T>(
    &mut self,
    timer: Timer,
    cadence: Cadence,
  ) -> Result<(), ExecutionError<P::Error, T>> {
    let now = self.now()?;

    match self.timers.entry((timer.name, timer.interval)) {
      Entry::Occupied(_) => {}
      Entry::Vacant(entry) => {
        let due = now
          .checked_add(timer.interval)
          .reject(|_due| timer.interval.is_zero())
          .ok_or(ExecutionError::InvalidTimer(timer))?;

        let _ = entry.insert(ScheduledTimer { due, cadence });
      }
    }

    Ok(())
  }

  fn fired(&mut self, timer: Timer, cadence: Cadence, now: Elapsed) -> Result<(), Never> {
    let next = match cadence {
      Cadence::Once => None,
      Cadence::Repeating => now.checked_add(timer.interval),
    };

    match next {
      Some(due) => {
        let _ = self.timers.insert(
          (timer.name, timer.interval),
          ScheduledTimer { due, cadence },
        );
      }
      None => {
        let _ = self.timers.remove(&(timer.name, timer.interval));
      }
    }

    Ok(())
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
