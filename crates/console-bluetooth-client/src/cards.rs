//! The pairing command writes a summary followed by the explanation.

use console_core_never::Never;
use console_program_contract::{Answer, ExitStatus, Notification};

const UNSAID: &str = "Bluetooth stopped without saying why";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
  pub summary: String,
  pub body: String,
}

pub fn written(card: &Card) -> Result<String, Never> {
  Ok(format!("{}\n{}", card.summary, card.body))
}

pub fn read(said: &str) -> Result<Option<Card>, Never> {
  let whole = said.trim();

  Ok(match whole.split_once('\n') {
    Some((summary, body)) => Some(Card {
      summary: summary.trim().to_string(),
      body: body.trim().to_string(),
    }),
    None => match whole.len() {
      0 => None,
      1.. => Some(Card {
        summary: whole.to_string(),
        body: String::new(),
      }),
    },
  })
}

pub fn told(answer: &Answer) -> Result<Option<Notification>, Never> {
  match answer.status {
    ExitStatus::Success => return Ok(None),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {}
  }

  let Ok(card) = told_card(answer);

  let body = match card.body.len() {
    0 => None,
    1.. => Some(card.body),
  };

  Ok(Some(Notification {
    summary: card.summary,
    body,
  }))
}

fn told_card(answer: &Answer) -> Result<Card, Never> {
  let Ok(read) = read(&answer.error_output);

  Ok(match read {
    Some(card) => card,
    None => Card {
      summary: UNSAID.to_string(),
      body: String::new(),
    },
  })
}
