//! Linux desktop integration for the platform-independent execution loop.
//!
//! The execution loop lives in `console-program-runtime`, shared with simulation.
//! Both use the same initialization, queued replies, timer subscriptions and
//! stopping rules; only the platform supplies time, arrivals and effect results.
//! GTK panels drive the same program contract through their own toolkit loop.
//!
//! [`Interpreter`] supplies the Linux services for custom effects and events.
//! It returns a reply when the machine can decide how to recover from a failure.
//! Returning `Err` ends the run and invokes [`Interpreter::finish`], which releases
//! the resources acquired by this run, including after a failed `listen`.
//! [`execute`] returns the typed outcome to the caller. [`run`] presents the
//! outcome at the terminal and returns its process exit code.
//! [`for_each`] runs a finite batch of independent service operations with a
//! [`Cores`] limit and returns per-item replies in input order.
//!
//! Linux waits on one channel until an arrival or the earliest timer deadline.
//! The event pool and interpreter's listener feed that channel. An interpreter
//! that listens keeps the program alive until it sends `Tell::end`; otherwise,
//! a program with no remaining subscriptions receives `Event::Stopping` and ends.
//! A listener ending also delivers `Stopping`, so cleanup runs before exit.
//! The platform clock samples both wall and monotonic time. When the event
//! pool reconnects, `Interpreter::connected` can request a state refresh.
//!
//! Timer intervals must have a future deadline. Duplicate subscriptions are
//! idempotent, unsubscribing removes the deadline, and a due timer asks
//! `Interpreter::tick` for pending events before delivering `Event::Tick`.
//! A one-shot subscription expires before those events reach the machine.
//! Repeating timers skip missed intervals rather than replaying a burst.
//!
//! `Effect::Stop` ends the effect batch immediately. Captured commands still
//! run synchronously on Linux; their replies are queued for a later turn.
//! The simulation can script delayed replies without running a command or
//! spending wall-clock time, and refuses incomplete scripts at completion.
//!
//! A fork answers through the same channel as other arrivals. Each child is
//! held by its job key and a pidfd until its reply is received. Shutdown
//! closes the reply channel, cancels the remaining children, and joins their
//! workers so a full channel cannot strand a child or a worker.
//!
//! The subscription worker, the interpreter's listener and job replies share
//! one bounded inbox of [`ARRIVING`] messages. The pool starts its worker only
//! when the first event group is requested. It retries one refused item before
//! reading another. Closing the subscription cancels that retry. Listeners
//! and job workers may wait for room, so [`Tell`] belongs on a producer thread.
//! Sending from the loop itself could wait for that same loop to make room.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
pub mod commands;
mod executables;
mod jobs;
mod reaper;

pub use console_concurrency::{Cores, for_each};

use console_waiting::clock::Instant;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::mpsc::{
  Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};

use commands::Timing;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::Unwritten;
use console_core_effect::portable::{self, Layer, layer};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_state_machine::{EffectDependencies, MultiEffectMachine};
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system_wall_clock::{UnixTime, WallClock, wall_time};
use console_program_contract::services;
use console_program_contract::{
  Answer, Choice, Command, Effect, Elapsed, Event, Exit, ExitStatus, FileWrite, Notification,
  Prompt, Subscription, Task, Timer, WriteAnswer, WriteFailure, WriteStage,
};
use console_program_runtime::commands::{Launch, Streams};
use console_program_runtime::{Completed, ExecutionError, Invocation, Limit, Platform, Wake};
use console_waiting::clock::SystemMonotonicClock;

use console_operating_system_linux_events::subscription::{self, Received, Subscriptions};
use jobs::Tasks;

pub struct Clock {
  began: Instant,
}

pub struct Time {
  pub wall: UnixTime,
  pub monotonic: Instant,
  pub elapsed: Elapsed,
}

impl MonotonicClock for Clock {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock)
  }
}

impl Clock {
  fn started() -> Result<Self, Never> {
    let Ok(began) = console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);
    Ok(Self { began })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn sample<'clock, Dependency: WallClock>(
    &self,
  ) -> impl console_core_effect::portable::Effect<Time, Never, &'clock Dependency> {
    move |clock: &mut &'clock Dependency| {
      let Ok(monotonic) = console_core_time::Effect::run(monotonic_time(), &mut &*self);
      let Ok(wall) = console_core_time::Effect::run(wall_time(), clock);

      Ok(Time {
        wall,
        monotonic,
        elapsed: monotonic.time_since_or_zero(self.began),
      })
    }
  }
}

pub trait Interpreter {
  type Event;
  type Effect: EffectDependencies;
  type Error: std::error::Error + 'static;

  fn interpret(
    &mut self,
    effect: &Self::Effect,
    clock: &Clock,
  ) -> Result<Vec<Event<Self::Event>>, Self::Error>;

  fn tick(
    &mut self,
    _timer: &Timer,
    _since: Elapsed,
  ) -> Result<Vec<Event<Self::Event>>, Self::Error> {
    Ok(Vec::new())
  }

  fn connected(&mut self) -> Result<Option<Self::Event>, Self::Error> {
    Ok(None)
  }

  fn listen(&mut self, _tell: Tell<Self::Event>) -> Result<Subscribed, Self::Error> {
    Ok(Subscribed::No)
  }

  fn finish(&mut self) -> Result<(), Self::Error> {
    Ok(())
  }
}

pub use console_program_runtime::Subscribed;

pub const ARRIVING: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
  Yes,
  Gone,
}

enum Arrived<E> {
  Pool(Received),
  Custom(E),
  Reply(Invocation, Answer),
  Ended(Exit),
}

pub struct Tell<E>(SyncSender<Arrived<E>>);

impl<E> Tell<E> {
  pub fn tell(&self, event: E) -> Result<Delivery, Never> {
    Ok(match self.0.send(Arrived::Custom(event)) {
      Ok(()) => Delivery::Yes,
      Err(_the_loop_has_ended) => Delivery::Gone,
    })
  }

  pub fn end(&self, how: Exit) -> Result<Delivery, Never> {
    Ok(match self.0.send(Arrived::Ended(how)) {
      Ok(()) => Delivery::Yes,
      Err(_the_loop_has_ended) => Delivery::Gone,
    })
  }
}

pub struct Pure;

impl Interpreter for Pure {
  type Event = Never;
  type Effect = Never;
  type Error = Never;

  fn interpret(&mut self, effect: &Never, _clock: &Clock) -> Result<Vec<Event<Never>>, Never> {
    match *effect {}
  }
}

enum Inbox<E> {
  Open {
    receiver: Receiver<Arrived<E>>,
    sender: SyncSender<Arrived<E>>,
    listening: Subscribed,
  },
  Closed,
}

struct Linux<'a, C: Interpreter> {
  called: &'a str,
  interpreter: &'a mut C,
  subscriptions: Subscriptions,
  inbox: Inbox<C::Event>,
  jobs: Tasks,
  commands: commands::Linux,
  clock: Clock,
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<Subject, Context>(
  called: &str,
  input: &Subject::Input,
) -> impl console_core_effect::portable::Effect<ExitCode, Never, Context>
where
  Subject: MultiEffectMachine<Request = Event<Context::Event>, Effect = Effect<Context::Effect>>,
  Context: Interpreter<Event: Send + 'static>,
{
  move |interpreter: &mut Context| {
    let program = execute::<Subject, Context>(called, input);

    match console_program_runtime::Effect::run(program, interpreter) {
      Ok(completed) => ended(called, completed.exit),
      Err(error) => ended(called, Exit::Failure(error.to_string())),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn execute<Subject, Context>(
  called: &str,
  input: &Subject::Input,
) -> impl console_core_effect::portable::Effect<
  Completed<Subject::State>,
  ExecutionError<Context::Error>,
  Context,
>
where
  Subject: MultiEffectMachine<Request = Event<Context::Event>, Effect = Effect<Context::Effect>>,
  Context: Interpreter<Event: Send + 'static>,
{
  move |interpreter: &mut Context| {
    let drivers = layer::succeed(subscription::LocalSubscriptions);
    let platform = PlatformLayer {
      called,
      interpreter,
    };
    let program = console_program_runtime::execute::<Subject, _>(input, Limit::Unbounded);

    portable::Effect::run(drivers.then(platform).provide(program), &mut ())
  }
}

fn offer_pool<E>(
  inbox: &SyncSender<Arrived<E>>,
  received: Received,
) -> Result<subscription::Delivery, Received> {
  match inbox.try_send(Arrived::Pool(received)) {
    Ok(()) => Ok(subscription::Delivery::Sent),
    Err(TrySendError::Full(Arrived::Pool(pending))) => Err(pending),
    Err(TrySendError::Disconnected(_) | TrySendError::Full(_)) => {
      Ok(subscription::Delivery::Closed)
    }
  }
}

#[doc = "An expired wait must leave queued arrivals intact, including after a reconnect."]
fn receive_before<E>(
  inbox: &Receiver<Arrived<E>>,
  remaining: Elapsed,
) -> Result<Arrived<E>, RecvTimeoutError> {
  match remaining {
    Elapsed::ZERO => Err(RecvTimeoutError::Timeout),
    time => inbox.recv_timeout(time),
  }
}

struct PlatformLayer<'a, C> {
  called: &'a str,
  interpreter: &'a mut C,
}

impl<'a, C, S> Layer<Linux<'a, C>, ExecutionError<C::Error>, S> for PlatformLayer<'a, C>
where
  C: Interpreter<Event: Send + 'static>,
  S: subscription::SinkService,
{
  fn provide<A>(
    self,
    program: impl portable::Effect<A, ExecutionError<C::Error>, Linux<'a, C>>,
  ) -> impl portable::Effect<A, ExecutionError<C::Error>, S> {
    portable::Effect::provide_with(program, move |events: &mut S| {
      let PlatformLayer {
        called,
        interpreter,
      } = self;
      let Ok(room) = index(ARRIVING);
      let (telling, arrived) = sync_channel::<Arrived<C::Event>>(room);
      let inbox = telling.clone();
      let connect =
        subscription::connect_to(subscription::Endpoint::Default, &[], move |event| {
          offer_pool(&inbox, event)
        });
      let Ok(subscriptions) = portable::Effect::run(connect, events);
      let Ok(clock) = Clock::started();
      let Ok(commands) = commands::Linux::new(Timing::Inherited);
      Ok(Linux {
        called,
        interpreter,
        subscriptions,
        inbox: Inbox::Open {
          receiver: arrived,
          sender: telling,
          listening: Subscribed::No,
        },
        jobs: Tasks::default(),
        commands,
        clock,
      })
    })
  }
}

impl<C: Interpreter> console_program_runtime::Clock for Linux<'_, C> {
  fn elapsed(&self) -> Result<Elapsed, Never> {
    let Ok(now) = console_core_time::Effect::run(monotonic_time(), &mut &self.clock);
    Ok(now.time_since_or_zero(self.clock.began))
  }
}

impl<C: Interpreter> services::Process<Command, Answer> for Linux<'_, C> {
  type Error = Never;

  fn capture(&mut self, command: &Command) -> Result<Answer, Never> {
    run_command(self.called, &mut self.commands, command, Streams::CAPTURE)
  }

  fn stream(&mut self, command: &Command) -> Result<Answer, Never> {
    run_command(self.called, &mut self.commands, command, Streams::INHERIT)
  }
}

impl<C: Interpreter> services::Terminal<Prompt, Choice, Never> for Linux<'_, C> {
  type Error = Never;

  fn prompt(
    &mut self,
    question: &Prompt,
  ) -> Result<console_core_state_machine::prompt::Answer<Choice, Never>, Never> {
    let Ok(choice) = chose(question);

    Ok(console_core_state_machine::prompt::Answer::Chosen(choice))
  }
}

impl<C: Interpreter> services::Notifications<Notification> for Linux<'_, C> {
  type Error = Never;

  fn notify(&mut self, notification: &Notification) -> Result<(), Never> {
    notify(self.called, &mut self.commands, notification)
  }
}

impl<C: Interpreter> services::Console for Linux<'_, C> {
  type Error = Never;

  #[cfg_attr(
    dylint_lib = "explicit041_no_unsaid_printing",
    allow(
      explicit041_no_unsaid_printing,
      reason = "the Linux platform is the edge that carries Effect::Print out"
    )
  )]
  fn print(&mut self, line: &str) -> Result<(), Never> {
    println!("{line}");
    Ok(())
  }
}

impl<C: Interpreter<Event: Send + 'static>> Linux<'_, C> {
  fn interpret_arrival(
    &mut self,
    arrival: Arrived<C::Event>,
  ) -> Result<Option<Wake<C::Event>>, C::Error> {
    match arrival {
      Arrived::Pool(Received::Connected) => self
        .interpreter
        .connected()
        .map(|event| event.map(|value| Wake::Event(Event::Custom(value)))),
      Arrived::Pool(Received::Event(change)) => Ok(Some(Wake::Event(Event::Modified(change)))),
      Arrived::Custom(event) => Ok(Some(Wake::Event(Event::Custom(event)))),
      Arrived::Reply(invocation, answer) => {
        let Ok(said) = self.jobs.landed(invocation, answer);
        Ok(Some(Wake::ForkReply(invocation, said)))
      }
      Arrived::Ended(exit) => Ok(Some(Wake::Stop(exit))),
    }
  }

  fn start_job(
    &mut self,
    fork: &console_program_contract::Fork,
    invocation: Option<Invocation>,
  ) -> Result<Vec<Event<C::Event>>, Never> {
    Ok(match (&self.inbox, invocation) {
      (Inbox::Open { sender, .. }, Some(issued)) => {
        match self
          .jobs
          .start(self.called, &mut self.commands, fork, issued, sender)
        {
          Ok(()) => Vec::new(),
          Err(answer) => vec![Event::Replied(answer)],
        }
      }
      (Inbox::Closed, _) | (Inbox::Open { .. }, None) => Vec::new(),
    })
  }
}

impl<C: Interpreter<Event: Send + 'static>> Platform for Linux<'_, C> {
  type Event = C::Event;
  type Effect = C::Effect;
  type Error = C::Error;

  fn start(&mut self) -> Result<(), C::Error> {
    match &mut self.inbox {
      Inbox::Open {
        sender, listening, ..
      } => {
        let subscription = self.interpreter.listen(Tell(sender.clone()))?;
        *listening = subscription;
      }
      Inbox::Closed => {}
    }

    Ok(())
  }

  fn listening(&self) -> Result<Subscribed, Never> {
    Ok(match &self.inbox {
      Inbox::Open { listening, .. } => *listening,
      Inbox::Closed => Subscribed::No,
    })
  }

  fn try_receive(&mut self) -> Result<Option<Wake<C::Event>>, C::Error> {
    let Ok(progress) = self.jobs.progress();

    match progress {
      console_concurrency::WorkerState::Pending => return Ok(None),
      console_concurrency::WorkerState::Finished => {}
    }

    let arrived = match &self.inbox {
      Inbox::Open { receiver, .. } => receiver.try_recv(),
      Inbox::Closed => return Ok(Some(Wake::Disconnected)),
    };

    match arrived {
      Ok(item) => self.interpret_arrival(item),
      Err(TryRecvError::Empty) => Ok(None),
      Err(TryRecvError::Disconnected) => Ok(Some(Wake::Disconnected)),
    }
  }

  fn receive(&mut self, deadline: Option<Elapsed>) -> Result<Wake<C::Event>, C::Error> {
    let result = console_core_iteration::iterate(self, |platform| {
      let Ok(now) = console_program_runtime::Clock::elapsed(platform);

      let arrived = match &platform.inbox {
        Inbox::Open { receiver, .. } => receiver,
        Inbox::Closed => return Ok(Step::Halt(Ok(Wake::Disconnected))),
      };

      #[cfg_attr(
        dylint_lib = "explicit057_no_unbounded_wait",
        expect(
          explicit057_no_unbounded_wait,
          reason = "the Linux event loop is the owning waiter. With no timer due it may sleep idle until the next event, while scheduled timers always pass a deadline"
        )
      )]
      let arrival = match deadline {
        Some(due) => match receive_before(arrived, due.within_limits_subtract(now)) {
          Ok(arrived_2) => arrived_2,
          Err(RecvTimeoutError::Timeout) => return Ok(Step::Halt(Ok(Wake::Deadline))),
          Err(RecvTimeoutError::Disconnected) => {
            return Ok(Step::Halt(Ok(Wake::Disconnected)));
          }
        },
        None => match arrived.recv() {
          Ok(arrived_3) => arrived_3,
          Err(_disconnected) => return Ok(Step::Halt(Ok(Wake::Disconnected))),
        },
      };

      Ok(match platform.interpret_arrival(arrival) {
        Ok(Some(wake)) => Step::Halt(Ok(wake)),
        Ok(None) => Step::Again(platform),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    match result {
      Ok(wake) => wake,
      Err(_endless) => Ok(Wake::Disconnected),
    }
  }

  fn perform(
    &mut self,
    effect: &Effect<C::Effect>,
    invocation: Option<Invocation>,
  ) -> Result<Vec<Event<C::Event>>, C::Error> {
    let events = match effect {
      Effect::Run(command) => {
        let Ok(answer) =
          console_core_effect::portable::Effect::run(services::capture(command), self);

        vec![Event::Replied(answer)]
      }
      Effect::Stream(command) => {
        let Ok(answer) =
          console_core_effect::portable::Effect::run(services::stream(command), self);

        vec![Event::Replied(answer)]
      }
      Effect::Fork(fork) => {
        let Ok(replies) = self.start_job(fork, invocation);
        replies
      }
      Effect::Interrupt(job) => {
        let Ok(()) = self.jobs.interrupt(job);

        Vec::new()
      }
      Effect::Prompt(prompt) => {
        let Ok(answer) =
          console_core_effect::portable::Effect::run(services::prompt(prompt), self);

        match answer {
          console_core_state_machine::prompt::Answer::Chosen(choice) => {
            vec![Event::Chosen(choice)]
          }
          console_core_state_machine::prompt::Answer::Cancelled
          | console_core_state_machine::prompt::Answer::Ended
          | console_core_state_machine::prompt::Answer::Corrected(_) => Vec::new(),
        }
      }
      Effect::Spawn(command) => {
        let spawn = console_program_runtime::commands::spawn(
          command,
          Streams {
            stdout: console_program_runtime::commands::Stream::Discard,
            stderr: console_program_runtime::commands::Stream::Inherit,
          },
          Launch::Application,
        );

        match console_program_runtime::Effect::run(spawn, &mut self.commands) {
          Ok(()) => {}
          Err(fault) => console_core_logging::warn!("{}: nothing started: {fault}", self.called),
        }

        Vec::new()
      }
      Effect::Subscribe(Subscription::EventGroup(group)) => {
        let Ok(()) = self.subscriptions.subscribe(group);

        Vec::new()
      }
      Effect::Unsubscribe(Subscription::EventGroup(group)) => {
        let Ok(()) = self.subscriptions.unsubscribe(group);

        Vec::new()
      }
      Effect::Write(write) => {
        let Ok(answer) = wrote(self.called, write);

        vec![Event::Written(answer)]
      }
      Effect::Notify(notification) => {
        let Ok(()) =
          console_core_effect::portable::Effect::run(services::notify(notification), self);

        Vec::new()
      }
      Effect::Print(line) => {
        let Ok(()) = console_core_effect::portable::Effect::run(services::print(line), self);

        Vec::new()
      }
      Effect::Custom(custom) => return self.interpreter.interpret(custom, &self.clock),
      Effect::Subscribe(Subscription::Timer(_) | Subscription::Once(_))
      | Effect::Unsubscribe(Subscription::Timer(_) | Subscription::Once(_))
      | Effect::Stop(_) => Vec::new(),
    };
    Ok(events)
  }

  fn tick(&mut self, timer: &Timer, elapsed: Elapsed) -> Result<Vec<Event<C::Event>>, C::Error> {
    self.interpreter.tick(timer, elapsed)
  }

  fn finish(&mut self, _jobs: &BTreeMap<Task, Invocation>) -> Result<(), C::Error> {
    match self.inbox {
      Inbox::Closed => return Ok(()),
      Inbox::Open { .. } => self.inbox = Inbox::Closed,
    }

    let Ok(()) = self.jobs.finish();

    self.interpreter.finish()
  }
}

fn ended(called: &str, how: Exit) -> Result<ExitCode, Never> {
  Ok(match how {
    Exit::Success => ExitCode::SUCCESS,
    Exit::Failure(fault) => {
      console_core_logging::warn!("{called}: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn run_command(
  called: &str,
  platform: &mut commands::Linux,
  command: &Command,
  streams: Streams,
) -> Result<Answer, Never> {
  let run = console_program_runtime::commands::run(command, streams);

  Ok(match console_program_runtime::Effect::run(run, platform) {
    Ok(answer) => answer,
    Err(fault) => {
      let Ok(name) = command.program.name();

      console_core_logging::warn!("{called}: {name} did not run: {fault}");

      Answer {
        job: None,
        command: command.clone(),
        output: String::new(),
        error_output: fault.to_string(),
        status: ExitStatus::Failure(None),
      }
    }
  })
}

#[cfg_attr(
  dylint_lib = "explicit041_no_unsaid_printing",
  allow(
    explicit041_no_unsaid_printing,
    reason = "a question asked of whoever is at the terminal, whose answer is read back off stdin on the same line -- there is no effect for the half of a conversation that is waiting for a person"
  )
)]
fn chose(prompt: &Prompt) -> Result<Choice, Never> {
  print!("{} ", prompt.message);

  match std::io::Write::flush(&mut std::io::stdout()) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("could not show the prompt: {fault}");

      return Ok(prompt.default);
    }
  }

  let mut said = String::new();
  let terminal = std::io::stdin();

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the interactive prompt waits for the user's line; a timeout must not be reported as a choice, because callers can start recording on any choice"
    )
  )]
  match terminal.read_line(&mut said) {
    Ok(0) => Ok(prompt.default),
    Err(_the_terminal_failed) => Ok(prompt.default),
    Ok(_) => parse_choice(said.trim(), prompt.default),
  }
}

fn parse_choice(said: &str, default: Choice) -> Result<Choice, Never> {
  Ok(match said.to_lowercase().as_str() {
    "y" | "yes" => Choice::Yes,
    "n" | "no" => Choice::No,
    _ => default,
  })
}

fn wrote(called: &str, write: &FileWrite) -> Result<WriteAnswer, Never> {
  let Ok(path) = console_operating_system_unix::file_paths::decode(&write.path);
  let result = LocalFiles::run(console_core_atomic_writes::whole(
    path,
    write.contents.as_ref(),
  ))
  .map_err(|fault| {
    let stage = match &fault {
      Unwritten::Making(_, _) => WriteStage::Create,
      Unwritten::Filling(_, _) => WriteStage::Fill,
      Unwritten::Settling(_, _) => WriteStage::SyncFile,
      Unwritten::Moving(_, _) => WriteStage::Replace,
      Unwritten::Keeping(_, _) => WriteStage::PreserveMetadata,
      Unwritten::Naming(_, _) => WriteStage::SyncDirectory,
      Unwritten::Cleaning(_, _, _) => WriteStage::Cleanup,
    };
    console_core_logging::warn!("{called}: {}: {fault}", path.display());

    WriteFailure {
      stage,
      detail: fault.to_string(),
    }
  });

  Ok(WriteAnswer {
    path: write.path.clone(),
    result,
  })
}

fn notify(
  called: &str,
  platform: &mut commands::Linux,
  notification: &Notification,
) -> Result<(), Never> {
  let Ok(command) = console_operating_system_linux_notifications::Options::default()
    .effect(&notification.summary, notification.body.as_deref());
  let previous = std::mem::replace(&mut platform.timing, Timing::Background);
  let run = console_program_runtime::commands::run(&command, Streams::INHERIT);
  let delivered = console_program_runtime::Effect::run(run, platform);
  platform.timing = previous;

  match delivered {
    Ok(_) => {}
    Err(fault) => {
      console_core_logging::warn!("{called}: nothing was said on the screen: {fault}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod platform_tests {
  use super::*;

  #[test]
  fn a_full_program_inbox_returns_the_event_until_room_opens() {
    let (inbox, reader) = sync_channel::<Arrived<Never>>(1);
    assert!(matches!(
      inbox.try_send(Arrived::Ended(Exit::Success)),
      Ok(())
    ));
    let pending = offer_pool(&inbox, Received::Connected);
    assert!(matches!(pending, Err(Received::Connected)));
    assert!(matches!(
      reader.try_recv(),
      Ok(Arrived::Ended(Exit::Success))
    ));
    assert!(matches!(
      offer_pool(&inbox, Received::Connected),
      Ok(subscription::Delivery::Sent)
    ));
    assert!(matches!(
      reader.try_recv(),
      Ok(Arrived::Pool(Received::Connected))
    ));
    drop(reader);
    assert!(matches!(
      offer_pool(&inbox, Received::Connected),
      Ok(subscription::Delivery::Closed)
    ));
  }

  #[test]
  fn an_elapsed_deadline_preserves_queued_arrivals_and_scope_exit_closes_the_inbox() {
    let mut interpreter = Pure;
    let platform = PlatformLayer {
      called: "test",
      interpreter: &mut interpreter,
    };
    let program = |host: &mut Linux<'_, Pure>| {
      let sender = match &host.inbox {
        Inbox::Open { sender, .. } => sender.clone(),
        Inbox::Closed => return Ok(None),
      };
      assert!(matches!(
        sender.try_send(Arrived::Ended(Exit::Success)),
        Ok(())
      ));
      assert_eq!(host.receive(Some(Elapsed::ZERO)), Ok(Wake::Deadline));
      let future = Elapsed::from_secs(60);
      assert_eq!(host.receive(Some(future)), Ok(Wake::Stop(Exit::Success)));
      assert_eq!(host.try_receive(), Ok(None));
      assert!(matches!(
        sender.try_send(Arrived::Pool(Received::Connected)),
        Ok(())
      ));
      assert!(matches!(
        sender.try_send(Arrived::Ended(Exit::Success)),
        Ok(())
      ));
      assert_eq!(host.try_receive(), Ok(None));
      assert_eq!(host.try_receive(), Ok(Some(Wake::Stop(Exit::Success))));
      Ok(Some(sender))
    };
    let outcome = portable::Effect::run(
      platform.provide(program),
      &mut subscription::LocalSubscriptions,
    );
    assert!(matches!(outcome, Ok(Some(sender)) if matches!(
      sender.try_send(Arrived::Pool(Received::Connected)),
      Err(TrySendError::Disconnected(_))
    )));
  }
}

#[cfg(test)]
mod write_tests {
  use super::*;
  use console_core_bytes::Bytes;
  use console_operating_system_unix::file_paths;
  use std::ffi::OsStr;
  use std::os::unix::ffi::OsStrExt;

  #[test]
  fn a_write_reply_reports_the_target_and_the_stage_that_failed()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("linux-write-reply"),
    )?;
    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "this fixed test filename contains a non-UTF-8 byte but no slash or parent component"
      )
    )]
    let path = folder.join(OsStr::from_bytes(b"report-\xff"));
    let Ok(requested) = file_paths::encode(&path);
    let binary = [0x00, 0x80, 0xff];
    let Ok(payload) = Bytes::copy_from_slice(&binary);
    let answer = wrote(
      "test",
      &FileWrite {
        path: requested.clone(),
        contents: payload,
      },
    )?;
    assert_eq!(
      answer,
      WriteAnswer {
        path: requested,
        result: Ok(())
      }
    );
    let contents = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&path),
    )?;

    assert_eq!(contents, binary);

    let missing_path = path.join("no-file-can-go-here");
    let Ok(missing) = file_paths::encode(&missing_path);
    let failed = wrote(
      "test",
      &FileWrite {
        path: missing.clone(),
        contents: Bytes::from("unsaved".to_string()),
      },
    )?;
    assert_eq!(failed.path, missing);
    assert!(matches!(
      failed.result,
      Err(WriteFailure {
        stage: WriteStage::Create,
        ..
      })
    ));

    Ok(())
  }
}
