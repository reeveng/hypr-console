//! Panel callbacks record effects through `Showing`. The dispatcher owns the
//! pending effects and applies them before it returns the callback's outcome.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use std::cell::Cell;

use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_input_text::TextField;

use super::{
  CardModel, Opened, Prompt, PromptAnswer, Reveal, Secret, Sure, nth, stood_on, zoomed_to,
};
use crate::page::{Answer, Confirmation, Initial, Row, Showing, Subject, ValidatedAnswer};
use crate::tasks::{self, Task};
use crate::{background_job, marks};

pub(super) enum Source<'a> {
  Page,
  Focused,
  Row(&'a Row),
}

pub(super) fn dispatch<Output>(
  state: &mut CardModel,
  rows: &[Row],
  source: Source<'_>,
  act: impl FnOnce(&dyn Showing, &CardModel) -> Output,
) -> Result<Output, Never> {
  let Ok(front) = match source {
    Source::Page => Front::new(),
    Source::Focused => {
      let Ok(row) = match state.at {
        Some(at) => nth(rows, at),
        None => Ok(None),
      };
      Front::over(state, row)
    }
    Source::Row(row) => Front::over(state, Some(row)),
  };
  let outcome = act(&front, state);
  let Ok(()) = front.apply(state, rows);

  Ok(outcome)
}

struct Front {
  at: Cell<Option<u32>>,
  tab: Cell<Option<u32>>,
  opened: Cell<Option<Opened>>,
  toggled: Cell<Toggled>,
  zoomed: Cell<Option<f64>>,
  asking: Cell<Option<Prompt>>,
  sure: Cell<Option<Sure>>,
  framed: Option<crate::zoom::Framed>,
  selecting: Cell<Option<Vec<String>>>,
  pressed: Option<console_program_contract::Command>,
  started: Cell<Vec<Task>>,
  background: Cell<Vec<background_job::Submission>>,
  interrupted: Cell<Vec<console_program_contract::Command>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toggled {
  Yes,
  No,
}

impl Toggled {
  fn apply(self, opened: Opened) -> Result<Opened, Never> {
    Ok(match (self, opened) {
      (Self::Yes, Opened::Expanded) => Opened::No,
      (Self::Yes, Opened::No) => Opened::Expanded,
      (Self::No, current) => current,
    })
  }
}

impl Front {
  fn new() -> Result<Front, Never> {
    Ok(Front {
      at: Cell::new(None),
      tab: Cell::new(None),
      opened: Cell::new(None),
      toggled: Cell::new(Toggled::No),
      zoomed: Cell::new(None),
      asking: Cell::new(None),
      sure: Cell::new(None),
      framed: None,
      selecting: Cell::new(None),
      pressed: None,
      started: Cell::new(Vec::new()),
      background: Cell::new(Vec::new()),
      interrupted: Cell::new(Vec::new()),
    })
  }

  fn over(state: &CardModel, row: Option<&Row>) -> Result<Front, Never> {
    let pressed = row
      .and_then(|row_2| row_2.while_running.as_ref())
      .map(|named| named.command.clone());
    let Ok(new) = Front::new();
    let front = Front { pressed, ..new };

    let moving = match &state.shown {
      Some(moving) => moving,
      None => return Ok(front),
    };

    let relevant = state.zoom.as_ref().reject(|(on, _)| *on != moving.of);
    let zoom = match relevant {
      Some((_, setting)) => *setting,
      None => crate::zoom::Zoom::default(),
    };

    let framed = crate::zoom::Framed {
      of: moving.of.clone(),
      zoom,
      room: moving.room,
    };

    Ok(Front {
      framed: Some(framed),
      ..front
    })
  }

  fn apply(self, state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
    let Ok(()) = self.navigate(state);
    let Ok(()) = self.presentation(state, rows);
    let Ok(()) = self.interaction(state);
    self.run_tasks(state)
  }

  fn navigate(&self, state: &mut CardModel) -> Result<(), Never> {
    match self.at.take() {
      Some(at) => {
        state.at = Some(at);
        state.reveal = Reveal::Focus;
      }
      None => {}
    }

    match self.tab.take() {
      Some(tab) => {
        let Ok(last) = fitted(state.pages.len().within_limits_subtract(1));

        let Ok(()) = stood_on(state, tab.min(last));
      }
      None => {}
    }

    Ok(())
  }

  fn presentation(&self, state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
    match self.opened.take() {
      Some(opened) => state.opened = opened,
      None => {}
    }

    match self.zoomed.take() {
      Some(factor) => {
        let Ok(()) = zoomed_to(state, rows, |was| {
          let Ok(times) = was.times(factor);

          times
        });
      }
      None => {}
    }

    let Ok(opened) = self.toggled.get().apply(state.opened);
    state.opened = opened;
    Ok(())
  }

  fn prompt(&self, state: &mut CardModel) -> Result<(), Never> {
    match self.asking.take() {
      Some(asking) => {
        state.prompt_identity = state.prompt_identity.wrapping_add(1);
        state.asking = Some(Prompt {
          identity: state.prompt_identity,
          ..asking
        });
        state.preedit = None;
      }
      None => {}
    }

    Ok(())
  }

  fn interaction(&self, state: &mut CardModel) -> Result<(), Never> {
    let Ok(()) = self.prompt(state);

    match self.sure.take() {
      Some(sure) => state.sure = Some(sure),
      None => {}
    }

    match self.selecting.take() {
      Some(keys) => state.selected = keys,
      None => {}
    }

    Ok(())
  }

  fn run_tasks(self, state: &CardModel) -> Result<(), Never> {
    for task in self.started.into_inner() {
      let Ok(()) = tasks::start_from(&state.tasks, task, self.pressed.as_ref());
    }

    for submission in self.background.into_inner() {
      let Ok(()) = crate::background_work::Pool::run(background_job::submit(submission));
    }

    for command in self.interrupted.into_inner() {
      let Ok(()) = tasks::interrupt_from(&state.tasks, &command);
    }

    Ok(())
  }
}

impl Showing for Front {
  fn refresh(&self) {}

  fn replace(&self, standing_on: u32) {
    self.at.set(Some(standing_on));
  }

  fn forget_typing(&self) {}

  fn ask(&self, question: &str, then: Answer) {
    let Ok(prompt) = Prompt::hidden(question, PromptAnswer::Plain(then));

    self.asking.replace(Some(prompt));
  }

  fn ask_with_validation(&self, question: &str, then: ValidatedAnswer) {
    let Ok(prompt) = Prompt::hidden(question, PromptAnswer::Validated(then));

    self.asking.replace(Some(prompt));
  }

  fn ask_aloud(&self, question: &str, initial: Initial<'_>, then: Answer) {
    let Ok(typed) = TextField::holding(initial.0);

    self.asking.replace(Some(Prompt {
      question: question.to_string(),
      typed,
      initial: initial.0.to_owned(),
      secret: Secret::No,
      then: PromptAnswer::Plain(then),
      identity: 0,
    }));
  }

  fn sure(&self, question: &str, about: Subject<'_>, does: &[&str], then: Confirmation) {
    let answers = std::iter::once(marks::CANCEL.to_string())
      .chain(does.iter().map(|says| (*says).to_string()))
      .collect();

    self.sure.replace(Some(Sure {
      question: question.to_string(),
      about: about.0.to_string(),
      answers,
      at: 0,
      then: super::Confirmed::Run(then),
    }));
  }

  fn run(&self, task: Task) {
    let mut started = self.started.take();
    started.push(task);
    self.started.set(started);
  }

  fn notify(
    &self,
    application: console_notifications_client::Application,
    summary: &str,
    body: Option<&str>,
  ) -> Result<(), Never> {
    console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
      application,
      summary,
      body,
    ))
  }

  fn submit_background_job(&self, submission: background_job::Submission) -> Result<(), Never> {
    let mut background = self.background.take();
    background.push(submission);
    self.background.set(background);

    Ok(())
  }

  fn leave_running(&self, arguments: Vec<String>) {
    let Ok(()) = crate::running::pressed(crate::running::left_running(&arguments));
  }

  fn interrupt(&self, command: &console_program_contract::Command) {
    let mut interrupted = self.interrupted.take();
    interrupted.push(command.clone());
    self.interrupted.set(interrupted);
  }

  fn open_out(&self) {
    self.opened.set(Some(Opened::Expanded));
  }

  fn toggle_full_screen(&self) {
    self.toggled.set(Toggled::Yes);
  }

  fn zoom_by(&self, factor: f64) {
    self.zoomed.set(Some(factor));
  }

  fn framed(&self) -> Result<Option<crate::zoom::Framed>, Never> {
    Ok(self.framed.clone())
  }

  fn select(&self, keys: Vec<String>) {
    self.selecting.replace(Some(keys));
  }

  fn turn_to(&self, tab: u32) {
    self.tab.set(Some(tab));
  }
}
