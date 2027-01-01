//! Timers, replies and shutdown driven through the production execution loop.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use std::cell::Cell;
use std::error::Error;
use std::io;
use std::sync::mpsc;
use std::thread;

use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::{
  Answer, Command, Effect, EffectKind, Event, Exit, ExitStatus, Fork, JobId, JobOwner,
  Subscription, Task, Timer, WriteAnswer,
};
use console_program_contract::{FilePath, FileWrite, WriteFailure, WriteStage};
use console_program_lifetime::threads;
use console_program_runtime::simulation::{After, Expected, Simulation, SimulationError};
use console_program_runtime::{
  Clock, ExecutionError, Inline, Invocation, Limit, PlacementError, Platform, Seeded, Services,
  Subscribed, TransitionExecutor, Wake, execute, execute_with,
};

const EARLY: Timer = Timer {
  name: "early",
  interval: Duration::from_secs(1),
};
const LATE: Timer = Timer {
  name: "late",
  interval: Duration::from_secs(30),
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Work {
  Record(u32),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Record(_) => &[],
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
  Effects(Vec<Effect<Work>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repeat {
  Once,
  Forever,
  Until(Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rules {
  initialized: Vec<Effect<Work>>,
  opened: Vec<Effect<Work>>,
  stopping: Vec<Effect<Work>>,
  repeat: Repeat,
}

impl Default for Rules {
  fn default() -> Self {
    Rules {
      initialized: Vec::new(),
      opened: Vec::new(),
      stopping: Vec::new(),
      repeat: Repeat::Once,
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
struct State {
  rules: Rules,
  answers: Vec<Answer>,
  writes: Vec<WriteAnswer>,
  stopping: u32,
}

struct Program;

#[doc = "Owner = the simulation harness owns the scripted event list"]
#[doc = "Lifetime = 1 turn per simulated event"]
#[doc = "Cost = 1 script batch per event"]
#[doc = "Failure = record failure in the test world"]
#[doc = "Recovery = reset the test world for each run"]
#[doc = "Late events = the simulator controls event order and termination"]
#[doc = "Authorize Initialize by test script -> Custom, Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
#[doc = "Authorize Chosen by simulation -> none"]
#[doc = "Authorize Custom by test script -> Custom, Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
#[doc = "Authorize Modified by simulation -> none"]
#[doc = "Authorize Opened by test script -> Custom, Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
#[doc = "Authorize Replied by simulation -> none"]
#[doc = "Authorize Stopping by test script -> Custom, Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
#[doc = "Authorize Tick by simulated timer -> Subscribe, Unsubscribe"]
#[doc = "Authorize Written by simulation -> none"]
impl MultiEffectMachine for Program {
  type Input = Rules;
  type State = State;
  type Request = Event<Request>;
  type Effect = Effect<Work>;

  fn initialize(
    input: &Rules,
    _previous: Option<State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let Ok(()) = effects.offer_all(input.initialized.clone());

    Ok(State {
      rules: input.clone(),
      answers: Vec::new(),
      writes: Vec::new(),
      stopping: 0,
    })
  }

  fn handle(
    mut state: State,
    event: Event<Request>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    match event {
      Event::Opened => {
        let Ok(()) = effects.offer_all(state.rules.opened.clone());
      }
      Event::Tick(timer, elapsed) => {
        let Ok(()) = on_tick(&state, timer, elapsed, effects);
      }
      Event::Custom(Request::Effects(requested)) => {
        let Ok(()) = effects.offer_all(requested);
      }
      Event::Replied(answer) => state.answers.push(answer),
      Event::Written(answer) => state.writes.push(answer),
      Event::Stopping => {
        state.stopping = state.stopping.within_limits_add(1);
        let Ok(()) = effects.offer_all(state.rules.stopping.clone());
      }
      Event::Chosen(_) | Event::Modified(_) => {}
    }

    Ok(state)
  }
}

fn on_tick(
  state: &State,
  timer: Timer,
  elapsed: Duration,
  effects: &mut impl EffectCollector<Effect<Work>>,
) -> Result<(), Never> {
  match state.rules.repeat {
    Repeat::Once => effects.offer(Effect::Unsubscribe(Subscription::Timer(timer))),
    Repeat::Until(end) => match elapsed.cmp(&end) {
      core::cmp::Ordering::Less => effects.offer(Effect::Subscribe(Subscription::Once(timer))),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Ok(()),
    },
    Repeat::Forever => Ok(()),
  }
}

#[test]
fn timers_run_in_deadline_order_and_thirty_seconds_cost_no_wall_clock_wait()
-> Result<(), Box<dyn Error>> {
  let rules = Rules {
    initialized: vec![
      Effect::Subscribe(Subscription::Timer(LATE)),
      Effect::Subscribe(Subscription::Timer(EARLY)),
    ],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let program = execute::<Program, _>(&rules, Limit::Turns(20));
  let result = console_program_runtime::Effect::run(program, &mut world)?;

  world.finish()?;

  assert_eq!(
    world.events,
    vec![
      Event::Opened,
      Event::Tick(EARLY, Duration::from_secs(1)),
      Event::Tick(LATE, Duration::from_secs(30)),
      Event::Stopping
    ]
  );
  assert_eq!(world.elapsed(), Ok(Duration::from_secs(30)));
  assert_eq!(result.exit, Exit::Success);

  Ok(())
}

#[test]
fn subscribing_twice_does_not_create_two_ticks() -> Result<(), Box<dyn Error>> {
  let rules = Rules {
    initialized: vec![
      Effect::Subscribe(Subscription::Timer(EARLY)),
      Effect::Subscribe(Subscription::Timer(EARLY)),
    ],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let _completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut world,
  )?;

  assert_eq!(
    world.events,
    vec![
      Event::Opened,
      Event::Tick(EARLY, Duration::from_secs(1)),
      Event::Stopping
    ]
  );

  Ok(())
}

#[test]
fn a_one_shot_can_be_scheduled_again_from_its_tick_and_expires_after_the_last_tick()
-> Result<(), Box<dyn Error>> {
  let once = Effect::Subscribe(Subscription::Once(EARLY));
  let rules = Rules {
    initialized: vec![
      once.clone(),
      once,
      Effect::Subscribe(Subscription::Timer(EARLY)),
    ],
    repeat: Repeat::Until(Duration::from_secs(2)),
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut world,
  )?;

  assert_eq!(
    world.events,
    [
      Event::Opened,
      Event::Tick(EARLY, Duration::from_secs(1)),
      Event::Tick(EARLY, Duration::from_secs(2)),
      Event::Stopping,
    ]
  );
  assert_eq!(completed.exit, Exit::Success);

  Ok(())
}

#[test]
fn an_unsubscribed_timer_never_fires() -> Result<(), Box<dyn Error>> {
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Once(EARLY))],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::Yes);

  world.schedule(
    Duration::from_millis(100),
    Wake::Event(Event::Custom(Request::Effects(vec![Effect::Unsubscribe(
      Subscription::Once(EARLY),
    )]))),
  )?;
  world.schedule(Duration::from_secs(2), Wake::Disconnected)?;

  let _completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut world,
  )?;

  world.finish()?;

  assert!(
    world
      .events
      .iter()
      .all(|event| !matches!(event, Event::Tick(_, _)))
  );
  assert_eq!(world.elapsed(), Ok(Duration::from_secs(2)));

  Ok(())
}

#[test]
fn a_failed_effect_delivers_its_reply_at_the_scripted_time() -> Result<(), Box<dyn Error>> {
  let Ok(command) =
    Command::external(console_device_external_programs::Program::Curl, &["a search"]);
  let answer = Answer {
    job: None,
    command: command.clone(),
    output: String::new(),
    error_output: "offline".to_string(),
    status: ExitStatus::Failure(Some(1)),
  };
  let rules = Rules {
    opened: vec![Effect::Run(command.clone())],
    ..Rules::default()
  };
  let expected = Expected {
    effect: Effect::Run(command),
    replies: vec![After {
      delay: Duration::from_secs(5),
      event: Event::Replied(answer.clone()),
    }],
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![expected], Subscribed::Yes);

  world.schedule(Duration::from_secs(6), Wake::Disconnected)?;

  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut world,
  )?;

  world.finish()?;

  assert_eq!(completed.state.answers, vec![answer]);
  assert_eq!(completed.state.stopping, 1);
  assert_eq!(world.elapsed(), Ok(Duration::from_secs(6)));

  Ok(())
}

#[test]
fn a_write_failure_is_delivered_to_the_machine() -> Result<(), Box<dyn Error>> {
  let write = FileWrite {
    path: FilePath::from("report"),
    contents: Bytes::from("ready".to_string()),
  };
  let failed = WriteAnswer {
    path: write.path.clone(),
    result: Err(WriteFailure {
      stage: WriteStage::Fill,
      detail: "disk full".to_string(),
    }),
  };
  let effect = Effect::Write(write);
  let rules = Rules {
    opened: vec![effect.clone()],
    ..Rules::default()
  };
  let expected = Expected {
    effect,
    replies: vec![After {
      delay: Duration::ZERO,
      event: Event::Written(failed.clone()),
    }],
  };
  let mut world = Simulation::<Request, Work>::new(vec![expected], Subscribed::No)?;
  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut world,
  )?;

  assert_eq!(completed.state.writes, [failed]);
  assert_eq!(completed.state.stopping, 1);

  Ok(())
}

#[test]
fn a_stop_is_a_terminal_effect_and_nothing_after_it_runs() -> Result<(), Box<dyn Error>> {
  let rules = Rules {
    opened: vec![
      Effect::Custom(Work::Record(1)),
      Effect::Stop(Exit::Success),
      Effect::Custom(Work::Record(2)),
    ],
    ..Rules::default()
  };
  let expected = Expected {
    effect: Effect::Custom(Work::Record(1)),
    replies: Vec::new(),
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![expected], Subscribed::No);
  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(10)),
    &mut world,
  )?;

  world.finish()?;

  assert_eq!(completed.exit, Exit::Success);
  assert_eq!(world.events, vec![Event::Opened]);

  Ok(())
}

#[test]
fn a_source_stopping_runs_cleanup_and_preserves_its_failure() -> Result<(), Box<dyn Error>> {
  let rules = Rules {
    stopping: vec![Effect::Custom(Work::Record(7)), Effect::Stop(Exit::Success)],
    ..Rules::default()
  };
  let expected = Expected {
    effect: Effect::Custom(Work::Record(7)),
    replies: Vec::new(),
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![expected], Subscribed::Yes);
  let failure = Exit::Failure("input device disconnected".to_string());

  world.schedule(Duration::ZERO, Wake::Stop(failure.clone()))?;

  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(10)),
    &mut world,
  )?;

  world.finish()?;

  assert_eq!(completed.state.stopping, 1);
  assert_eq!(completed.exit, failure);
  assert_eq!(world.events, vec![Event::Opened, Event::Stopping]);

  Ok(())
}

#[test]
fn arrivals_at_the_same_time_keep_their_producers_order() -> Result<(), Box<dyn Error>> {
  let expected = vec![
    Expected {
      effect: Effect::Custom(Work::Record(1)),
      replies: Vec::new(),
    },
    Expected {
      effect: Effect::Custom(Work::Record(2)),
      replies: Vec::new(),
    },
  ];
  let Ok(mut world) = Simulation::<Request, Work>::new(expected, Subscribed::Yes);

  for value in [1, 2] {
    world.schedule(
      Duration::from_secs(1),
      Wake::Event(Event::Custom(Request::Effects(vec![Effect::Custom(
        Work::Record(value),
      )]))),
    )?;
  }

  world.schedule(Duration::from_secs(1), Wake::Disconnected)?;

  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&Rules::default(), Limit::Turns(10)),
    &mut world,
  )?;

  world.finish()?;

  assert_eq!(completed.state.stopping, 1);

  Ok(())
}

#[test]
fn missing_arrivals_fail_instead_of_hanging() {
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::Yes);
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&Rules::default(), Limit::Turns(10)),
    &mut world,
  );

  assert!(matches!(
    result,
    Err(ExecutionError::Receive(SimulationError::MissingArrival))
  ));
}

#[test]
fn unexpected_effects_fail_instead_of_being_stubbed_as_success() {
  let rules = Rules {
    opened: vec![Effect::Custom(Work::Record(1))],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(10)),
    &mut world,
  );

  assert!(matches!(
    result,
    Err(ExecutionError::Perform {
      effect: EffectKind::Custom,
      error: SimulationError::UnexpectedEffect(0),
    })
  ));
}

#[test]
fn unfinished_scripts_cannot_be_reported_as_complete() {
  let expected = Expected {
    effect: Effect::Custom(Work::Record(1)),
    replies: Vec::new(),
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![expected], Subscribed::No);
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&Rules::default(), Limit::Turns(10)),
    &mut world,
  );

  assert_eq!(
    result.map(|_completed| ()),
    Err(ExecutionError::Cleanup {
      error: SimulationError::Unfinished {
        effects: 1,
        arrivals: 0
      },
      outcome: Ok(Exit::Success),
    })
  );
}

#[test]
fn cleanup_preserves_a_runtime_failure_and_a_program_exit() {
  let remaining = Expected {
    effect: Effect::Custom(Work::Record(1)),
    replies: Vec::new(),
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![remaining.clone()], Subscribed::No);

  assert_eq!(
    console_program_runtime::Effect::run(
      execute::<Program, _>(&Rules::default(), Limit::Turns(0)),
      &mut world
    )
    .map(|_| ()),
    Err(ExecutionError::Cleanup {
      error: SimulationError::Unfinished {
        effects: 1,
        arrivals: 0
      },
      outcome: Err(Box::new(ExecutionError::TurnLimit(0))),
    })
  );

  let exit = Exit::Failure("the program refused to continue".to_string());
  let rules = Rules {
    initialized: vec![Effect::Stop(exit.clone())],
    ..Rules::default()
  };
  let Ok(mut world_2) = Simulation::<Request, Work>::new(vec![remaining], Subscribed::No);

  assert_eq!(
    console_program_runtime::Effect::run(
      execute::<Program, _>(&rules, Limit::Turns(10)),
      &mut world_2
    )
    .map(|_| ()),
    Err(ExecutionError::Cleanup {
      error: SimulationError::Unfinished {
        effects: 1,
        arrivals: 0
      },
      outcome: Ok(exit),
    })
  );
}

#[test]
fn a_program_that_never_stops_exhausts_its_turn_limit() {
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Timer(EARLY))],
    repeat: Repeat::Forever,
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(12)),
    &mut world,
  );

  assert!(matches!(result, Err(ExecutionError::TurnLimit(12))));
}

#[test]
fn a_zero_interval_timer_fails_instead_of_spinning() {
  let zero = Timer {
    name: "zero",
    interval: Duration::ZERO,
  };
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Timer(zero))],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(12)),
    &mut world,
  );

  assert_eq!(
    result.map(|_completed| ()),
    Err(ExecutionError::InvalidTimer(zero))
  );
}

#[test]
fn initialization_replies_are_delivered_before_opening() -> Result<(), Box<dyn Error>> {
  let Ok(command) =
    Command::external(console_device_external_programs::Program::Curl, &["a search"]);
  let answer = Answer {
    job: None,
    command: command.clone(),
    output: "ready".to_string(),
    error_output: String::new(),
    status: ExitStatus::Success,
  };
  let rules = Rules {
    initialized: vec![Effect::Run(command.clone())],
    opened: vec![Effect::Stop(Exit::Success)],
    ..Rules::default()
  };
  let expected = Expected {
    effect: Effect::Run(command),
    replies: vec![After {
      delay: Duration::ZERO,
      event: Event::Replied(answer.clone()),
    }],
  };
  let Ok(mut world) = Simulation::<Request, Work>::new(vec![expected], Subscribed::No);
  let completed = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(10)),
    &mut world,
  )?;

  assert_eq!(completed.state.answers, vec![answer.clone()]);
  assert_eq!(world.events, vec![Event::Replied(answer), Event::Opened]);

  Ok(())
}

struct Worker<'a>(&'a mut Vec<Event<Request>>);

fn run_on_worker(
  work: impl FnOnce() -> Result<Transition<State, Effect<Work>>, Never> + Send + 'static,
) -> io::Result<Transition<State, Effect<Work>>> {
  let (reply, finished) = mpsc::sync_channel(1);
  let worker = threads::LocalThreads::run(threads::spawn(thread::Builder::new(), move || {
    let Ok(transition) = work();
    let _receiver_may_have_left = reply.try_send(transition);
  }))?;
  let Ok(()) = threads::let_go(worker);

  finished
    .recv_timeout(Duration::from_secs(10))
    .map_err(io::Error::other)
}

impl TransitionExecutor<Program> for Worker<'_> {
  type Error = io::Error;

  fn initialize(&mut self, rules: &Rules) -> Result<Transition<State, Effect<Work>>, io::Error> {
    let rules_2 = rules.clone();

    run_on_worker(move || Program::initial_transition(&rules_2, None))
  }

  fn transition(
    &mut self,
    state: State,
    request: Event<Request>,
  ) -> Result<Transition<State, Effect<Work>>, io::Error> {
    self.0.push(request.clone());

    run_on_worker(move || Program::transition(state, request))
  }
}

#[test]
fn seeded_placement_preserves_state_and_the_ordered_effect_loop() -> Result<(), Box<dyn Error>> {
  let Ok(command) = Command::external(console_device_external_programs::Program::True, &[]);
  let answer = Answer {
    job: None,
    command: command.clone(),
    output: String::new(),
    error_output: String::new(),
    status: ExitStatus::Success,
  };
  let record = Effect::Run(command);
  let rules = Rules {
    opened: vec![record.clone(), Effect::Subscribe(Subscription::Once(EARLY))],
    repeat: Repeat::Until(Duration::from_secs(2)),
    ..Rules::default()
  };
  let script = vec![Expected {
    effect: record,
    replies: vec![After {
      delay: Duration::ZERO,
      event: Event::Replied(answer.clone()),
    }],
  }];
  let Ok(mut inline) = Simulation::new(script.clone(), Subscribed::No);
  let Ok(mut switching) = Simulation::new(script.clone(), Subscribed::No);
  let Ok(mut replay) = Simulation::new(script, Subscribed::No);
  let mut on_worker = Vec::new();
  let mut replay_worker = Vec::new();
  let Ok(mut schedule) = Seeded::new(0, Inline, Worker(&mut on_worker));
  let Ok(mut repeated) = Seeded::new(0, Inline, Worker(&mut replay_worker));
  let original = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(20)),
    &mut inline,
  )?;
  let moved = console_program_runtime::Effect::run(
    execute_with::<Program, _, _>(&rules, Limit::Turns(20)),
    &mut Services {
      platform: &mut switching,
      transitions: &mut schedule,
    },
  )?;
  let replayed = console_program_runtime::Effect::run(
    execute_with::<Program, _, _>(&rules, Limit::Turns(20)),
    &mut Services {
      platform: &mut replay,
      transitions: &mut repeated,
    },
  )?;

  assert_eq!(
    on_worker,
    [
      Event::Replied(answer.clone()),
      Event::Tick(EARLY, Duration::from_secs(2))
    ],
  );
  assert_eq!(original, moved);
  assert_eq!(moved.state.answers, [answer]);
  assert_eq!(inline.events, switching.events);
  assert_eq!(inline.effects, switching.effects);
  assert_eq!(moved, replayed);
  assert_eq!(switching.events, replay.events);
  assert_eq!(switching.effects, replay.effects);
  assert_eq!(on_worker, replay_worker);

  Ok(())
}

struct Failing;

impl TransitionExecutor<Program> for Failing {
  type Error = io::Error;

  fn initialize(&mut self, _rules: &Rules) -> Result<Transition<State, Effect<Work>>, io::Error> {
    Err(io::Error::other("the executor could not initialize"))
  }

  fn transition(
    &mut self,
    _state: State,
    _request: Event<Request>,
  ) -> Result<Transition<State, Effect<Work>>, io::Error> {
    Err(io::Error::other("the executor could not transition"))
  }
}

#[test]
fn a_transition_failure_still_cleans_up_outstanding_jobs() -> Result<(), Box<dyn Error>> {
  let Ok(command) = Command::external(console_device_external_programs::Program::Curl, &[]);
  let job = Task {
    owner: JobOwner("test"),
    id: JobId(1),
  };
  let effect = Effect::Fork(Fork {
    job,
    command: command.clone(),
  });
  let rules = Rules {
    initialized: vec![effect.clone()],
    ..Rules::default()
  };
  let script = vec![Expected {
    effect,
    replies: vec![After {
      delay: Duration::from_secs(1),
      event: Event::Replied(Answer {
        job: Some(job),
        command,
        output: String::new(),
        error_output: String::new(),
        status: ExitStatus::Success,
      }),
    }],
  }];
  let Ok(mut world) = Simulation::<Request, Work>::new(script, Subscribed::No);
  let Ok(mut schedule) = Seeded::new(0, Failing, Inline);
  let failed = console_program_runtime::Effect::run(
    execute_with::<Program, _, _>(&rules, Limit::Turns(5)),
    &mut Services {
      platform: &mut world,
      transitions: &mut schedule,
    },
  );

  assert!(matches!(
    failed,
    Err(ExecutionError::Transition(PlacementError::First(_)))
  ));
  assert_eq!(world.events, [Event::Opened]);
  world.finish()?;

  Ok(())
}

#[test]
fn a_late_reply_from_an_interrupted_fork_cannot_settle_its_replacement()
-> Result<(), Box<dyn Error>> {
  let Ok(command) = Command::external(console_device_external_programs::Program::True, &[]);
  let job = Task {
    owner: JobOwner("test"),
    id: JobId(1),
  };
  let effect = Effect::Fork(Fork {
    job,
    command: command.clone(),
  });
  let original = Answer {
    job: Some(job),
    command,
    output: "original".to_string(),
    error_output: String::new(),
    status: ExitStatus::Success,
  };
  let current = Answer {
    output: "current".to_string(),
    ..original.clone()
  };
  let interrupted = Answer {
    output: String::new(),
    status: ExitStatus::Interrupt,
    ..original.clone()
  };
  let stop = Effect::Interrupt(job);
  let rules = Rules {
    initialized: vec![effect.clone()],
    ..Rules::default()
  };

  for second in 2..=6 {
    let Ok(script) = replacement_script(
      &effect,
      &stop,
      Replacement {
        original: &original,
        interrupted: &interrupted,
        current: &current,
      },
      Duration::from_secs(second),
    );
    let Ok(mut world) = Simulation::<Request, Work>::new(script, Subscribed::Yes);
    schedule_fork_replacement(&mut world, stop.clone(), effect.clone(), current.clone())?;

    let completed = console_program_runtime::Effect::run(
      execute::<Program, _>(&rules, Limit::Turns(12)),
      &mut world,
    )?;
    assert_eq!(
      completed.state.answers,
      [interrupted.clone(), current.clone()],
      "old reply at {second}s"
    );
    world.finish()?;
  }

  Ok(())
}

struct Replacement<'a> {
  original: &'a Answer,
  interrupted: &'a Answer,
  current: &'a Answer,
}

fn replacement_script(
  effect: &Effect<Work>,
  stop: &Effect<Work>,
  answers: Replacement<'_>,
  old_reply: Duration,
) -> Result<Vec<Expected<Request, Work>>, Never> {
  Ok(vec![
    Expected {
      effect: effect.clone(),
      replies: vec![
        After {
          delay: Duration::from_secs(2),
          event: Event::Replied(answers.interrupted.clone()),
        },
        After {
          delay: old_reply,
          event: Event::Replied(answers.original.clone()),
        },
      ],
    },
    Expected {
      effect: stop.clone(),
      replies: Vec::new(),
    },
    Expected {
      effect: effect.clone(),
      replies: vec![After {
        delay: Duration::from_secs(2),
        event: Event::Replied(answers.current.clone()),
      }],
    },
  ])
}

fn schedule_fork_replacement(
  world: &mut Simulation<Request, Work>,
  interrupt: Effect<Work>,
  replacement: Effect<Work>,
  unattributed: Answer,
) -> Result<(), SimulationError> {
  world.schedule(
    Duration::from_secs(1),
    Wake::Event(Event::Custom(Request::Effects(vec![interrupt]))),
  )?;
  world.schedule(
    Duration::from_secs(3),
    Wake::Event(Event::Custom(Request::Effects(vec![replacement]))),
  )?;
  world.schedule(
    Duration::from_secs(4),
    Wake::Event(Event::Replied(unattributed)),
  )?;
  world.schedule(Duration::from_secs(7), Wake::Disconnected)
}

struct Backwards(Cell<u32>);

impl Clock for Backwards {
  fn elapsed(&self) -> Result<Duration, Never> {
    let reading = self.0.get();

    self.0.set(reading.within_limits_add(1));

    Ok(match reading {
      0 => Duration::from_secs(1),
      1.. => Duration::ZERO,
    })
  }
}

impl Platform for Backwards {
  type Event = Request;
  type Effect = Work;
  type Error = Never;

  fn listening(&self) -> Result<Subscribed, Never> {
    Ok(Subscribed::No)
  }

  fn receive(&mut self, _deadline: Option<Duration>) -> Result<Wake<Request>, Never> {
    Ok(Wake::Disconnected)
  }

  fn perform(
    &mut self,
    _effect: &Effect<Work>,
    _invocation: Option<Invocation>,
  ) -> Result<Vec<Event<Request>>, Never> {
    Ok(Vec::new())
  }
}

#[test]
fn a_clock_moving_backwards_cannot_silently_reschedule_a_timer() {
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Timer(EARLY))],
    ..Rules::default()
  };
  let mut world = Backwards(Cell::new(0));
  let result = console_program_runtime::Effect::run(
    execute::<Program, _>(&rules, Limit::Turns(10)),
    &mut world,
  );

  assert_eq!(
    result.map(|_completed| ()),
    Err(ExecutionError::ClockBackwards {
      previous: Duration::from_secs(1),
      current: Duration::ZERO
    })
  );
}

#[test]
fn the_execution_deadline_wakes_an_idle_program_before_its_next_timer() {
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Once(LATE))],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::new(Vec::new(), Subscribed::No);
  let deadline = Duration::from_secs(2);
  let limit = Limit::Budget {
    turns: 10,
    deadline,
    effects: 1,
    queued: 1,
  };
  let result =
    console_program_runtime::Effect::run(execute::<Program, _>(&rules, limit), &mut world);

  assert_eq!(result, Err(ExecutionError::Deadline(deadline)));
  assert_eq!(world.elapsed(), Ok(deadline));
  assert_eq!(world.events, [Event::Opened]);
}

#[test]
fn reaching_the_deadline_prevents_dispatch_and_preserves_cleanup_errors() {
  let work = Effect::Custom(Work::Record(1));
  let rules = Rules {
    initialized: vec![work.clone()],
    ..Rules::default()
  };
  let expected = Expected {
    effect: work,
    replies: Vec::new(),
  };
  let Ok(mut world) = Simulation::new(vec![expected], Subscribed::No);
  let limit = Limit::Budget {
    turns: 1,
    deadline: Duration::ZERO,
    effects: 1,
    queued: 1,
  };
  let result =
    console_program_runtime::Effect::run(execute::<Program, _>(&rules, limit), &mut world);

  assert!(world.effects.is_empty());
  assert_eq!(
    result,
    Err(ExecutionError::Cleanup {
      error: SimulationError::Unfinished {
        effects: 1,
        arrivals: 0,
      },
      outcome: Err(Box::new(ExecutionError::Deadline(Duration::ZERO))),
    })
  );
}

#[test]
fn the_effect_budget_rejects_a_whole_batch_before_dispatch() {
  let rules = Rules {
    initialized: vec![Effect::Subscribe(Subscription::Once(EARLY))],
    opened: vec![Effect::Custom(Work::Record(1)), Effect::Stop(Exit::Success)],
    ..Rules::default()
  };
  let Ok(mut world) = Simulation::new(Vec::new(), Subscribed::No);
  let limit = Limit::Budget {
    turns: 4,
    deadline: Duration::from_secs(2),
    effects: 2,
    queued: 1,
  };
  let result =
    console_program_runtime::Effect::run(execute::<Program, _>(&rules, limit), &mut world);

  assert_eq!(result, Err(ExecutionError::EffectLimit(2)));
  assert_eq!(world.effects, [rules.initialized]);
}

#[test]
fn immediate_replies_and_opening_share_the_same_queue_bound() {
  let work = Effect::Custom(Work::Record(1));
  let rules = Rules {
    initialized: vec![work.clone()],
    ..Rules::default()
  };
  let script = vec![Expected {
    effect: work,
    replies: vec![After {
      delay: Duration::ZERO,
      event: Event::Custom(Request::Effects(Vec::new())),
    }],
  }];
  let Ok(mut world) = Simulation::new(script, Subscribed::No);
  let limit = Limit::Budget {
    turns: 4,
    deadline: Duration::from_secs(2),
    effects: 1,
    queued: 1,
  };
  let result =
    console_program_runtime::Effect::run(execute::<Program, _>(&rules, limit), &mut world);

  assert_eq!(result, Err(ExecutionError::QueueLimit(1)));
  assert!(world.events.is_empty());
}

#[test]
fn execution_services_project_each_borrow_by_role() {
  use console_core_effect::portable::Provides;
  use console_program_runtime::execution::{PlatformRole, TransitionRole};

  let Ok(mut platform) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::No);
  let mut transitions = Inline;
  let mut services = Services {
    platform: &mut platform,
    transitions: &mut transitions,
  };
  let Ok(host) = services.service(PlatformRole);
  assert_eq!(host.elapsed(), Ok(Duration::ZERO));
  let Ok(executor) = services.service(TransitionRole);
  let Ok(initial) = TransitionExecutor::<Program>::initialize(*executor, &Rules::default());
  assert!(initial.effects.is_empty());
}

#[test]
fn ready_shutdown_interrupts_a_burst_after_initialization_instead_of_waiting_for_drain()
-> Result<(), Box<dyn Error>> {
  let burst = Effect::Custom(Work::Record(1));
  let rules = Rules {
    initialized: vec![burst.clone()],
    opened: vec![burst.clone()],
    ..Rules::default()
  };
  let expected = Expected {
    effect: burst,
    replies: vec![
      After {
        delay: Duration::ZERO,
        event: Event::Custom(Request::Effects(Vec::new())),
      };
      80
    ],
  };
  let Ok(mut world) = Simulation::new(vec![expected.clone(), expected], Subscribed::Yes);
  world.schedule(Duration::ZERO, Wake::Stop(Exit::Success))?;
  let program = execute::<Program, _>(&rules, Limit::Turns(120));
  let done = console_program_runtime::Effect::run(program, &mut world)?;

  assert_eq!(world.events.get(80), Some(&Event::Opened));
  assert_eq!(world.events.last(), Some(&Event::Stopping));
  assert_eq!(done.turns, 114);
  assert_eq!(done.state.stopping, 1);
  assert_eq!(world.elapsed(), Ok(Duration::ZERO));
  Ok(())
}

#[test]
fn a_probe_cannot_advance_virtual_time_or_skip_a_same_time_arrival() -> Result<(), SimulationError>
{
  let Ok(mut world) = Simulation::<Request, Work>::new(Vec::new(), Subscribed::Yes);
  let later = Duration::from_secs(8);
  world.schedule(later, Wake::Disconnected)?;
  world.schedule(Duration::ZERO, Wake::Deadline)?;
  world.schedule(Duration::ZERO, Wake::Stop(Exit::Success))?;
  assert_eq!(world.try_receive(), Ok(Some(Wake::Deadline)));
  assert_eq!(world.try_receive(), Ok(Some(Wake::Stop(Exit::Success))));
  assert_eq!(world.try_receive(), Ok(None));
  assert_eq!(world.elapsed(), Ok(Duration::ZERO));
  assert_eq!(world.receive(None), Ok(Wake::Disconnected));
  assert_eq!(world.elapsed(), Ok(later));
  world.finish()
}

#[derive(Default)]
enum TickBatch {
  #[default]
  Pair,
  Backlogged,
}

#[derive(Default)]
struct Busy {
  now: Duration,
  events: Vec<Event<Request>>,
  replies: u32,
  batch: TickBatch,
}

impl Clock for Busy {
  fn elapsed(&self) -> Result<Duration, Never> {
    Ok(self.now)
  }
}

impl Platform for Busy {
  type Event = Request;
  type Effect = Work;
  type Error = Never;

  fn listening(&self) -> Result<Subscribed, Never> {
    Ok(Subscribed::No)
  }

  fn receive(&mut self, _: Option<Duration>) -> Result<Wake<Request>, Never> {
    Ok(Wake::Disconnected)
  }

  fn perform(
    &mut self,
    work: &Effect<Work>,
    _: Option<Invocation>,
  ) -> Result<Vec<Event<Request>>, Never> {
    self.now = Duration::from_secs(2);
    self.replies = self.replies.within_limits_add(1);

    Ok(match self.replies {
      0..=70 => vec![Event::Custom(Request::Effects(vec![work.clone()]))],
      71.. => Vec::new(),
    })
  }

  fn tick(&mut self, _: &Timer, _: Duration) -> Result<Vec<Event<Request>>, Never> {
    use console_program_contract::Choice;
    let mut batch = match self.batch {
      TickBatch::Pair => Vec::new(),
      TickBatch::Backlogged => vec![Event::Chosen(Choice::No); 70],
    };
    batch.extend([Event::Chosen(Choice::No), Event::Chosen(Choice::Yes)]);
    Ok(batch)
  }

  fn event(&mut self, event: &Event<Request>) -> Result<(), Never> {
    self.events.push(event.clone());
    Ok(())
  }
}

fn busy_rules() -> Result<Rules, Never> {
  Ok(Rules {
    opened: vec![
      Effect::Subscribe(Subscription::Once(EARLY)),
      Effect::Custom(Work::Record(1)),
    ],
    ..Rules::default()
  })
}

#[test]
fn idle_deadlines_keep_priority_over_a_simultaneous_stop_at_the_burst_boundary()
-> Result<(), Box<dyn Error>> {
  let burst = Effect::Custom(Work::Record(1));
  let other = Timer {
    name: "second",
    ..EARLY
  };
  let rules = Rules {
    opened: vec![
      Effect::Subscribe(Subscription::Once(other)),
      Effect::Subscribe(Subscription::Once(EARLY)),
      burst.clone(),
    ],
    ..Rules::default()
  };
  let expected = Expected {
    effect: burst,
    replies: vec![
      After {
        delay: Duration::ZERO,
        event: Event::Custom(Request::Effects(Vec::new())),
      };
      31
    ],
  };
  let Ok(mut world) = Simulation::new(vec![expected], Subscribed::Yes);
  world.schedule(EARLY.interval, Wake::Stop(Exit::Success))?;
  let program = execute::<Program, _>(&rules, Limit::Turns(45));
  let done = console_program_runtime::Effect::run(program, &mut world)?;
  assert_eq!(done.exit, Exit::Success);
  assert_eq!(
    world.events.get(32),
    Some(&Event::Tick(EARLY, EARLY.interval))
  );
  assert_eq!(
    world.events.get(33),
    Some(&Event::Tick(other, EARLY.interval))
  );
  assert_eq!(world.events.get(34), Some(&Event::Stopping));
  world.finish()?;
  Ok(())
}

#[test]
fn a_long_callback_batch_cannot_be_overtaken_by_another_due_timer() -> Result<(), Box<dyn Error>>
{
  let Ok(mut rules) = busy_rules();
  let other = Timer {
    name: "second",
    ..EARLY
  };
  rules
    .opened
    .insert(0, Effect::Subscribe(Subscription::Once(other)));
  let mut world = Busy {
    batch: TickBatch::Backlogged,
    ..Busy::default()
  };
  let program = execute::<Program, _>(&rules, Limit::Turns(250));
  let done = console_program_runtime::Effect::run(program, &mut world)?;
  assert_eq!(done.exit, Exit::Success);
  let when = Duration::from_secs(2);
  assert_eq!(world.events.get(106), Some(&Event::Tick(EARLY, when)));
  assert_eq!(world.events.get(212), Some(&Event::Tick(other, when)));
  assert_eq!(world.replies, 71);
  Ok(())
}

#[test]
fn a_busy_timer_preserves_callback_order_and_resumes_the_interrupted_reply_chain()
-> Result<(), Box<dyn Error>> {
  use console_program_contract::Choice;

  let Ok(rules) = busy_rules();
  let mut world = Busy::default();
  let program = execute::<Program, _>(&rules, Limit::Turns(90));
  let done = console_program_runtime::Effect::run(program, &mut world)?;
  assert_eq!(done.exit, Exit::Success);
  assert_eq!(world.events.get(34), Some(&Event::Chosen(Choice::No)));
  assert_eq!(world.events.get(35), Some(&Event::Chosen(Choice::Yes)));
  assert_eq!(
    world.events.get(36),
    Some(&Event::Tick(EARLY, Duration::from_secs(2)))
  );
  assert_eq!(world.replies, 71);
  assert_eq!(world.events.last(), Some(&Event::Stopping));
  Ok(())
}

#[test]
fn a_busy_timer_still_pays_for_every_queued_callback() {
  let Ok(rules) = busy_rules();
  let mut world = Busy::default();
  let limit = Limit::Budget {
    turns: 90,
    deadline: Duration::from_secs(10),
    effects: 100,
    queued: 3,
  };
  let program = execute::<Program, _>(&rules, limit);
  let outcome = console_program_runtime::Effect::run(program, &mut world);
  assert_eq!(outcome, Err(ExecutionError::QueueLimit(3)));
  assert_eq!(world.events.len(), 34);
}
