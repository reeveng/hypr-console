//! Render prompts and confirmations and handle edits, acceptance and dismissal.

use super::buttons::{Button, button};
use super::editing::line_shapes;
use super::measurement::Measured;
use super::{
  Card, CardModel, FINGER, Highlight, HitRegion, Lands, NO_ROOM, OVER_ROWS, State, effects, font,
};
use crate::page::{ActionOutcome, Answer, AnswerError, Confirmation, Page, Row, ValidatedAnswer};
use crate::{fitting, marks, strip};
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Shape, Text, Weight};
use console_input_text::TextField;

pub(crate) fn asked_about(page: &Page) -> Result<i32, Never> {
  Ok(page.sought.as_ref().map_or(0, |_| fitting::ROW))
}

pub(super) fn asked_at(card: &Card) -> Result<Point<i32>, Never> {
  let Ok(edge) = fitted::<i32, i32>(strip::EDGE);
  let Ok(margin) = fitted::<i32, i32>(strip::MARGIN);
  let Ok(strip_tall) = fitted::<i32, i32>(fitting::STRIP);

  Ok(Point {
    x: card.x.within_limits_add(edge).within_limits_add(margin),
    y: card
      .y
      .within_limits_add(strip_tall)
      .within_limits_add(OVER_ROWS),
  })
}

pub(super) fn asked_wide(card: &Card) -> Result<u32, Never> {
  let Ok(edge) = fitted::<i32, i32>(strip::EDGE);
  let Ok(margin) = fitted::<i32, i32>(strip::MARGIN);

  fitted::<i32, u32>(
    card
      .width
      .within_limits_subtract(edge.within_limits_multiply(2))
      .within_limits_subtract(margin.within_limits_multiply(2)),
  )
}

pub(super) fn question_shapes(
  asking: &Prompt,
  state: &State,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(at) = asked_at(card);
  let Ok(wide) = asked_wide(card);

  let Ok(face_body) = font(TextStyle::Body);

  shapes.push(Shape::Text(Text {
    at,
    width: wide,
    said: asking.question.clone(),
    weight: Weight::Bold,
    font: face_body,
    ink: wearing.text,
  }));

  let line_at = Point {
    x: at.x,
    y: at.y.within_limits_add(fitting::ROW),
  };

  let Ok(line) = line_shapes(state, measured.typed, line_at, wide, wearing);

  shapes.extend(line);

  let Ok(offered) = asking.secret.offered();

  match offered {
    Some(says) => {
      let Ok(finger) = fitted::<i32, u32>(FINGER);
      let (drawn, reached) = button(
        Button {
          at: Point {
            x: at.x,
            y: at
              .y
              .within_limits_add(fitting::ROW.within_limits_multiply(3)),
          },
          size: Size {
            width: wide,
            height: finger,
          },
          said: says,
          measured: measured.reveal,
          lands: Lands::Reveal,
          stood: Highlight::No,
        },
        wearing,
      )?;

      shapes.extend(drawn);
      touching.push(reached);
    }
    None => {}
  }

  Ok((shapes, touching))
}

pub(super) fn sure_shapes(
  sure: &Sure,
  measured: &Measured,
  card: &Card,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let row_font = font(TextStyle::Body)?;
  let Ok(at) = asked_at(card);
  let Ok(wide) = asked_wide(card);

  shapes.push(Shape::Text(Text {
    at,
    width: wide,
    said: sure.question.clone(),
    weight: Weight::Bold,
    font: row_font.clone(),
    ink: wearing.text,
  }));

  shapes.push(Shape::Text(Text {
    at: Point {
      x: at.x,
      y: at.y.within_limits_add(fitting::ROW),
    },
    width: wide,
    said: sure.about.clone(),
    weight: Weight::Plain,
    font: row_font,
    ink: wearing.soft,
  }));

  let Ok(many_across) = fitted::<_, u32>(sure.answers.len());

  match many_across {
    0 => return Ok((shapes, touching)),
    _ => {}
  }

  let Ok(gap) = fitted::<i32, u32>(strip::GAP.within_limits_multiply(2));
  let answer_wide = wide
    .within_limits_subtract(gap.within_limits_multiply(many_across.within_limits_subtract(1)))
    .within_limits_divide(many_across);
  let Ok(answer_wide_i) = fitted::<u32, i32>(answer_wide);
  let Ok(gap_i) = fitted::<u32, i32>(gap);
  let answers_y = at
    .y
    .within_limits_add(fitting::ROW.within_limits_multiply(3));
  let Ok(finger) = fitted::<i32, u32>(FINGER);

  for (which, says) in sure.answers.iter().enumerate() {
    let Ok(step) = fitted::<_, i32>(which);
    let Ok(which_2) = fitted::<_, u32>(which);
    let Ok(slot) = index(which_2);
    let said = measured.answers.get(slot).map_or(NO_ROOM, |said| *said);
    let (drawn, reached) = button(
      Button {
        at: Point {
          x: at.x.within_limits_add(
            step.within_limits_multiply(answer_wide_i.within_limits_add(gap_i)),
          ),
          y: answers_y,
        },
        size: Size {
          width: answer_wide,
          height: finger,
        },
        said: says,
        measured: said,
        lands: Lands::Answer(which_2),
        stood: Highlight::from(which_2 == sure.at),
      },
      wearing,
    )?;

    shapes.extend(drawn);
    touching.push(reached);
  }

  Ok((shapes, touching))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Secret {
  Hidden,
  Shown,
  No,
}

impl Secret {
  pub(super) fn toggle(self) -> Result<Secret, Never> {
    Ok(match self {
      Secret::Hidden => Secret::Shown,
      Secret::Shown => Secret::Hidden,
      Secret::No => Secret::No,
    })
  }

  pub(super) fn offered(self) -> Result<Option<&'static str>, Never> {
    Ok(match self {
      Secret::Hidden => Some(marks::SHOW),
      Secret::Shown => Some(marks::HIDE),
      Secret::No => None,
    })
  }
}

pub(super) fn toggle_secret(state: &mut CardModel) -> Result<(), Never> {
  match state.asking.as_mut() {
    Some(asking) => {
      let Ok(secret) = asking.secret.toggle();

      asking.secret = secret;
    }
    None => {}
  }

  Ok(())
}

pub(crate) struct Prompt {
  pub(super) question: String,
  pub(super) typed: TextField,
  pub(super) initial: String,
  pub(super) secret: Secret,
  pub(super) then: PromptAnswer,
  pub(super) identity: u32,
}

pub(super) enum PromptAnswer {
  Plain(Answer),
  Validated(ValidatedAnswer),
}

impl Prompt {
  pub(super) fn edits(&self) -> Result<crate::window::Edits, Never> {
    use crate::window::Edits;

    match self.secret {
      Secret::Shown | Secret::Hidden => Ok(Edits::Saved),
      Secret::No => {
        let Ok(current) = self.typed.text();
        Ok(match current.cmp(&self.initial) {
          std::cmp::Ordering::Equal => Edits::Saved,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Edits::Unsaved,
        })
      }
    }
  }

  pub(super) fn hidden(question: &str, then: PromptAnswer) -> Result<Self, Never> {
    Ok(Self {
      question: question.to_string(),
      typed: TextField::default(),
      initial: String::new(),
      secret: Secret::Hidden,
      then,
      identity: 0,
    })
  }
}

pub(crate) struct Sure {
  pub(super) question: String,
  pub(super) about: String,
  pub(super) answers: Vec<String>,
  pub(super) at: u32,
  pub(super) then: Confirmed,
}

pub(super) enum Confirmed {
  Run(Confirmation),
  Discard(Box<Prompt>),
}

pub(super) fn request_close(state: &mut CardModel) -> Result<ActionOutcome, Never> {
  match &state.sure {
    Some(Sure {
      then: Confirmed::Discard(_),
      ..
    }) => return Ok(ActionOutcome::Stay),
    Some(_) | None => {}
  }

  let prompt = match state.asking.take() {
    Some(input) => input,
    None => return Ok(ActionOutcome::Close),
  };
  close_prompt(state, prompt)
}

fn close_prompt(state: &mut CardModel, prompt: Prompt) -> Result<ActionOutcome, Never> {
  use crate::window::Edits;
  let Ok(edits) = prompt.edits();

  match edits {
    Edits::Saved => Ok(ActionOutcome::Close),
    Edits::Unsaved => {
      state.preedit = None;
      state.sure = Some(Sure {
        question: "Discard unsaved changes?".to_string(),
        about: prompt.question.clone(),
        answers: vec!["Keep editing".to_string(), "Discard changes".to_string()],
        at: 0,
        then: Confirmed::Discard(Box::new(prompt)),
      });
      Ok(ActionOutcome::Stay)
    }
  }
}

pub(super) fn cancel_confirmation(state: &mut CardModel) -> Result<(), Never> {
  match state.sure.take().map(|sure| sure.then) {
    Some(Confirmed::Discard(prompt)) => state.asking = Some(*prompt),
    Some(Confirmed::Run(_)) | None => {}
  }

  Ok(())
}

pub(super) fn leaned(state: &mut CardModel, step: i32) -> Result<(), Never> {
  let sure = match state.sure.as_mut() {
    Some(sure) => sure,
    None => return Ok(()),
  };

  let Ok(last) = fitted::<_, i32>(sure.answers.len().within_limits_subtract(1));
  let Ok(at) = fitted::<u32, i32>(sure.at);
  let Ok(landed) = fitted::<i32, u32>(at.within_limits_add(step).clamp(0, last));

  sure.at = landed;

  Ok(())
}

pub(super) fn submit_answer(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let asking = match state.asking.take() {
    Some(asking) => asking,
    None => return Ok(()),
  };

  let Ok(answered) = submit_answer_answered(state, rows, &asking);

  match answered {
    Ok(()) => {}
    Err(AnswerError(question)) => {
      let _ = state.asking.get_or_insert(Prompt { question, ..asking });
    }
  }

  Ok(())
}

fn submit_answer_answered(
  state: &mut CardModel,
  rows: &[Row],
  asking: &Prompt,
) -> Result<Result<(), AnswerError>, Never> {
  let Ok(typed) = asking.typed.text();
  effects::dispatch(
    state,
    rows,
    effects::Source::Focused,
    |showing, _| match &asking.then {
      PromptAnswer::Plain(then) => {
        then(showing, typed);

        Ok(())
      }
      PromptAnswer::Validated(then) => then(showing, typed),
    },
  )
}
