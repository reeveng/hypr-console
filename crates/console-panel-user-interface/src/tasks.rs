//! What a press started that has not finished, and the row that says so.
//! Only the worker receives private input. Progress and results omit it even
//! when the child echoes its input.
//!
//! A lift's call button lights when it is pressed and stays lit until the car
//! comes, and pressing it again does nothing. That is the whole of what is here,
//! and for as long as a panel had only `Showing::later` none of it was: a row
//! started a program on a thread of its own and never heard it end, so `Pair`
//! said `Pair` for the whole of a pairing, a second press started a second
//! pairing beside the first, and the only sign that anything was happening was
//! a note that said what had been set going and nothing about how it went.
//!
//! **What is running is a machine, and a row reads it.** [`Tasks`] holds the
//! commands started and not yet answered. A [`Task`] whose command is already
//! running is not started again, for every caller and whatever it was pressed
//! from, and a row that names a command with [`Row::while_running`] is drawn in
//! the words it gave for that and with [`YET`] beside it, quieter than a row
//! that can be pressed and with nothing to press, for as long as the command
//! runs. That is the look `Searching for Devices` already had, made the look of
//! everything in progress. It is still: a turning mark is a clock in a loop that
//! has none, and a handheld woken thirty times a second for a whole pairing.
//!
//! **A row stands for what its own press started, or for a command it names.**
//! A pairing a PIN was typed for is not the command `Pair` would have run
//! without one, so a task is kept with the command of the row it was started
//! from as well as with its own, and a row is in progress when either is the one
//! it names. A file unzipped from a menu is the other half: the menu has gone by
//! the time it runs, and the file's own row names the command.
//!
//! A task's reply goes to desktop notifications. An out-loud task can also
//! keep a transient notification current while it runs, for instructions
//! such as entering a Bluetooth PIN.
//!
//! **A task can be stopped.** A row in progress offers what else can be done
//! with it, and what can be done is to stop it: "Stop Downloading A Song?",
//! asked rather than done, because the press that reaches it is the one beside
//! the press that started it. A card can also ask to interrupt a task.
//! [`Tasks`] routes [`TaskEvent::Interrupt`] to each matching [`Process`].
//! Each process remembers early stops until it receives its [`ProcessIdentity`]
//! and escalates independently. A task is a fork, so what it started goes
//! with it. The fork is bound to the thread that waits on it. An orphaned yt-dlp after
//! the panel's host has gone is a download no row can see or stop.
//!
//! The host keeps running tasks across panel openings so their rows can still
//! show progress and offer a way to stop them.

use console_actor::{Actor, SendError};
use console_concurrency::{LatestReceiver, LatestSender};
use console_core_external_programs::PrivateLine;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_state_machine::process::{self, Process};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, SingleEffectMachine,
};
use console_notifications_client::Application;
use console_notifications_client::saying::LiveNotification;
use console_operating_system::program_lifetime::{Forked, ProcessIdentity};
use console_operating_system::program_runtime::commands::{self, Linux, Timing};
use console_program_contract::{Answer, Command, ExitStatus, Notification};
use console_program_lifetime::{Insistence, Interruption};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Reporter, Streams};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::page::{
  Act, ActionOutcome, Progress, Retained, Row, Showing, Subject, WhileRunning, YET, retained,
};

pub const STOP: &str = "Stop";

pub type Reply = Retained<dyn Fn(&Answer) -> Result<Option<Notification>, Never> + Send + Sync>;

#[doc = "One panel row keeps its latest completed answer across redraws. Running tasks remain owned by Tasks."]
pub struct TaskFeedback<T> {
  latest: LatestReceiver<T>,
  reply: Reply,
}

impl<T: Copy + Send + 'static> TaskFeedback<T> {
  pub fn new(status: fn(&Answer) -> Result<T, Never>) -> Result<Self, Never> {
    let Ok((sender, latest)) = LatestSender::pair();
    let Ok(reply) = retained(
      move |answer: &Answer| -> Result<Option<Notification>, Never> {
        let Ok(value) = status(answer);
        let Ok(()) = sender.replace(value);
        Ok(None)
      },
    );
    Ok(Self { latest, reply })
  }

  pub fn task(&self, command: Command) -> Result<Task, Never> {
    let Ok(reply) = retained_reply(&self.reply);
    Task::responding(command, reply)
  }

  pub fn status(&self) -> Result<Option<T>, Never> {
    self.latest.try_current()
  }
}

pub type InProgress = Actor<Tasks>;

#[derive(Clone)]
pub struct Task {
  pub command: Command,
  input: Option<PrivateLine>,
  pub then: Reply,
  pub speaks: Speaks,
  application: Application,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaks {
  AtTheEnd,
  OutLoud,
}

impl Task {
  pub fn of(command: Command) -> Result<Task, Never> {
    let Ok(then) = nothing_to_reply();
    Self::responding(command, then)
  }

  fn responding(command: Command, then: Reply) -> Result<Task, Never> {
    Ok(Task {
      command,
      input: None,
      then,
      speaks: Speaks::AtTheEnd,
      application: Application("Console"),
    })
  }

  pub fn with_private_line(self, text: &str) -> Result<Task, Never> {
    let Ok(input) = PrivateLine::new(text);
    Ok(Task {
      input: Some(input),
      ..self
    })
  }

  pub fn out_loud(self) -> Result<Task, Never> {
    Ok(Task {
      speaks: Speaks::OutLoud,
      ..self
    })
  }

  pub fn from_application(self, application: Application) -> Result<Task, Never> {
    Ok(Task {
      application,
      ..self
    })
  }

  pub fn then(
    self,
    reply: impl Fn(&Answer) -> Result<Option<Notification>, Never> + Send + Sync + 'static,
  ) -> Result<Task, Never> {
    let Ok(then) = retained(reply);

    Ok(Task { then, ..self })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
  pub command: Command,
  pub row: Command,
  process: Process<ProcessIdentity>,
}

impl Started {
  pub fn of(command: Command, row: Command) -> Result<Started, Never> {
    Ok(Started {
      command,
      row,
      process: Process::Idle,
    })
  }

  fn dispatch(
    &mut self,
    request: process::Request<ProcessIdentity>,
    effects: &mut impl EffectCollector<TaskEffect>,
  ) -> Result<(), Never> {
    let Ok(effect) = self.process.observe(request);

    match effect {
      Some(process::Effect::Spawn) => effects.offer(TaskEffect::Run(self.clone())),
      Some(process::Effect::Interrupt(identity, insistence)) => {
        effects.offer(TaskEffect::Interrupt(identity, insistence))
      }
      None => Ok(()),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Began {
  pub command: Command,
  pub identity: ProcessIdentity,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Running {
  pub started: Vec<Started>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
  pub answer: Answer,
  pub notification: Option<Notification>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEvent {
  Start(Started),
  Began(Began),
  Interrupt(Command),
  Ended(Ended),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEffect {
  Run(Started),
  Interrupt(ProcessIdentity, Insistence),
  Notify(Notification),
}

impl EffectDependencies for TaskEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Run(_) => &[Service::Process, Service::Panels],
      Self::Interrupt(..) => &[Service::Process],
      Self::Notify(_) => &[Service::Notifications],
    })
  }
}

impl Running {
  fn start(
    &mut self,
    Started { command, row, .. }: Started,
    effects: &mut impl EffectCollector<TaskEffect>,
  ) -> Result<(), Never> {
    let Ok(already) = self.running(&command);

    match already {
      Progress::Running => return Ok(()),
      Progress::Idle => {}
    }

    let Ok(mut started) = Started::of(command, row);
    let Ok(()) = started.dispatch(process::Request::Start, effects);
    self.started.push(started);
    Ok(())
  }

  fn began(
    &mut self,
    began: Began,
    effects: &mut impl EffectCollector<TaskEffect>,
  ) -> Result<(), Never> {
    match self
      .started
      .iter_mut()
      .find(|task| task.command == began.command)
    {
      Some(task) => task.dispatch(process::Request::Started(began.identity), effects),
      None => Ok(()),
    }
  }

  fn interrupt(
    &mut self,
    command: &Command,
    effects: &mut impl EffectCollector<TaskEffect>,
  ) -> Result<(), Never> {
    for started in self
      .started
      .iter_mut()
      .reject(|task| ![&task.command, &task.row].contains(&command))
    {
      let Ok(()) = started.dispatch(process::Request::Stop, effects);
    }

    Ok(())
  }

  fn end(
    &mut self,
    ended: Ended,
    effects: &mut impl EffectCollector<TaskEffect>,
  ) -> Result<(), Never> {
    let started = match self
      .started
      .iter_mut()
      .find(|task| task.command == ended.answer.command)
    {
      Some(active) => active,
      None => return Ok(()),
    };
    let Ok(()) = started.dispatch(process::Request::Exited, effects);
    self
      .started
      .retain(|task| task.process != Process::Finished);
    effects.offer_all(ended.notification.map(TaskEffect::Notify))
  }

  pub fn running(&self, command: &Command) -> Result<Progress, Never> {
    Ok(Progress::from(
      self
        .started
        .iter()
        .any(|started| &started.command == command),
    ))
  }

  pub fn stands_for(&self, named: &Command) -> Result<Progress, Never> {
    Ok(Progress::from(self.started.iter().any(|started| {
      [&started.command, &started.row].contains(&named)
    })))
  }

  pub fn answered(&self, answer: Answer) -> Result<Answer, Never> {
    let task = match self
      .started
      .iter()
      .find(|started| started.command == answer.command)
    {
      Some(started) => started,
      None => return Ok(answer),
    };
    let Ok(interruption) = task.process.interruption();
    let Ok(status) = match interruption {
      Interruption::Requested | Interruption::Insisting => answer.status.after_interrupting(),
      Interruption::None => Ok(answer.status),
    };

    Ok(Answer { status, ..answer })
  }
}

pub struct Tasks;

#[doc = "Owner = Panel process supervisor"]
#[doc = "Lifetime = 1 supervisor session"]
#[doc = "Cost = 1 active process per distinct command"]
#[doc = "Failure = A process outcome can notify the user and release the running entry."]
#[doc = "Recovery = An ended command can be started again."]
#[doc = "Late events = Unmatched process reports are ignored. A pending stop follows a new process identity."]
#[doc = "Authorize Initialize by supervisor -> none"]
#[doc = "Authorize Start by task control -> Run"]
#[doc = "Authorize Began by process launcher -> Interrupt"]
#[doc = "Authorize Interrupt by task control -> Interrupt"]
#[doc = "Authorize Ended by process monitor -> Notify"]
impl MultiEffectMachine for Tasks {
  type Input = ();
  type State = Running;
  type Request = TaskEvent;
  type Effect = TaskEffect;

  fn initialize(
    _input: &(),
    previous: Option<Running>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Running, Never> {
    Ok(match previous {
      Some(running) => running,
      None => Running::default(),
    })
  }

  fn handle(
    mut state: Running,
    request: TaskEvent,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Running, Never> {
    let Ok(()) = match request {
      TaskEvent::Start(started) => state.start(started, effects),
      TaskEvent::Began(began) => state.began(began, effects),
      TaskEvent::Interrupt(command) => state.interrupt(&command, effects),
      TaskEvent::Ended(ended) => state.end(ended, effects),
    };

    Ok(state)
  }
}

pub fn shown(rows: Vec<Row>, running: &Running) -> Result<Vec<Row>, Never> {
  Ok(
    rows
      .into_iter()
      .map(|row| {
        let Ok(row_2) = lit(row, running);

        row_2
      })
      .collect(),
  )
}

#[derive(Default)]
pub(super) struct TaskRows {
  tracked: Vec<TrackedRow>,
  observed: Option<u64>,
}

struct TrackedRow {
  index: u64,
  original: Row,
}

#[doc = "The revision is a cheap wakeup hint. Read the actor only for new work."]
pub(super) trait TaskSource {
  fn revision(&mut self) -> Result<u64, Never>;

  fn running(&mut self) -> Result<Running, Never>;
}

impl TaskSource for &Actor<Tasks> {
  fn revision(&mut self) -> Result<u64, Never> {
    Ok(TASK_REVISION.load(Ordering::SeqCst))
  }

  fn running(&mut self) -> Result<Running, Never> {
    running_now(self)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowChanges {
  Unchanged,
  Paint,
  Layout,
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "task progress crosses independently owned panel actors, so its process-wide revision is the value broadcast to every live drawing loop before each actor reads its own task state"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "task wakeups can be coalesced across panel surfaces, while the task actor owns the authoritative state"
  )
)]
static TASK_REVISION: AtomicU64 = AtomicU64::new(0);

fn progress_changed() -> Result<(), Never> {
  let _previous = TASK_REVISION.fetch_add(1, Ordering::SeqCst);

  crate::frames::tell(crate::frames::Notice::Rows)
}

impl TaskRows {
  pub(super) fn track(&mut self, rows: &[Row]) -> Result<(), Never> {
    self.observed = None;
    self.tracked.clear();
    self
      .tracked
      .extend(rows.iter().enumerate().flat_map(|(index, row)| {
        let Ok(index_2) = console_core_number_conversion::fixed_index(index);

        row.while_running.as_ref().map(|_| TrackedRow {
          index: index_2,
          original: row.clone(),
        })
      }));

    Ok(())
  }

  pub(super) fn update<Source: TaskSource>(
    &mut self,
    rows: &mut [Row],
  ) -> impl console_core_effect::portable::Effect<RowChanges, Never, Source> {
    move |source: &mut Source| {
      match self.tracked.as_slice() {
        [] => return Ok(RowChanges::Unchanged),
        [_, ..] => {}
      }

      let Ok(revision) = source.revision();

      match (self.observed == Some(revision)).then_some(RowChanges::Unchanged) {
        Some(unchanged) => return Ok(unchanged),
        None => {}
      }

      let Ok(running) = source.running();
      let Ok(changes) = self.show(rows, &running);
      self.observed = Some(revision);
      Ok(changes)
    }
  }

  fn show(&self, rows: &mut [Row], running: &Running) -> Result<RowChanges, Never> {
    let mut changes = RowChanges::Unchanged;

    for tracked in &self.tracked {
      let Ok(index) = console_core_number_conversion::index(tracked.index);
      let (row, named) = match (rows.get_mut(index), tracked.original.while_running.as_ref()) {
        (Some(row), Some(named)) => (row, named),
        (None, _) | (_, None) => continue,
      };
      let Ok(before) = row.progress();
      let Ok(after) = running.stands_for(&named.command);

      match (before, after) {
        (Progress::Idle, Progress::Running) | (Progress::Running, Progress::Idle) => {
          let Ok(replacement) = with_progress(tracked.original.clone(), after);
          *row = replacement;
          let Ok(()) = Self::show_tracked(&mut changes, tracked);
        }
        (Progress::Idle, Progress::Idle) | (Progress::Running, Progress::Running) => {}
      }
    }

    Ok(changes)
  }

  fn show_tracked(changes: &mut RowChanges, tracked: &TrackedRow) -> Result<(), Never> {
    *changes = match (*changes, tracked.original.stacked) {
      (_, true) | (RowChanges::Layout, false) => RowChanges::Layout,
      (RowChanges::Unchanged | RowChanges::Paint, false) => RowChanges::Paint,
    };
    Ok(())
  }
}

fn lit(row: Row, running: &Running) -> Result<Row, Never> {
  let named = match &row.while_running {
    Some(named) => named,
    None => return Ok(row),
  };
  let Ok(progress) = running.stands_for(&named.command);

  with_progress(row, progress)
}

fn with_progress(mut row: Row, progress: Progress) -> Result<Row, Never> {
  let named = match row.while_running.take() {
    Some(named) => named,
    None => return Ok(row),
  };

  Ok(match progress {
    Progress::Idle => Row {
      while_running: Some(WhileRunning { progress, ..named }),
      ..row
    },
    Progress::Running => {
      let Ok(stop) = stopping(&named);

      Row {
        says: named.says.clone(),
        aside: YET.to_string(),
        does: None,
        more: Some(stop),
        while_running: Some(WhileRunning { progress, ..named }),
        ..row
      }
    }
  })
}

fn stopping(named: &WhileRunning) -> Result<Act, Never> {
  let asked = format!("{STOP} {}?", named.says);
  let command = named.command.clone();

  let Ok(stop) = retained(move |showing: &dyn Showing| {
    let stopped = command.clone();

    showing.sure(
      &asked,
      Subject(""),
      &[STOP],
      Box::new(move |showing_2, _stop| showing_2.interrupt(&stopped)),
    );

    ActionOutcome::Stay
  });

  Ok(stop)
}

pub fn kept() -> Result<console_actor::Booted<Tasks>, console_actor::BootError> {
  crate::background_work::PROCESS_JOBS.run(console_actor::boot::<Tasks, _>(()))
}

pub fn start_from(tasks: &Actor<Tasks>, task: Task, row: Option<&Command>) -> Result<(), Never> {
  let Task {
    command,
    input,
    then,
    speaks,
    application,
  } = task;
  let row_3 = match row {
    Some(row_2) => row_2.clone(),
    None => command.clone(),
  };
  let Ok(started) = Started::of(command, row_3);
  let Ok(effects) = sent(tasks, TaskEvent::Start(started));

  carry(tasks, effects, (&then, speaks, application), input)
}

pub fn interrupt_from(tasks: &Actor<Tasks>, command: &Command) -> Result<(), Never> {
  let Ok(effects) = sent(tasks, TaskEvent::Interrupt(command.clone()));
  let Ok(nothing) = nothing_to_reply();

  carry(
    tasks,
    effects,
    (&nothing, Speaks::AtTheEnd, Application("Console")),
    None,
  )
}

pub fn running_now(tasks: &Actor<Tasks>) -> Result<Running, Never> {
  Ok(match tasks.get() {
    Ok(running) => running,
    Err(gone) => {
      console_core_logging::warn!("console-panel: what is running could not be read: {gone}");

      Running::default()
    }
  })
}

fn nothing_to_reply() -> Result<Reply, Never> {
  let Ok(ignored) = retained(|_answer: &Answer| Ok(None));

  Ok(ignored)
}

fn sent(tasks: &Actor<Tasks>, event: TaskEvent) -> Result<Vec<TaskEffect>, Never> {
  Ok(match tasks.send(event) {
    Ok(effects) => effects,
    Err(SendError::MachineDefect(effects)) => effects,
    Err(SendError::Closed) => {
      console_core_logging::warn!(
        "console-panel: what is running is no longer kept, so a task was neither started nor heard"
      );

      Vec::new()
    }
  })
}

fn carry(
  tasks: &Actor<Tasks>,
  effects: Vec<TaskEffect>,
  (then, speaks, application): (&Reply, Speaks, Application),
  mut input: Option<PrivateLine>,
) -> Result<(), Never> {
  for effect in effects {
    match effect {
      TaskEffect::Run(started) => {
        let Ok(()) = run(tasks, started, (then, speaks, application), input.take());
      }
      TaskEffect::Interrupt(identity, insistence) => {
        let Ok(_its_answer_is_on_the_way_either_way) =
          console_operating_system::program_lifetime::LocalSignals::run(
            identity.interrupt(insistence),
          );
      }
      TaskEffect::Notify(notice) => {
        let Ok(()) = show_notice(application, &notice);
      }
    }
  }

  Ok(())
}

fn retained_reply(then: &Reply) -> Result<Reply, Never> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "a public task completion closure remains registered for later commands while this worker retains its own invocation"
    )
  )]
  let retained = then.clone();
  Ok(retained)
}

fn run(
  tasks: &Actor<Tasks>,
  started: Started,
  (then, speaks, application): (&Reply, Speaks, Application),
  input: Option<PrivateLine>,
) -> Result<(), Never> {
  let tasks_2 = tasks.clone();
  let Ok(then_2) = retained_reply(then);
  let command = started.command.clone();

  let submitted = crate::background_work::Pool::run(
    crate::background_work::PROCESS_JOBS.tasks.submit(move || {
      let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(ran) = ran(&tasks_2, &started.command, speaks, application, input);
        ran
      }));
      let Ok(answer) = match result {
        Ok(answer) => Ok(answer),
        Err(panic) => failed(
          &started.command,
          console_program_lifetime::Defect::Panic(panic),
        ),
      };
      let Ok(()) = completed(&tasks_2, answer, &then_2, application);
    }),
  );

  match submitted {
    Ok(()) => progress_changed(),
    Err(fault) => {
      let Ok(answer) = failed(&command, &fault);

      completed(tasks, answer, then, application)
    }
  }
}

#[must_use]
fn failed(command: &Command, fault: impl std::fmt::Display) -> Result<Answer, Never> {
  let Ok(name) = command.program.name();
  console_core_logging::warn!("console-panel: {name} would not run: {fault}");

  Ok(Answer {
    job: None,
    command: command.clone(),
    output: String::new(),
    error_output: format!("{name} would not run: {fault}"),
    status: ExitStatus::Failure(None),
  })
}

fn completed(
  tasks: &Actor<Tasks>,
  result: Answer,
  then: &Reply,
  application: Application,
) -> Result<(), Never> {
  let Ok(running) = running_now(tasks);
  let Ok(answer) = running.answered(result);
  let notification =
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| then(&answer))) {
      Ok(Ok(notification)) => notification,
      Err(panic) => {
        let fault = console_program_lifetime::Defect::Panic(panic);
        console_core_logging::error!("console-panel: task completion callback {fault}");
        None
      }
    };
  let Ok(effects) = sent(
    tasks,
    TaskEvent::Ended(Ended {
      answer,
      notification,
    }),
  );
  let Ok(()) = progress_changed();

  for effect in effects {
    match effect {
      TaskEffect::Notify(notice) => {
        let Ok(()) = show_notice(application, &notice);
      }
      TaskEffect::Run(_) | TaskEffect::Interrupt(..) => {
        console_core_logging::error!("console-panel: a finished task requested a process action");
      }
    }
  }

  Ok(())
}

fn show_notice(application: Application, notice: &Notification) -> Result<(), Never> {
  console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
    application,
    &notice.summary,
    notice.body.as_deref(),
  ))
}

struct TaskOutput {
  live: LiveNotification,
  speaks: Speaks,
  lines: Vec<String>,
}

impl Reporter for TaskOutput {
  fn line(&mut self, line: &str) -> Result<(), Never> {
    let line_2 = line.trim().to_string();

    match (self.speaks, line_2.is_empty()) {
      (Speaks::AtTheEnd, true | false) | (Speaks::OutLoud, true) => {}
      (Speaks::OutLoud, false) => {
        let Ok(()) = console_notifications_client::saying::Effect::run(
          LiveNotification::update(&line_2),
          &mut self.live,
        );
      }
    }

    self.lines.push(line_2);

    Ok(())
  }
}

fn launch(command: &Command, input: Option<PrivateLine>) -> std::io::Result<Forked> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let invocation = console_program_runtime::commands::resolve(command).run(&mut platform)?;

  match input {
    Some(line) => commands::fork_private(&invocation, line).run(&mut platform),
    None => commands::fork(&invocation, Streams::COLLECT).run(&mut platform),
  }
}

fn ran(
  tasks: &Actor<Tasks>,
  command: &Command,
  speaks: Speaks,
  application: Application,
  input: Option<PrivateLine>,
) -> Result<Answer, Never> {
  let started = match launch(command, input) {
    Ok(child) => child,
    Err(fault) => return failed(command, fault),
  };
  let Ok(identity) = started.identity();
  let Ok(began) = sent(
    tasks,
    TaskEvent::Began(Began {
      command: command.clone(),
      identity,
    }),
  );
  let Ok(nothing) = nothing_to_reply();
  let Ok(()) = carry(
    tasks,
    began,
    (&nothing, Speaks::AtTheEnd, application),
    None,
  );
  let Ok(live) = LiveNotification::new(application);
  let mut output = TaskOutput {
    live,
    speaks,
    lines: Vec::new(),
  };
  let completion = commands::finished(started, Some(&mut output));

  match completion {
    Ok(completion_2) => Ok(Answer {
      job: None,
      command: command.clone(),
      output: output.lines.join("\n").trim().to_string(),
      error_output: completion_2.error_output.trim().to_string(),
      status: completion_2.status,
    }),
    Err(fault) => failed(command, fault),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use std::process::Stdio;

  use console_core_external_programs::Program;
  use console_operating_system::program_lifetime::forked;

  use crate::page::Aside;

  type Failure = Box<dyn std::error::Error>;

  fn pairing(address: &str) -> Result<Command, Never> {
    Command::external(Program::Busctl, &["pair", address])
  }

  fn with_a_pin(address: &str) -> Result<Command, Never> {
    Command::external(Program::Busctl, &["pair", "--pin", "0000", address])
  }

  fn answered(command: &Command, status: ExitStatus) -> Result<Answer, Never> {
    Ok(Answer {
      job: None,
      command: command.clone(),
      output: String::new(),
      error_output: String::new(),
      status,
    })
  }

  fn said(summary: &str) -> Result<Notification, Never> {
    Notification::of(summary)
  }

  #[test]
  fn task_feedback_keeps_the_latest_answer_across_row_rebuilds() {
    let Ok(feedback) = TaskFeedback::new(|answer| Ok(answer.status));
    assert_eq!(feedback.status(), Ok(None));

    for status in [ExitStatus::Interrupt, ExitStatus::Success] {
      let Ok(command) = pairing("device");
      let Ok(answer) = answered(&command, status);
      let Ok(task) = feedback.task(command);
      let Ok(notice) = (task.then)(&answer);
      assert!(notice.is_none());
    }

    assert_eq!(feedback.status(), Ok(Some(ExitStatus::Success)));
    assert_eq!(feedback.status(), Ok(Some(ExitStatus::Success)));
  }

  fn an_identity() -> Result<ProcessIdentity, Failure> {
    let Ok(mut sleeping) = Program::Sh.command();

    sleeping
      .args(["-c", "exec sleep 600"])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());

    let fork = console_operating_system::Effect::run(forked(), &mut sleeping)?;
    let Ok(identity) = fork.identity();

    Ok(identity)
  }

  fn row_for(command: &Command) -> Result<Row, Failure> {
    let Ok(does) = crate::page::Handler::and_stay(|_showing| {});
    let Ok(row) = Row::new("Pair", Aside(""), does);
    let Ok(row_2) = row.while_running(command, "Pairing");

    Ok(row_2)
  }

  #[test]
  #[ignore = "opt-in Criterion benchmark of task progress in a populated panel"]
  fn benchmark_task_row_progress() -> Result<(), Failure> {
    use criterion::{BatchSize, Criterion};
    use std::hint::black_box;

    let Ok(command) = pairing("A");
    let Ok(active) = Started::of(command.clone(), command.clone());
    let running = Running {
      started: vec![active],
    };
    let idle = Running::default();
    let Ok(untouched) = Row::placeholder("Other entry");
    let mut rows = vec![untouched; 4_095];
    let active_row = row_for(&command)?;
    rows.push(active_row);
    let mut tracked = TaskRows::default();
    let Ok(()) = tracked.track(&rows);
    let mut criterion = Criterion::default().without_plots().sample_size(50);
    let mut group = criterion.benchmark_group("task_row_progress");

    let _all = group.bench_function("full_list_running_then_idle", |bench| {
      bench.iter_batched(
        || (rows.clone(), rows.clone()),
        |(first, second)| (shown(first, &running), shown(second, &idle)),
        BatchSize::PerIteration,
      );
    });
    let _tracked = group.bench_function("tracked_row_running_then_idle", |bench| {
      bench.iter_batched(
        || rows.clone(),
        |mut visible| {
          let Ok(started) = tracked.show(black_box(&mut visible), &running);
          let Ok(ended) = tracked.show(black_box(&mut visible), &idle);
          (started, ended)
        },
        BatchSize::PerIteration,
      );
    });
    group.finish();

    Ok(())
  }

  #[derive(Default)]
  struct Sample {
    revision: u64,
    reads: Vec<u64>,
    running: Running,
  }

  impl TaskSource for Sample {
    fn revision(&mut self) -> Result<u64, Never> {
      Ok(self.revision)
    }

    fn running(&mut self) -> Result<Running, Never> {
      self.reads.push(self.revision);
      Ok(self.running.clone())
    }
  }

  #[test]
  fn progress_reads_once_per_revision_and_new_rows_require_a_fresh_sample() -> Result<(), Failure>
  {
    use console_core_effect::portable::Effect;

    let Ok(command) = pairing("A");
    let Ok(started) = Started::of(command.clone(), command.clone());
    let mut source = Sample::default();
    let mut tracked = TaskRows::default();
    let Ok(none) = tracked.update(&mut []).run(&mut source);
    assert_eq!(none, RowChanges::Unchanged);
    assert!(source.reads.is_empty());

    let row = row_for(&command)?;
    let mut rows = vec![row.clone()];
    let Ok(()) = tracked.track(&rows);
    let initial = tracked.update(&mut rows);
    assert!(source.reads.is_empty());
    assert_eq!(initial.run(&mut source), Ok(RowChanges::Unchanged));
    source.revision = 1;
    source.running.started.push(started);
    assert_eq!(
      tracked.update(&mut rows).run(&mut source),
      Ok(RowChanges::Paint)
    );
    assert_eq!(
      tracked.update(&mut rows).run(&mut source),
      Ok(RowChanges::Unchanged)
    );

    let mut stacked = row.clone();
    stacked.stacked = true;
    let mut fresh = vec![stacked, row];
    let Ok(()) = tracked.track(&fresh);
    assert_eq!(
      tracked.update(&mut fresh).run(&mut source),
      Ok(RowChanges::Layout)
    );
    source.revision = 2;
    source.running.started.clear();
    assert_eq!(
      tracked.update(&mut fresh).run(&mut source),
      Ok(RowChanges::Layout)
    );
    assert_eq!(source.reads, [0, 1, 1, 2]);
    Ok(())
  }

  #[test]
  fn progress_on_a_wrapped_row_invalidates_its_layout() -> Result<(), Failure> {
    let Ok(command) = pairing("A");
    let Ok(started) = Started::of(command.clone(), command.clone());
    let mut row = row_for(&command)?;
    row.stacked = true;
    let mut rows = vec![row];
    let mut tracked = TaskRows::default();
    let Ok(()) = tracked.track(&rows);
    let Ok(changed) = tracked.show(
      &mut rows,
      &Running {
        started: vec![started],
      },
    );
    assert!(matches!(changed, RowChanges::Layout));

    Ok(())
  }

  #[test]
  fn a_second_press_while_the_first_runs_starts_nothing() {
    let Ok(one) = pairing("A");
    let Ok(started) = Started::of(one.clone(), one);
    assert_eq!(
      TaskEffect::Run(started.clone()).services(),
      Ok([Service::Process, Service::Panels].as_slice())
    );
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(started.clone()),
        TaskEvent::Start(started.clone()),
      ],
    );
    let launching = Started {
      process: Process::Launching(Interruption::None),
      ..started
    };

    assert_eq!(
      said.on(0),
      Ok(Some([TaskEffect::Run(launching.clone())].as_slice()))
    );
    assert_eq!(
      said.on(1),
      Ok(Some([].as_slice())),
      "the same command was started twice at once"
    );
    assert_eq!(said.state.started, vec![launching]);
  }

  #[test]
  fn once_it_has_answered_it_can_be_pressed_again() -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let Ok(started) = Started::of(one.clone(), one.clone());
    let Ok(answer) = answered(&one, ExitStatus::Success);
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(started.clone()),
        TaskEvent::Ended(Ended {
          answer,
          notification: None,
        }),
        TaskEvent::Start(started),
      ],
    );

    assert_eq!(said.on(2), said.on(0));
    assert_eq!(said.state.running(&one), Ok(Progress::Running));

    Ok(())
  }

  #[test]
  fn two_devices_pair_apart() {
    let Ok(one) = pairing("A");
    let Ok(other) = pairing("B");
    let Ok(first) = Started::of(one.clone(), one);
    let Ok(second) = Started::of(other.clone(), other);
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(first.clone()),
        TaskEvent::Start(second.clone()),
      ],
    );

    let launching = |task: Started| Started {
      process: Process::Launching(Interruption::None),
      ..task
    };
    assert_eq!(
      said.effects(),
      Ok(vec![
        TaskEffect::Run(launching(first)),
        TaskEffect::Run(launching(second))
      ])
    );
  }

  #[test]
  fn a_row_is_in_progress_while_its_command_runs_and_itself_again_after() -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let Ok(other) = pairing("B");
    let first = row_for(&one)?;
    let second = row_for(&other)?;
    let rows = vec![first, second];
    let Ok(started) = Started::of(one.clone(), one);
    let running = Running {
      started: vec![started],
    };
    let Ok(shown) = shown(rows.clone(), &running);
    let lit = shown.first().ok_or("no first row")?;
    let unlit = shown.get(1).ok_or("no second row")?;

    assert_eq!((lit.says.as_str(), lit.aside.as_str()), ("Pairing", YET));
    assert!(lit.does.is_none(), "a row in progress can still be pressed");
    assert_eq!(lit.progress(), Ok(Progress::Running));
    assert_eq!(
      (unlit.says.as_str(), unlit.progress()),
      ("Pair", Ok(Progress::Idle)),
      "the other device's row was lit by this one's pairing"
    );

    let Ok(after) = super::shown(rows, &Running::default());
    let back = after.first().ok_or("no first row")?;

    assert_eq!((back.says.as_str(), back.aside.as_str()), ("Pair", ""));
    assert!(back.does.is_some());

    Ok(())
  }

  #[test]
  fn a_row_stands_for_what_its_press_started_when_that_was_not_the_command_it_names()
  -> Result<(), Failure> {
    let Ok(plain) = pairing("A");
    let Ok(typed) = with_a_pin("A");
    let Ok(started) = Started::of(typed, plain.clone());
    let running = Running {
      started: vec![started],
    };
    let row = row_for(&plain)?;
    let Ok(shown) = shown(vec![row], &running);
    let lit = shown.first().ok_or("no row")?;

    assert_eq!(lit.progress(), Ok(Progress::Running));

    Ok(())
  }

  #[test]
  fn a_task_posts_its_reply_once_for_each_completion_status() {
    let Ok(command) = pairing("A");
    let Ok(reply) = said("Pairing ended");
    let statuses = [
      ExitStatus::Success,
      ExitStatus::Failure(Some(1)),
      ExitStatus::Interrupt,
    ];

    for status in statuses {
      let Ok(answer) = answered(&command, status);
      let Ok(started) = Started::of(command.clone(), command.clone());
      let Ok(trace) = console_core_state_machine::run::<Tasks>(
        &(),
        &[
          TaskEvent::Start(started),
          TaskEvent::Ended(Ended {
            answer,
            notification: Some(reply.clone()),
          }),
        ],
      );

      assert_eq!(
        trace.on(1),
        Ok(Some([TaskEffect::Notify(reply.clone())].as_slice()))
      );
      assert!(trace.state.started.is_empty());
    }
  }

  #[test]
  fn a_program_is_answered_with_what_it_printed_what_it_complained_of_and_how_it_ended()
  -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let kept = kept()?;
    let Ok(talking) = Command::external(
      Program::Sh,
      &["-c", "echo one; echo two; echo why >&2; exit 3"],
    );
    let Ok(task) = Started::of(talking.clone(), talking.clone());
    let Ok(started) = sent(&kept.actor, TaskEvent::Start(task));
    let Ok(answer) = ran(
      &kept.actor,
      &talking,
      Speaks::AtTheEnd,
      Application("Console"),
      None,
    );

    assert_eq!(started.len(), 1);
    assert_eq!(answer.output, "one\ntwo");
    assert_eq!(answer.error_output, "why");
    assert_eq!(answer.status, ExitStatus::Failure(Some(3)));
    let Ok(()) = crate::background_work::PROCESS_JOBS.run(kept.scope.close());

    Ok(())
  }

  #[test]
  fn private_task_input_is_absent_from_arguments_and_echoed_output() -> Result<(), Failure> {
    let Ok(_turn) = crate::frames::serial_fixture();
    let kept = kept()?;
    let Ok(command) = Command::external(
      Program::Sh,
      &[
        "-c",
        "IFS= read -r line && printf '%s' \"$line\" && printf '%s' \"$line\" >&2 && test \"${#line}\" -eq 12 && ! read -r extra",
      ],
    );
    let Ok(prompt) = Task::of(command);
    let Ok(task) = prompt.with_private_line("  test word ");
    let Ok(answer) = ran(
      &kept.actor,
      &task.command,
      task.speaks,
      task.application,
      task.input,
    );
    let Ok(()) = crate::background_work::PROCESS_JOBS.run(kept.scope.close());
    assert_eq!(answer.status, ExitStatus::Success);
    assert!(!format!("{answer:?}").contains("test word"));
    assert!(answer.output.is_empty());
    assert!(answer.error_output.is_empty());
    Ok(())
  }

  #[test]
  fn an_interrupt_is_said_to_the_process_the_command_began_as() -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let Ok(started) = Started::of(one.clone(), one.clone());
    let identity = an_identity()?;
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(started),
        TaskEvent::Began(Began {
          command: one.clone(),
          identity,
        }),
        TaskEvent::Interrupt(one.clone()),
        TaskEvent::Interrupt(one),
      ],
    );

    assert_eq!(
      said.on(1),
      Ok(Some([].as_slice())),
      "a command that began was interrupted before anyone asked"
    );
    assert_eq!(
      said.on(2),
      Ok(Some(
        [TaskEffect::Interrupt(identity, Insistence::Ask)].as_slice()
      ))
    );
    assert_eq!(
      said.on(3),
      Ok(Some(
        [TaskEffect::Interrupt(identity, Insistence::Insist)].as_slice()
      )),
      "asking twice did not insist"
    );

    Ok(())
  }

  #[test]
  fn an_interrupt_that_came_before_the_command_began_is_said_when_it_begins()
  -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let Ok(started) = Started::of(one.clone(), one.clone());
    let identity = an_identity()?;
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(started),
        TaskEvent::Interrupt(one.clone()),
        TaskEvent::Began(Began {
          command: one,
          identity,
        }),
      ],
    );

    assert_eq!(said.on(1), Ok(Some([].as_slice())));
    assert_eq!(
      said.on(2),
      Ok(Some(
        [TaskEffect::Interrupt(identity, Insistence::Ask)].as_slice()
      )),
      "the interrupt was lost while the command started"
    );

    Ok(())
  }

  #[test]
  fn a_row_interrupts_what_its_own_press_started() -> Result<(), Failure> {
    let Ok(plain) = pairing("A");
    let Ok(typed) = with_a_pin("A");
    let Ok(other) = pairing("B");
    let Ok(started) = Started::of(typed.clone(), plain.clone());
    let Ok(beside) = Started::of(other.clone(), other.clone());
    let identity = an_identity()?;
    let elsewhere = an_identity()?;
    let Ok(said) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(started),
        TaskEvent::Start(beside),
        TaskEvent::Began(Began {
          command: typed,
          identity,
        }),
        TaskEvent::Began(Began {
          command: other,
          identity: elsewhere,
        }),
        TaskEvent::Interrupt(plain),
      ],
    );

    assert_eq!(
      said.on(4),
      Ok(Some(
        [TaskEffect::Interrupt(identity, Insistence::Ask)].as_slice()
      ))
    );

    Ok(())
  }

  #[test]
  fn stopping_a_shared_row_escalates_each_process_independently() -> Result<(), Failure> {
    let Ok(row) = pairing("shared");
    let Ok(one) = pairing("A");
    let Ok(other) = pairing("B");
    let Ok(first) = Started::of(one.clone(), row.clone());
    let Ok(second) = Started::of(other.clone(), row.clone());
    let a = an_identity()?;
    let b = an_identity()?;
    let Ok(answer) = answered(&one, ExitStatus::Interrupt);
    let Ok(trace) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(first),
        TaskEvent::Start(second),
        TaskEvent::Interrupt(one.clone()),
        TaskEvent::Began(Began {
          command: other,
          identity: b,
        }),
        TaskEvent::Began(Began {
          command: one,
          identity: a,
        }),
        TaskEvent::Interrupt(row.clone()),
        TaskEvent::Ended(Ended {
          answer,
          notification: None,
        }),
        TaskEvent::Interrupt(row),
      ],
    );

    assert_eq!(trace.on(2), Ok(Some([].as_slice())));
    assert_eq!(trace.on(3), Ok(Some([].as_slice())));
    assert_eq!(
      trace.on(4),
      Ok(Some([TaskEffect::Interrupt(a, Insistence::Ask)].as_slice()))
    );
    assert_eq!(
      trace.on(5),
      Ok(Some(
        [
          TaskEffect::Interrupt(a, Insistence::Insist),
          TaskEffect::Interrupt(b, Insistence::Ask),
        ]
        .as_slice()
      ))
    );
    assert_eq!(trace.on(6), Ok(Some([].as_slice())));
    assert_eq!(
      trace.on(7),
      Ok(Some(
        [TaskEffect::Interrupt(b, Insistence::Insist)].as_slice()
      ))
    );
    assert_eq!(trace.state.started.len(), 1);
    Ok(())
  }

  #[test]
  fn a_failed_launch_releases_its_row_and_delivers_one_notification() -> Result<(), Failure> {
    let Ok(command) = pairing("A");
    let Ok(task) = Started::of(command.clone(), command.clone());
    let Ok(answer) = answered(&command, ExitStatus::Failure(None));
    let Ok(notice) = said("Pairing failed");
    let ended = TaskEvent::Ended(Ended {
      answer,
      notification: Some(notice.clone()),
    });
    let identity = an_identity()?;
    let Ok(trace) = console_core_state_machine::run::<Tasks>(
      &(),
      &[
        TaskEvent::Start(task),
        TaskEvent::Interrupt(command.clone()),
        ended.clone(),
        ended,
        TaskEvent::Began(Began { command, identity }),
      ],
    );

    assert_eq!(
      trace.on(2),
      Ok(Some([TaskEffect::Notify(notice)].as_slice()))
    );
    assert_eq!(trace.on(3), Ok(Some([].as_slice())));
    assert_eq!(trace.on(4), Ok(Some([].as_slice())));
    assert!(trace.state.started.is_empty());
    Ok(())
  }

  #[test]
  fn interrupting_what_is_not_running_does_nothing() {
    let Ok(one) = pairing("A");
    let Ok(said) = console_core_state_machine::run::<Tasks>(&(), &[TaskEvent::Interrupt(one)]);

    assert_eq!(said.effects(), Ok(Vec::new()));
    assert_eq!(said.state, Running::default());
  }

  #[test]
  fn an_answer_after_an_interrupt_says_it_was_interrupted_unless_it_finished_first()
  -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let Ok(started) = Started::of(one.clone(), one.clone());
    let Ok(launch) = Tasks::transition(Running::default(), TaskEvent::Start(started));
    let unasked = launch.state;
    let Ok(stop) = Tasks::transition(unasked.clone(), TaskEvent::Interrupt(one.clone()));
    let asked = stop.state;
    let Ok(cut_short) = answered(&one, ExitStatus::Failure(None));
    let Ok(finished) = answered(&one, ExitStatus::Success);

    assert_eq!(
      asked
        .answered(cut_short.clone())
        .map(|answer| answer.status),
      Ok(ExitStatus::Interrupt)
    );
    assert_eq!(
      asked.answered(finished).map(|answer| answer.status),
      Ok(ExitStatus::Success)
    );
    assert_eq!(
      unasked.answered(cut_short).map(|answer| answer.status),
      Ok(ExitStatus::Failure(None))
    );

    Ok(())
  }

  #[test]
  fn a_row_in_progress_can_be_asked_to_stop_and_one_that_is_not_cannot() -> Result<(), Failure> {
    let Ok(one) = pairing("A");
    let row = row_for(&one)?;
    let Ok(started) = Started::of(one.clone(), one);
    let running = Running {
      started: vec![started],
    };
    let Ok(lit) = shown(vec![row.clone()], &running);
    let Ok(unlit) = shown(vec![row], &Running::default());

    assert!(
      lit
        .first()
        .is_some_and(|running_row| running_row.more.is_some()),
      "a row in progress has nothing else to offer, so nothing can stop it"
    );
    assert!(
      unlit
        .first()
        .is_some_and(|idle_row| idle_row.more.is_none())
    );

    Ok(())
  }
}
