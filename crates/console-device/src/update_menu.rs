//! The desktop's update panel and its approval handoff.

use std::error::Error;
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Output};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use console_concurrency::{HostWorkers, Workers};
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_notifications_client::delivery::Options;
use console_panel_user_interface::card::{Build, Card, Door};
use console_panel_user_interface::handoff::{self, DrawnBy};
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Page, Row, Rows};
use console_panel_user_interface::picker::{self, Again, Alone};
use console_panel_user_interface::surface;
use console_program_lifetime::{Effect, capture_output, wait_for_exit};

mod commands;
mod record;
mod work;

pub use commands::{UpdateProcesses, checked, output};
pub use record::{Hex, PreviousRelease, ReleaseSlot, UndoFault, hex, undo_target};
use work::{Check, CheckResult, Rollback, View, Work};

pub const WHO: &str = "console-update";
pub const PROMPT_ARGUMENT: &str = "--prompt";
pub const PROMPT: console_core_arguments::Flag = console_core_arguments::Flag {
  spelling: PROMPT_ARGUMENT,
  takes: console_core_arguments::Takes::None,
  about: "open Console Updates",
};
pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: WHO,
  about: "choose when to install or undo a Console update",
  flags: &[PROMPT],
  operands: console_core_arguments::Operands::None,
};
pub const AVAILABLE_UPDATE: &str = "--available-update";

const UNDO: &str = "Undo last update";

pub type UpdateError = Box<dyn Error>;

pub fn door(_arguments: &[String]) -> Result<Door, Never> {
  Door::closing(WHO)
}

#[derive(Clone)]
enum Choice {
  Install(String),
  Undo(PreviousRelease),
}

pub trait UpdateMenuServices: UpdateProcesses {
  fn alone(&mut self) -> Result<Alone, Never>;

  fn handoff(&mut self) -> Result<DrawnBy, Never>;

  fn show(&mut self, build: Build) -> Result<(), Never>;
}

pub struct LocalUpdates;

impl LocalUpdates {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl UpdateProcesses for LocalUpdates {
  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_output().run(command)
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }
}

impl UpdateMenuServices for LocalUpdates {
  fn alone(&mut self) -> Result<Alone, Never> {
    picker::alone_once_drawn(WHO, Again::Closes)
  }

  fn handoff(&mut self) -> Result<DrawnBy, Never> {
    handoff::LocalHandoff::run(handoff::stood_in(WHO, &[PROMPT_ARGUMENT.to_owned()]))
  }

  fn show(&mut self, build: Build) -> Result<(), Never> {
    surface::show(build, 0, None)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Dependency: UpdateMenuServices>() -> impl Effect<(), UpdateError, Dependency> {
  move |services: &mut Dependency| {
    let Ok(alone) = services.alone();

    match alone {
      Alone::No => return Ok(()),
      Alone::Yes => {}
    }

    let Ok(drawn) = services.handoff();

    match drawn {
      DrawnBy::ByTheHost => Ok(()),
      DrawnBy::Here => show_locally(services),
    }
  }
}

fn show_locally(services: &mut impl UpdateMenuServices) -> Result<(), UpdateError> {
  let Ok((build, work, selected)) = prepare();
  let Ok(()) = services.show(build);
  let Ok(selection) = finish_selection(work, selected);

  match selection {
    Some(choice) => chosen(choice, services),
    None => Ok(()),
  }
}

fn finish_selection(work: Work, selected: Receiver<Choice>) -> Result<Option<Choice>, Never> {
  let Ok(()) = work.close();
  Ok(match selected.try_recv() {
    Ok(choice) => Some(choice),
    Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
  })
}

pub fn card(_asked: &[String]) -> Result<Card, Never> {
  let Ok((build, work, selected)) = prepare();
  let Ok(card) = Card::new(build);

  card.shutting(Box::new(move || {
    let Ok(selection) = finish_selection(work, selected);
    selection.map_or(Ok(()), prompt)
  }))
}

fn prompt(choice: Choice) -> Result<(), Never> {
  let started = HostWorkers::run(move |workers: &mut HostWorkers| {
    workers.start("console-update-approval".to_owned(), move || {
      match chosen(choice, &mut LocalUpdates) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("Console Updates: {fault}"),
      }
    })
  });

  match started {
    Ok(worker) => {
      drop(worker);
      Ok(())
    }
    Err(fault) => {
      console_core_logging::warn!(
        "Console Updates: could not start the approval prompt: {fault}"
      );
      Ok(())
    }
  }
}

fn prepare() -> Result<(Build, Work, Receiver<Choice>), Never> {
  let (select, selected) = sync_channel(1);
  let Ok((work, checking, initial)) = Work::new();
  let reader = work.clone();
  let build = Box::new(move || {
    let actions = Actions { checking, select };
    let Ok(first) = rows(&initial, &actions);
    let Ok(current) = Rows::computed(move || match reader.view() {
      Ok(Some(view)) => {
        let Ok(drawn) = rows(&view, &actions);

        drawn
      }
      Ok(None) => Vec::new(),
    });
    let Ok(page) = Page::new("Console Updates", current);
    let Ok(compact) = page.compact();
    let Ok(menu) = compact.meanwhile(move || first.clone());

    vec![menu]
  });

  Ok((build, work, selected))
}

fn chosen(choice: Choice, processes: &mut impl UpdateProcesses) -> Result<(), UpdateError> {
  match choice {
    Choice::Install(tag) => install_prompt(&tag, processes),
    Choice::Undo(previous) => undo_with_notice(&previous, processes),
  }
}

fn undo_with_notice(
  previous: &PreviousRelease,
  processes: &mut impl UpdateProcesses,
) -> Result<(), UpdateError> {
  match undo(previous, processes) {
    Ok(()) => Ok(()),
    Err(fault) => {
      let Ok(mut notice) =
        Options::default().command("Could not undo Console update", Some(&fault.to_string()));

      match checked(&mut notice).run(processes) {
        Ok(()) => {}
        Err(posting) => {
          console_core_logging::warn!(
            "Console Updates: could not show the rollback failure: {posting}"
          )
        }
      }

      Err(fault)
    }
  }
}

struct Actions {
  checking: SyncSender<u64>,
  select: SyncSender<Choice>,
}

fn rows(view: &View, actions: &Actions) -> Result<Vec<Row>, Never> {
  match &view.rollback {
    Rollback::Resume(tag) => {
      let Ok(action) = choose(actions.select.clone(), Choice::Install(tag.clone()));
      let Ok(resume) = Row::new("Finish interrupted update", Aside(tag), action);
      return Ok(vec![resume]);
    }
    Rollback::Pending => {
      let Ok(pending) = Row::naming("Recovery needs an administrator", Aside("Pending"));
      return Ok(vec![pending]);
    }
    Rollback::Checking | Rollback::Absent | Rollback::Available(_) | Rollback::Unavailable => {}
  }

  update_rows(view, actions)
}

fn update_rows(view: &View, actions: &Actions) -> Result<Vec<Row>, Never> {
  let check = match &view.check {
    Check::Checking(_) => Row::naming("Check for updates", Aside("Checking…")),
    Check::Ready { attempt, result } => {
      let Ok(aside) = check_label(result);
      let Ok(action) = check_action(actions.checking.clone(), *attempt);

      Row::new("Check for updates", Aside(aside), action)
    }
  };
  let Ok(check_2) = check;
  let mut drawn = vec![check_2];

  match &view.check {
    Check::Ready {
      result: CheckResult::Available(tag),
      ..
    } => {
      let Ok(action) = choose(actions.select.clone(), Choice::Install(tag.clone()));
      let Ok(install) = Row::new("Install update", Aside(tag), action);

      drawn.push(install);
    }
    Check::Ready {
      result: CheckResult::Failed(fault),
      ..
    } => {
      let detail = fault.clone();
      let Ok(action) = Handler::and_stay(move |_| {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::notify(
            console_notifications_client::Application("Console Updates"),
            "Could not check for updates",
            Some(&detail),
          ),
        );
      });
      let Ok(reason) = Row::new("Could not check for updates", Aside("Details"), action);

      drawn.push(reason);
    }
    Check::Checking(_)
    | Check::Ready {
      result: CheckResult::NotChecked | CheckResult::Current,
      ..
    } => {}
  }

  let Ok(undo) = undo_row(&view.rollback, &actions.select);
  drawn.push(undo);

  Ok(drawn)
}

fn check_label(result: &CheckResult) -> Result<&'static str, Never> {
  Ok(match result {
    CheckResult::NotChecked => "GitHub Releases",
    CheckResult::Current => "Up to date",
    CheckResult::Available(_) => "Update available",
    CheckResult::Failed(_) => "Check failed",
  })
}

#[cfg_attr(
  dylint_lib = "explicit063_fault_has_recovery",
  expect(
    explicit063_fault_has_recovery,
    reason = "a full queue already holds the single check requested by this row"
  )
)]
fn check_action(checking: SyncSender<u64>, seen: u64) -> Result<Handler, Never> {
  Handler::and_stay(move |_| match checking.try_send(seen) {
    Ok(()) | Err(TrySendError::Full(_)) => {}
    Err(TrySendError::Disconnected(_)) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Console Updates"),
          "Could not start the update check",
          None,
        ),
      );
    }
  })
}

fn undo_row(rollback: &Rollback, select: &SyncSender<Choice>) -> Result<Row, Never> {
  match rollback {
    Rollback::Checking => Row::naming(UNDO, Aside("Checking previous release…")),
    Rollback::Available(previous) => {
      let Ok(action) = choose(select.clone(), Choice::Undo(previous.clone()));
      Row::new(UNDO, Aside(&previous.label), action)
    }
    Rollback::Absent => Row::naming(UNDO, Aside("No previous release")),
    Rollback::Pending | Rollback::Resume(_) => {
      Row::naming(UNDO, Aside("A release switch is pending"))
    }
    Rollback::Unavailable => Row::naming(UNDO, Aside("Previous release unavailable")),
  }
}

fn choose(send: SyncSender<Choice>, choice: Choice) -> Result<Handler, Never> {
  Handler::call(move |_| {
    let _selection_is_reported_once = send.try_send(choice.clone());
    ActionOutcome::Close
  })
}

fn rollback_command() -> Result<Command, Never> {
  let Ok(updater) = InternalProgram::Update.path();
  let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
  sudo.args(["-n", "--", updater, "--rollback-status"]);

  Ok(sudo)
}

fn previous(status: &str) -> Result<Rollback, UpdateError> {
  match status {
    "none" => Ok(Rollback::Absent),
    "pending" => Ok(Rollback::Pending),
    split_rest => rollback_record(split_rest),
  }
}

fn rollback_record(record: &str) -> Result<Rollback, UpdateError> {
  let (target, label) = record
    .split_once('\n')
    .ok_or("invalid previous release status")?;

  match target {
    "resume" => pending_release(label),
    _ => {
      undo_target(target)?;

      Ok(Rollback::Available(PreviousRelease {
        target: target.to_owned(),
        label: label.to_owned(),
      }))
    }
  }
}

fn pending_release(label: &str) -> Result<Rollback, UpdateError> {
  let valid = label
    .as_bytes()
    .first()
    .is_some_and(|_| !label.contains('\n'));
  let () = valid
    .then_some(())
    .ok_or("invalid pending release status")?;

  Ok(Rollback::Resume(label.to_owned()))
}

fn undo(
  PreviousRelease { target, label }: &PreviousRelease,
  processes: &mut impl UpdateProcesses,
) -> Result<(), UpdateError> {
  approval_prompt(&["--choose-undo", target, label], processes)
}

fn install_prompt(tag: &str, processes: &mut impl UpdateProcesses) -> Result<(), UpdateError> {
  approval_prompt(&["--choose", tag], processes)
}

fn approval_prompt(
  arguments: &[&str],
  processes: &mut impl UpdateProcesses,
) -> Result<(), UpdateError> {
  let Ok(dialog) = InternalProgram::UpdatePattern.path();
  let Ok(mut service) = Program::SystemdRun.command();
  service.args([
    "--user",
    "--quiet",
    "--collect",
    "--property=Type=exec",
    "--",
    dialog,
  ]);
  checked(service.args(arguments)).run(processes)
}

#[cfg(test)]
mod row_tests {
  use super::{Actions, Check, CheckResult, Rollback, View, rows, sync_channel};

  #[test]
  fn an_interrupted_install_offers_only_its_original_tag() -> Result<(), super::UpdateError> {
    let (checking, _checks) = sync_channel(1);
    let (select, _choices) = sync_channel(1);
    let rollback = super::previous("resume\nconsole-v0.1.18")?;
    assert!(matches!(&rollback, Rollback::Resume(tag) if tag == "console-v0.1.18"));
    let Ok(drawn) = rows(
      &View {
        check: Check::Ready {
          attempt: 1,
          result: CheckResult::Available("console-v0.1.39".to_owned()),
        },
        rollback,
      },
      &Actions { checking, select },
    );
    let labels: Vec<_> = drawn.iter().map(|row| row.says.as_str()).collect();
    assert_eq!(labels, ["Finish interrupted update"]);

    for invalid in ["resume\n", "resume\nconsole-v0.1.18\nextra"] {
      assert!(matches!(
        super::previous(invalid),
        Err(fault) if fault.to_string() == "invalid pending release status"
      ));
    }

    Ok(())
  }

  #[test]
  fn an_available_update_fits_before_the_rollback_row() {
    let (checking, _checks) = sync_channel(1);
    let (select, _choices) = sync_channel(1);
    let Ok(drawn) = rows(
      &View {
        check: Check::Ready {
          attempt: 1,
          result: CheckResult::Available("console-v1.2.3".to_owned()),
        },
        rollback: Rollback::Absent,
      },
      &Actions { checking, select },
    );
    let labels: Vec<_> = drawn.iter().map(|row| row.says.as_str()).collect();
    assert_eq!(
      labels,
      ["Check for updates", "Install update", "Undo last update"]
    );
  }
}
