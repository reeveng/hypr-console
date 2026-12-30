//! A program that asked to be told, told.
//!
//! Everything either half of this can be asked on its own is asked on its own
//! already: `console_core_state_machine::run` presses what a program
//! decides when it hears a word, and `console-events`' own tests press what
//! the pool says to whoever subscribed. What neither can ask is whether the
//! ask reaches the pool at all -- for as long as the runtime answered
//! `Subscription::Words` with a line on the journal, both halves were green and the
//! desktop still polled. So this is the seam: a real pool on a real socket, a
//! real program run by the real loop, and the only thing the test supplies is
//! the source, because the only sound card is the one it is running on.

#![forbid(unsafe_code)]

use console_core_places::LocalPlaces;
use console_core_time::Duration;
use std::error::Error;
use std::io;
use std::path::Path;
use std::sync::mpsc::sync_channel;

use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service,
};
use console_events_service::serving;
use console_operating_system::program_runtime::{Clock, Interpreter, run};
use console_operating_system::unix_stream::{self, LocalSocket};
use console_program_contract::event::Change;
use console_program_contract::{Effect, Event, EventGroup, Exit, Subscription, Timer};
use console_program_lifetime::threads::{LocalThreads, let_go, spawn};
use console_waiting::{Outcome, Ready, Schedule, until};

const BEFORE_LONG: Duration = Duration::from_secs(5);

const GIVING_UP: Timer = Timer {
  name: "giving up",
  interval: Duration::from_secs(20),
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rocker {
  said: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TestEffect {
  Logged(String),
}

impl EffectDependencies for TestEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Logged(_) => &[],
    })
  }
}

#[doc = "Owner = the sound event test owns the timer and subscription"]
#[doc = "Lifetime = 1 turn per test event"]
#[doc = "Cost = 2 subscriptions per test"]
#[doc = "Failure = stop at the test deadline"]
#[doc = "Recovery = create fresh subscriptions on the next run"]
#[doc = "Late events = the runtime stops dispatch after termination"]
#[doc = "Authorize Initialize by test harness -> Subscribe"]
#[doc = "Authorize Chosen by test runtime -> none"]
#[doc = "Authorize Custom by test runtime -> none"]
#[doc = "Authorize Modified by event driver -> Custom, Stop"]
#[doc = "Authorize Opened by test runtime -> none"]
#[doc = "Authorize Replied by test runtime -> none"]
#[doc = "Authorize Stopping by test runtime -> none"]
#[doc = "Authorize Tick by test clock -> Stop"]
#[doc = "Authorize Written by test runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stream, Unsubscribe, Write"]
impl MultiEffectMachine for Rocker {
  type Input = ();
  type State = Rocker;
  type Request = Event<Never>;
  type Effect = Effect<TestEffect>;

  fn initialize(
    _input: &(),
    _previous: Option<Rocker>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Rocker, Never> {
    #[cfg_attr(
      dylint_lib = "explicit043_no_unmatched_listen",
      allow(
        explicit043_no_unmatched_listen,
        reason = "this program exists to hear one change on the event group, and hearing it or giving up stops it, so it listens exactly as long as it runs"
      )
    )]
    let Ok(()) = effects.offer_all([
      Effect::Subscribe(Subscription::EventGroup(EventGroup::Sound)),
      Effect::Subscribe(Subscription::Timer(GIVING_UP)),
    ]);

    Ok(Rocker { said: None })
  }

  fn handle(
    state: Rocker,
    event: Event<Never>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Rocker, Never> {
    match event {
      Event::Modified(changed) => {
        let Ok(()) = effects.offer_all([
          Effect::Custom(TestEffect::Logged(changed.text.clone())),
          Effect::Stop(Exit::Success),
        ]);

        Ok(Rocker {
          said: Some(changed.text),
        })
      }
      Event::Tick(_, _) => {
        let Ok(()) = effects.offer(Effect::Stop(Exit::Failure(
          "nothing was ever told".to_string(),
        )));

        Ok(state)
      }
      Event::Opened
      | Event::Replied(_)
      | Event::Written(_)
      | Event::Chosen(_)
      | Event::Stopping => Ok(state),
      Event::Custom(its) => match its {},
    }
  }
}

struct Keeping(Vec<String>);

impl Interpreter for Keeping {
  type Event = Never;
  type Effect = TestEffect;
  type Error = Never;

  fn interpret(&mut self, acts: &TestEffect, _clock: &Clock) -> Result<Vec<Event<Never>>, Never> {
    match acts {
      TestEffect::Logged(said) => self.0.push(said.clone()),
    }

    Ok(Vec::new())
  }
}

fn up(at: &Path) -> Result<Outcome, Never> {
  let Ok(patience) = Schedule::of(BEFORE_LONG);

  console_waiting::clock::LiveClock::run(until(patience, || {
    Ok(match LocalSocket::run(unix_stream::connect(at)) {
      Ok(_ready) => Ready::Yes,
      Err(fault) => {
        console_core_logging::trace!("waiting on {}: {fault}", at.display());

        Ready::NotYet
      }
    })
  }))
}

#[test]
fn a_program_that_asked_to_be_told_hears_the_pool_rather_than_a_line_on_the_journal()
-> Result<(), Box<dyn Error>> {
  let where_ = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("runtime-words"),
  )?;
  let mut child = console_core_internal_programs::LocalInternalPrograms::run(
    console_core_internal_programs::current_command(),
  )?;
  let result = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    child
      .args([
        "--ignored",
        "--exact",
        "the_runtime_in_a_private_event_pool",
      ])
      .env("XDG_RUNTIME_DIR", &where_),
  );
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_folder_tree(&where_),
  )?;
  let status = result?;

  assert!(status.success(), "the isolated runtime test failed");

  Ok(())
}

#[test]
#[ignore = "run in the test's isolated XDG runtime directory"]
fn the_runtime_in_a_private_event_pool() -> Result<(), Box<dyn Error>> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
  let where_ =
    runtime.ok_or_else(|| io::Error::other("the event test needs its runtime directory"))?;
  hears_the_pool(&where_)
}

#[cfg(test)]
fn hears_the_pool(where_: &Path) -> Result<(), Box<dyn Error>> {
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(where_.join("console")),
  )?;

  let at = where_.join("console").join("events.sock");
  let handed = start_pool(at)?;
  let ended = start_rocker()?;
  report_event(handed, ended)
}

#[cfg(test)]
fn start_pool(
  at: std::path::PathBuf,
) -> Result<std::sync::mpsc::Receiver<serving::Publisher>, Box<dyn Error>> {
  let (handing, handed) = sync_channel(1);

  let serving = at.clone();
  let relay = LocalThreads::run(spawn(std::thread::Builder::new(), move || {
    let served = serving::LocalRelay::run(serving::serve(&serving, |event_group, say| {
      console_events_service::sources::handed_to(
        Some(&handing),
        &EventGroup::Sound,
        event_group,
        say,
      )
    }));

    match served {
      Ok(()) => {}
      Err(fault) => eprintln!("the test pool stopped: {fault}"),
    }
  }))?;
  let Ok(()) = let_go(relay);

  assert_eq!(
    up(&at),
    Ok(Outcome::Happened),
    "the pool never opened its socket"
  );

  Ok(handed)
}

type Report = std::sync::mpsc::Receiver<(std::process::ExitCode, Vec<String>)>;

fn start_rocker() -> Result<Report, Box<dyn Error>> {
  let (done, ended) = sync_channel(1);

  let rocker = LocalThreads::run(spawn(std::thread::Builder::new(), move || {
    let mut carrying = Keeping(Vec::new());
    let Ok(code) =
      console_operating_system::Effect::run(run::<Rocker, Keeping>("rocker", &()), &mut carrying);

    match done.send((code, carrying.0)) {
      Ok(()) => {}
      Err(_test_ended) => eprintln!("the test ended before rocker reported its events"),
    }
  }))?;
  let Ok(()) = let_go(rocker);

  Ok(ended)
}

#[cfg(test)]
fn report_event(
  handed: std::sync::mpsc::Receiver<serving::Publisher>,
  ended: Report,
) -> Result<(), Box<dyn Error>> {
  let saying = handed.recv_timeout(BEFORE_LONG).map_err(|why| {
    format!(
      "the runtime never asked the pool for the event group the program said it wanted: {why}"
    )
  })?;

  saying
    .send(Change {
      event_group: EventGroup::Sound,
      text: "sink 1 at 40%".to_string(),
    })
    .map_err(|why| format!("the pool stopped listening to its own source: {why}"))?;

  let (code, held) = ended
    .recv_timeout(BEFORE_LONG)
    .map_err(|why| format!("the program was never told anything and never stopped: {why}"))?;

  assert_eq!(code, std::process::ExitCode::SUCCESS);
  assert_eq!(held, vec!["sink 1 at 40%".to_string()]);

  Ok(())
}
