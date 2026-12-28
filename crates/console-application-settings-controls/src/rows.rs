use crate::Reading;
use crate::words::Word;
use console_core_controls::Switch;
use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_panel_user_interface::page::{Answer, Aside, Choices, Handler, Level, Row, Showing};
use console_panel_user_interface::page::{Page, Rows};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;
use std::sync::Arc;

pub const ON: &str = "On";

pub const OFF: &str = "Off";

pub fn unavailable(
  service: &str,
  previous: impl IntoIterator<Item = String>,
) -> Result<Vec<Row>, Never> {
  let Ok(retry) = Handler::and_stay(|showing| showing.refresh());
  let Ok(status) = Row::new(&format!("{service} unavailable"), Aside("Retry"), retry);
  let mut rows = vec![status];

  for label in previous {
    let Ok(row) = Row::text(&label, Aside("Last seen"));
    rows.push(row);
  }

  Ok(rows)
}

pub fn switch(says: &str, state: Aside<'_>, command: Command) -> Result<Row, Never> {
  let Ok(task) = Task::of(command);

  task_row(says, state, task)
}

fn task_row(says: &str, state: Aside<'_>, task: Task) -> Result<Row, Never> {
  let Ok(runs) = Handler::and_stay(move |showing| showing.run(task.clone()));

  Row::new(says, state, runs)
}

pub fn turned_by(says: &str, now: Switch, command: Command) -> Result<Row, Never> {
  let Ok(row) = switch(says, Aside(""), command);

  row.switched(now)
}

pub fn turned(says: &str, now: Switch, turning: Handler) -> Result<Row, Never> {
  let Ok(row) = Row::new(says, Aside(""), turning);

  row.switched(now)
}

pub fn choices(
  said: Vec<String>,
  chosen: u32,
  choose: impl Fn(&dyn Showing, u32) + Send + Sync + 'static,
) -> Result<Choices, Never> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the panel's choice control clones rows between drawing and input handling"
    )
  )]
  let shared = Arc::new(choose);

  Ok(Choices {
    said,
    chosen,
    choose: shared,
  })
}

pub fn adjustment(adjust: impl Fn(i32) + Send + Sync + 'static) -> Result<Level, Never> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the panel's slider control clones rows between drawing and input handling"
    )
  )]
  let level = Arc::new(adjust);

  Ok(level)
}

pub fn answer(
  respond: impl Fn(&dyn Showing, &str) + Send + Sync + 'static,
) -> Result<Answer, Never> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the panel keeps and clones its text response while handling the active prompt"
    )
  )]
  let response = Arc::new(respond);

  Ok(response)
}

pub struct Offered {
  pub said: String,
  pub runs: Command,
}

pub fn picking_among(
  says: &str,
  offered: Vec<Offered>,
  chosen: u32,
  task: impl Fn(Command) -> Result<Task, Never>,
) -> Result<Row, Never> {
  let (said, tasks): (Vec<String>, Vec<Task>) = offered
    .into_iter()
    .map(|offer| {
      let Ok(task_2) = task(offer.runs);

      (offer.said, task_2)
    })
    .unzip();

  let Ok(control) = choices(said, chosen, move |showing, which| {
    let Ok(at) = console_core_number_conversion::index(which);

    match tasks.get(at) {
      Some(task_3) => showing.run(task_3.clone()),
      None => {}
    }
  });

  Row::picking(says, control)
}

pub fn one_of<T: Copy + PartialEq>(
  named: &str,
  choices: (&[T], Option<T>),
  offer: impl Fn(T) -> Result<Offered, Never>,
) -> Result<Vec<Row>, Never> {
  one_of_with(named, choices, offer, Task::of)
}

pub fn one_of_with<T: Copy + PartialEq>(
  named: &str,
  (every, now): (&[T], Option<T>),
  offer: impl Fn(T) -> Result<Offered, Never>,
  task: impl Fn(Command) -> Result<Task, Never>,
) -> Result<Vec<Row>, Never> {
  let offered: Vec<Offered> = every
    .iter()
    .map(|it| {
      let Ok(offered) = offer(*it);

      offered
    })
    .collect();

  match now.and_then(|now_2| every.iter().position(|it| *it == now_2)) {
    Some(at) => {
      let Ok(at_2) = console_core_number_conversion::fitted::<_, u32>(at);
      let Ok(row) = picking_among(named, offered, at_2, task);

      Ok(vec![row])
    }
    None => {
      let Ok(naming) = Row::naming(named, Aside(""));
      let mut rows = vec![naming];

      rows.extend(offered.into_iter().map(|offer_2| {
        let Ok(task_2) = task(offer_2.runs);
        let Ok(row) = task_row(&offer_2.said, Aside(""), task_2);

        row
      }));

      Ok(rows)
    }
  }
}

pub fn tabs() -> Result<[String; 13], Never> {
  Ok(
    console_panel_user_interface::settings::SettingsTab::EVERY.map(|tab| {
      let Ok(title) = tab.title();

      title
    }),
  )
}

pub fn the_language() -> Result<String, Never> {
  LocalLocale::run(text(&Word::Language))
}

pub fn where_you_are() -> Result<String, Never> {
  LocalLocale::run(text(&Word::TimeZone))
}

pub fn the_clock() -> Result<String, Never> {
  LocalLocale::run(text(&Word::TimeFormat))
}

pub fn configuration() -> Result<String, Never> {
  LocalLocale::run(text(&Word::General))
}

pub fn leading(says: &str, back: impl Chosen) -> Result<Vec<Row>, Never> {
  let Ok(tab) = the_language();
  let Ok(way_back) = Row::back(&tab, move |showing| back(showing));
  let Ok(naming) = Row::naming(says, Aside(""));

  Ok(vec![way_back, naming])
}

pub fn running(
  command: Command,
  note: Option<String>,
  back: impl Chosen,
) -> Result<Handler, Never> {
  let Ok(task) = Task::of(command);

  Handler::and_stay(move |showing| {
    match &note {
      Some(said) => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::notify(
            console_notifications_client::Application("Settings"),
            said,
            None,
          ),
        );
      }
      None => {}
    }

    showing.run(task.clone());

    back(showing);
  })
}

pub trait Chosen: Fn(&dyn Showing) + Clone + Send + Sync + 'static {}

impl<F> Chosen for F where F: Fn(&dyn Showing) + Clone + Send + Sync + 'static {}

pub fn computed(
  of: impl Fn() -> Result<Vec<Row>, Never> + Send + Sync + 'static,
) -> Result<Rows, Never> {
  Rows::computed(move || {
    let Ok(rows) = of();

    rows
  })
}

pub fn previewed(
  title: &str,
  read: impl Fn(Reading) -> Result<Vec<Row>, Never> + Clone + Send + Sync + 'static,
) -> Result<Page, Never> {
  let cached = read.clone();
  let Ok(rows) = computed(move || read(Reading::Fresh));

  with_preview(title, rows, move || cached(Reading::Cached))
}

pub fn with_preview(
  title: &str,
  rows: Rows,
  preview: impl Fn() -> Result<Vec<Row>, Never> + Send + Sync + 'static,
) -> Result<Page, Never> {
  let Ok(page) = Page::new(title, rows);
  page.meanwhile(move || {
    let Ok(shown) = preview();

    shown
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn opening_a_preview_defers_the_live_read_until_the_worker_runs() -> Result<(), &'static str> {
    let (send, reads) = std::sync::mpsc::sync_channel(2);
    let Ok(page) = previewed("Devices", move |reading| {
      let _sent = send.try_send(reading);
      Ok(Vec::new())
    });
    let preview = page.meanwhile.ok_or("missing preview")?;
    let _cached = preview();
    assert_eq!(reads.try_iter().collect::<Vec<_>>(), [Reading::Cached]);
    assert!(matches!(page.rows, Rows::Computed(_)));
    let Ok(_rows) = page.rows.read();
    assert_eq!(reads.try_iter().collect::<Vec<_>>(), [Reading::Fresh]);
    Ok(())
  }
}

#[cfg(feature = "testing")]
pub mod testing {
  use super::Row;
  use console_core_number_conversion::index;

  type Failure = Box<dyn std::error::Error>;

  pub fn offered<'a>(
    rows: &'a [Row],
    said: &str,
  ) -> Result<(Vec<&'a str>, Option<&'a str>), Failure> {
    let found = row(rows, said)?;
    let choices = found
      .choices
      .as_ref()
      .ok_or(format!("{said:?} carries no choices"))?;
    let Ok(at) = index(choices.chosen);
    let every: Vec<&str> = choices.said.iter().map(String::as_str).collect();
    let chosen = every.get(at).copied();

    Ok((every, chosen))
  }

  pub fn row<'a>(rows: &'a [Row], said: &str) -> Result<&'a Row, Failure> {
    let found = rows
      .iter()
      .find(|row| row.says == said)
      .ok_or(format!("no row says {said:?}"))?;

    Ok(found)
  }

  pub fn at(rows: &[Row], place: u32) -> Result<&Row, Failure> {
    let Ok(place_at) = index(place);
    let found = rows
      .get(place_at)
      .ok_or(format!("no row {place} among {}", rows.len()))?;

    Ok(found)
  }
}
