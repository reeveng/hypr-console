use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::cmp::Ordering;
use std::fmt;
use std::fs::File;
use std::io;
use std::process::{ExitCode, ExitStatus};

use console_application_settings::display::{self, Side};
pub(super) use console_application_settings::display::{screen, selected};
use console_compositor::setup::{
  self, Mode, ModeMatch, Output, OutputRule, Outputs, WorkspaceLocations, workspace_selector,
};
use console_compositor::{DispatchResult, HyprctlError, Operation, Script};
use console_core_internal_programs::LocalInternalPrograms;
use console_core_internal_programs::{CONFIRM_DOES, InternalProgram};
use console_program_lifetime::{Children, Effect, LocalChildren};
use console_waiting::clock::{Clock, LiveClock};
use console_waiting::{Ready, Schedule};

const APPLY_WAIT: Duration = Duration::from_secs(2);
const KEEP_WAIT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub(super) enum DisplayError {
  Edit(io::Error),
  Editing,
  Compositor(HyprctlError),
  Observation(console_compositor::BatchError),
  Rejected(String),
  Disconnected,
  NotApplied,
  Confirmation(io::Error),
  ConfirmationStatus(ExitStatus),
  MissingConnector,
  UnknownOutput,
  UnsupportedMode,
  InvalidSide,
  MissingReference,
  Overlap,
  MissingExtendedDisplay,
  UnavailableMirror,
  Usage,
}

impl DisplayError {}

impl fmt::Display for DisplayError {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Edit(fault) | Self::Confirmation(fault) => fmt::Display::fmt(fault, output),
Self::Editing => output.write_str("another display change is in progress"),
Self::Compositor(fault) => fmt::Display::fmt(fault, output),
Self::Observation(fault) => fmt::Display::fmt(fault, output),
Self::Rejected(reason) => output.write_str(reason),
Self::Disconnected => output.write_str("the display finished disconnecting"),
Self::NotApplied => output.write_str("the display did not accept the requested settings"),
Self::ConfirmationStatus(status) => {
        write!(output, "the confirmation could not open: {status}")
      }
Self::MissingConnector => output.write_str("a display connector is required"),
Self::UnknownOutput => output.write_str("the display is no longer connected"),
Self::UnsupportedMode => output.write_str("this display does not advertise that mode"),
Self::InvalidSide => output.write_str("choose Left, Right, Above, or Below"),
Self::MissingReference => output.write_str("the reference display is unavailable"),
Self::Overlap => output.write_str("that position overlaps another display"),
Self::MissingExtendedDisplay => output.write_str("another active display is required"),
Self::UnavailableMirror => output.write_str("the display cannot mirror that source"),
Self::Usage => output.write_str(
        "usage: console-scale display CONNECTOR mode MODE | place CONNECTOR SIDE | extend | mirror CONNECTOR",
      ),
    }
  }
}

pub(super) fn edit() -> Result<File, DisplayError> {
  let edit =
    console_compositor::LocalCompositor::run(setup::try_edit()).map_err(DisplayError::Edit)?;
  edit.ok_or(DisplayError::Editing)
}

pub(super) fn edit_for_restore() -> Result<File, DisplayError> {
  let deadline = KEEP_WAIT.within_limits_add(APPLY_WAIT.within_limits_multiply(2));
  let Ok(schedule) = Schedule::asking_every(deadline, POLL);
  let Ok(available) =
    console_waiting::clock::LiveClock::run(console_waiting::until_some(schedule, || {
      Ok(
        match console_compositor::LocalCompositor::run(setup::try_edit()) {
          Ok(Some(editing)) => Some(Ok(editing)),
          Ok(None) => None,
          Err(fault) => Some(Err(DisplayError::Edit(fault))),
        },
      )
    }));

  match available {
    Some(result) => result,
    None => Err(DisplayError::Editing),
  }
}

#[must_use]
pub(super) fn failed(fault: &str) -> core::result::Result<ExitCode, console_core_never::Never> {
  eprintln!("{fault}");
  Ok(ExitCode::FAILURE)
}

fn expected(
  rule: OutputRule<'_>,
  current: &Output,
  outputs: &[Output],
) -> core::result::Result<Ready, console_core_never::Never> {
  let Ok(reading) = current.rule(outputs);
  let Ok(mode) = current.current_mode();
  let Ok(agreement) = rule.matches_mode_and_scale(mode, current.scale);
  let matches = agreement == ModeMatch::Same
    && reading.transform == rule.transform
    && reading.mirror == rule.mirror
    && (rule.mirror.is_some() || reading.position == rule.position);

  Ok(Ready::from(matches))
}

pub(super) fn apply(rule: OutputRule<'_>, id: i64) -> Result<(), DisplayError> {
  let applied_rule = console_compositor::LocalCompositor::run(setup::configure_output(rule, id))
    .map_err(|fault| DisplayError::Rejected(fault.to_string()))?;

  let Ok(patience) = Schedule::asking_every(APPLY_WAIT, POLL);
  let confirmed = LiveClock::run(console_waiting::confirm(
    patience,
    &mut (),
    applied_rule,
    |()| {
      console_compositor::LocalCompositor::run(console_compositor::ask(Outputs))
        .map_err(DisplayError::Compositor)
    },
    |desired, outputs| {
      let current = outputs
        .iter()
        .find(|output| output.connector == desired.connector && output.id == id)
        .ok_or(DisplayError::Disconnected)?;
      let Ok(agreement) = expected(*desired, current, outputs);
      Ok(agreement)
    },
  ))?;
  confirmed.map(|_outputs| ()).ok_or(DisplayError::NotApplied)
}

#[must_use]
pub(super) fn restored(
  previous: OutputRule<'_>,
  wanted: OutputRule<'_>,
  id: i64,
  fault: &str,
) -> core::result::Result<ExitCode, console_core_never::Never> {
  Ok(match restore(previous, wanted, id) {
    Ok(()) => {
      let Ok(explicit_value) = failed(fault);
      explicit_value
    }
    Err(restore) => {
      let Ok(explicit_value) = failed(&format!(
        "{fault}. Could not restore the display: {restore}"
      ));
      explicit_value
    }
  })
}

fn restore(
  mut previous: OutputRule<'_>,
  wanted: OutputRule<'_>,
  id: i64,
) -> Result<(), DisplayError> {
  let live = console_compositor::LocalCompositor::run(console_compositor::ask(Outputs))
    .map_err(DisplayError::Compositor)?;

  let current = live
    .iter()
    .find(|output| output.id == id && output.connector == previous.connector);
  let connected = match current {
    Some(output) => output,
    None => return Ok(()),
  };

  previous.touch = wanted.touch;

  previous.mirror = previous
    .mirror
    .reject(|mirror| !live.iter().any(|output| output.connector == *mirror));

  apply(previous, connected.id)
}

enum Confirmation {
  Retain,
  Revert,
}

#[must_use = "this effect does nothing until it is run"]
fn keep<TimeSource: Clock>(
  children: &mut impl Children,
) -> impl Effect<Confirmation, DisplayError, TimeSource> {
  move |clock: &mut TimeSource| keep_with(children, clock)
}

fn keep_with(
  children: &mut impl Children,
  clock: &mut impl Clock,
) -> Result<Confirmation, DisplayError> {
  let mut dialog = confirm_dialog()?;
  let outcome = match poll_confirmation(&mut dialog, children, clock) {
    Ok(Some(confirmed)) => return Ok(confirmed),
    Err(fault) => Err(fault),
    Ok(None) => Ok(Confirmation::Revert),
  };
  stop_dialog(&mut dialog, children)?;

  outcome
}

fn confirm_dialog() -> Result<console_program_lifetime::Detached, DisplayError> {
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Confirm.command());
  command
    .env(CONFIRM_DOES, "Keep")
    .arg("Keep these display settings? Reverting in 15 seconds.");
  let dialog = console_program_lifetime::let_go()
    .run(&mut command)
    .map_err(DisplayError::Confirmation)?;

  Ok(dialog)
}

fn poll_confirmation(
  dialog: &mut console_program_lifetime::Detached,
  children: &mut impl Children,
  clock: &mut impl Clock,
) -> Result<Option<Confirmation>, DisplayError> {
  let Ok(patience) = Schedule::asking_every(KEEP_WAIT, POLL);
  let mut checking = (dialog, children);

  console_waiting::until_some_handed_result(
    patience,
    &mut checking,
    |(process, child_service)| {
      let status = process
        .try_wait()
        .run(&mut **child_service)
        .map_err(DisplayError::Confirmation)?;
      status.map(confirmation_status).transpose()
    },
  )
  .run(clock)
}

fn confirmation_status(status: ExitStatus) -> Result<Confirmation, DisplayError> {
  match status.code() {
    Some(0) => Ok(Confirmation::Retain),
    Some(1) => Ok(Confirmation::Revert),
    Some(_) | None => Err(DisplayError::ConfirmationStatus(status)),
  }
}

fn stop_dialog(
  dialog: &mut console_program_lifetime::Detached,
  children: &mut impl Children,
) -> Result<(), DisplayError> {
  match dialog.kill().run(children) {
    Ok(()) => {}
    Err(fault) => ignore_dead(fault)?,
  }

  let _status = dialog
    .wait()
    .run(children)
    .map_err(DisplayError::Confirmation)?;

  Ok(())
}

fn ignore_dead(fault: io::Error) -> Result<(), DisplayError> {
  match fault.kind().cmp(&io::ErrorKind::InvalidInput) {
    Ordering::Equal => Ok(()),
    Ordering::Less | Ordering::Greater => Err(DisplayError::Confirmation(fault)),
  }
}

fn restore_workspaces(before: &[setup::WorkspaceLocation]) -> Result<(), DisplayError> {
  match before {
    [] => {
      return Ok(());
    }
    [_, ..] => {}
  }

  let (after, outputs) = console_compositor::LocalCompositor::run(
    console_compositor::ask_together(WorkspaceLocations, Outputs),
  )
  .map_err(DisplayError::Observation)?;
  let Ok(moved) = moved_workspaces(before, &after, &outputs);

  place_workspaces(&moved)
}

#[must_use]
fn moved_workspaces<'a>(
  before: &'a [setup::WorkspaceLocation],
  after: &[setup::WorkspaceLocation],
  outputs: &[Output],
) -> Result<Vec<(String, &'a String)>, Never> {
  let connected: std::collections::HashSet<_> = outputs
    .iter()
    .reject(|output| output.mirror.is_some())
    .map(|output| output.connector.as_str())
    .collect();
  let mut locations = std::collections::HashMap::new();

  for now in after {
    locations
      .entry(now.workspace.id)
      .or_insert_with(std::collections::BTreeSet::new)
      .insert(now.connector.as_str());
  }

  Ok(
    before
      .iter()
      .reject(|saved| !connected.contains(saved.connector.as_str()))
      .reject(|saved| {
        !locations
          .get(&saved.workspace.id)
          .is_some_and(|current| current.len() > 1 || !current.contains(saved.connector.as_str()))
      })
      .map(|saved| {
        let Ok(selector) = workspace_selector(saved.workspace.id, &saved.workspace.named);

        (selector, &saved.connector)
      })
      .collect(),
  )
}

fn place_workspaces(moved: &[(String, &String)]) -> Result<(), DisplayError> {
  match moved {
    [] => return Ok(()),
    [_, ..] => {}
  }

  let operations: Vec<_> = moved
    .iter()
    .map(|(workspace, output)| Operation::MoveWorkspaceToOutput { workspace, output })
    .collect();
  let Ok(script) = Script::operations(&operations);
  let Ok(answer) = console_compositor::LocalCompositor::run(script.run());

  match answer {
    DispatchResult::Success => Ok(()),
    DispatchResult::Failure(reason) => Err(DisplayError::Rejected(reason)),
  }
}

enum Change<'a> {
  Unchanged,
  Wanted(OutputRule<'a>),
}

fn with_mode<'a>(
  display: &Output,
  rule: OutputRule<'a>,
  written: &str,
) -> Result<OutputRule<'a>, DisplayError> {
  let mode = Mode::read(written).map_err(|_invalid| DisplayError::UnsupportedMode)?;
  let Ok(current) = display.current_mode();
  let Ok(agreement) = current.matches(mode);

  match agreement {
    ModeMatch::Same => Ok(rule),
    ModeMatch::Different => adjusted_mode(display, rule, mode),
  }
}

fn adjusted_mode<'a>(
  display: &Output,
  rule: OutputRule<'a>,
  mode: Mode,
) -> Result<OutputRule<'a>, DisplayError> {
  let () = display
    .available_modes
    .contains(&mode)
    .then_some(())
    .ok_or(DisplayError::UnsupportedMode)?;
  let scale = match mode.size.cmp(&display.mode) {
    Ordering::Equal => rule.scale,
    Ordering::Less | Ordering::Greater => {
      let Ok(adjusted) = display::pixel_aligned_scale(mode.size, display.scale);

      adjusted
    }
  };

  Ok(OutputRule {
    mode: mode.size,
    refresh: mode.refresh,
    scale,
    ..rule
  })
}

struct PlaceWords<'a> {
  anchor: &'a str,
  side: &'a str,
}

fn change<'a>(
  display: &'a Output,
  outputs: &'a [Output],
  arguments: &[String],
) -> Result<Change<'a>, DisplayError> {
  let Ok(mut rule) = display.rule(outputs);
  let (action, operands) = arguments.split_first().ok_or(DisplayError::Usage)?;
  apply_action(display, outputs, action, operands, &mut rule)?;
  let Ok(ready) = expected(rule, display, outputs);

  Ok(match ready {
    Ready::Yes => Change::Unchanged,
    Ready::NotYet => Change::Wanted(rule),
  })
}

fn apply_action<'a>(
  display: &'a Output,
  outputs: &'a [Output],
  action: &str,
  operands: &[String],
  rule: &mut OutputRule<'a>,
) -> Result<(), DisplayError> {
  match (action, operands) {
    ("mode", [mode]) => mode_rule(display, rule, mode),
    ("place", [anchor, side]) => place_rule(
      display,
      outputs,
      PlaceWords {
        anchor: anchor.as_str(),
        side: side.as_str(),
      },
      rule,
    ),
    ("extend", []) => extend_rule(display, outputs, rule),
    ("mirror", [source]) => mirror_rule(display, outputs, source, rule),
    _invalid => Err(DisplayError::Usage),
  }
}

fn mode_rule<'a>(
  display: &Output,
  rule: &mut OutputRule<'a>,
  mode: &str,
) -> Result<(), DisplayError> {
  let adjusted = with_mode(display, *rule, mode)?;
  *rule = adjusted;

  Ok(())
}

fn place_rule<'a>(
  display: &'a Output,
  outputs: &'a [Output],
  words: PlaceWords<'_>,
  rule: &mut OutputRule<'a>,
) -> Result<(), DisplayError> {
  let side = Side::ALL
    .into_iter()
    .find(|one| one.word() == Ok(words.side))
    .ok_or(DisplayError::InvalidSide)?;
  let Ok(mut anchors) = display::outputs_for_layout(display, outputs);
  let anchor = anchors
    .find(|output| output.connector == words.anchor)
    .ok_or(DisplayError::MissingReference)?;
  let Ok(at) = display::placed(display, anchor, side);
  let Ok(placement) = display::placement(display, at, outputs);

  match placement {
    display::Placement::Overlapping => Err(DisplayError::Overlap),
    display::Placement::Available => {
      rule.position = at;
      rule.mirror = None;

      Ok(())
    }
  }
}

fn extend_rule<'a>(
  display: &'a Output,
  outputs: &'a [Output],
  rule: &mut OutputRule<'a>,
) -> Result<(), DisplayError> {
  match rule.mirror.cmp(&None) {
    Ordering::Equal => Ok(()),
    Ordering::Less | Ordering::Greater => {
      let Ok(extended) = display::extend(display, outputs);
      let checked_value = extended.ok_or(DisplayError::MissingExtendedDisplay)?;
      rule.position = checked_value;
      rule.mirror = None;

      Ok(())
    }
  }
}

fn mirror_rule<'a>(
  display: &'a Output,
  outputs: &'a [Output],
  source: &str,
  rule: &mut OutputRule<'a>,
) -> Result<(), DisplayError> {
  let Ok(mut sources) = display::mirror_sources(display, outputs);
  let source_2 = sources
    .find(|output| output.connector == source)
    .ok_or(DisplayError::UnavailableMirror)?;
  rule.position = source_2.position;
  rule.mirror = Some(&source_2.connector);

  Ok(())
}

enum TrialFault {
  Change(DisplayError),
  Rollback {
    initial: Option<DisplayError>,
    restore: DisplayError,
  },
}

impl From<DisplayError> for TrialFault {
  fn from(fault: DisplayError) -> Self {
    Self::Change(fault)
  }
}

impl fmt::Display for TrialFault {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Change(fault) => fmt::Display::fmt(fault, output),
      Self::Rollback {
        initial: Some(fault),
        restore,
      } => write!(output, "{fault}. Could not restore the display: {restore}"),
      Self::Rollback {
        initial: None,
        restore,
      } => write!(output, "Could not restore the display: {restore}"),
    }
  }
}

fn trial(arguments: &[String]) -> Result<ExitCode, TrialFault> {
  let (connector, arguments_2) = arguments
    .split_first()
    .ok_or(DisplayError::MissingConnector)?;
  let _editing = edit()?;
  let outputs = console_compositor::LocalCompositor::run(console_compositor::ask(Outputs))
    .map_err(DisplayError::Compositor)?;

  decide(connector, arguments_2, &outputs)
}

fn decide(
  connector: &str,
  arguments: &[String],
  outputs: &[Output],
) -> Result<ExitCode, TrialFault> {
  let Ok(chosen) = selected(outputs, Some(connector));
  let display = chosen.ok_or(DisplayError::UnknownOutput)?;
  let changed = change(display, outputs, arguments)?;

  match changed {
    Change::Unchanged => Ok(ExitCode::SUCCESS),
    Change::Wanted(rule) => finish_trial(display, outputs, rule),
  }
}

fn finish_trial(
  display: &Output,
  outputs: &[Output],
  wanted: OutputRule<'_>,
) -> Result<ExitCode, TrialFault> {
  let Ok(previous) = display.rule(outputs);
  let workspaces = workspaces_if_changed(&previous, &wanted)?;
  let Ok(applied) = applied_confirmation(wanted, display.id);

  match applied {
    Applied::Kept => Ok(ExitCode::SUCCESS),
    Applied::Revert(initial) => {
      let restored =
        restore(previous, wanted, display.id).and_then(|()| restore_workspaces(&workspaces));

      trial_result(initial, restored)
    }
  }
}

enum Applied {
  Kept,
  Revert(Option<DisplayError>),
}

fn workspaces_if_changed(
  previous: &OutputRule<'_>,
  wanted: &OutputRule<'_>,
) -> Result<Vec<setup::WorkspaceLocation>, TrialFault> {
  match previous.mirror.cmp(&wanted.mirror) {
    Ordering::Equal => Ok(Vec::new()),
    Ordering::Less | Ordering::Greater => {
      let places =
        console_compositor::LocalCompositor::run(console_compositor::ask(WorkspaceLocations))
          .map_err(DisplayError::Compositor)?;

      Ok(places)
    }
  }
}

fn applied_confirmation(
  wanted: OutputRule<'_>,
  id: i64,
) -> Result<Applied, console_core_never::Never> {
  Ok(
    match apply(wanted, id).and_then(|()| LiveClock::run(keep(&mut LocalChildren))) {
      Ok(Confirmation::Retain) => Applied::Kept,
      Ok(Confirmation::Revert) => Applied::Revert(None),
      Err(fault) => Applied::Revert(Some(fault)),
    },
  )
}

fn trial_result(
  initial: Option<DisplayError>,
  restored: Result<(), DisplayError>,
) -> Result<ExitCode, TrialFault> {
  match (initial, restored) {
    (None, Ok(())) => {
      println!("Previous display settings restored");

      Ok(ExitCode::SUCCESS)
    }
    (Some(fault), Ok(())) => Err(TrialFault::Change(fault)),
    (initial_2, Err(restore)) => Err(TrialFault::Rollback {
      initial: initial_2,
      restore,
    }),
  }
}

#[must_use]
pub(super) fn run(
  arguments: &[String],
) -> core::result::Result<ExitCode, console_core_never::Never> {
  Ok(match trial(arguments) {
    Ok(code) => code,
    Err(fault) => {
      let Ok(explicit_value) = failed(&fault.to_string());
      explicit_value
    }
  })
}
