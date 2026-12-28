use crate::hours::{self, Place};
use console_core_arithmetic::WithinLimitsAdd;

use crate::named::{self, Allowed};
use console_application_settings_controls::rows::{
  Chosen, answer, configuration, leading, running,
};
use console_application_settings_controls::words::Word;

use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_default_applications::clock::{self, Clock};
use console_default_applications::engines;
use console_panel_user_interface::page::{Aside, Handler, NOW, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;

const NOWHERE_SAID: &str = "";

enum Selection {
  Current,
  Other,
}

impl From<bool> for Selection {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Other,
    }
  }
}

impl Selection {
  fn mark(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Current => NOW,
      Self::Other => "",
    })
  }
}

pub fn search_rows(engine: &str, back: impl Chosen) -> Result<Vec<Row>, Never> {
  search_rows_with::<console_application_settings_controls::Linux>(engine, back)
}

pub fn search_rows_with<P: crate::General>(
  engine: &str,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(configuration) = configuration();
  let Ok(way_back) = Row::back(&configuration, move |showing| leaving(showing));
  let Ok(naming) = Row::naming("Web search engine", Aside(""));
  let Ok(sources) = P::search_sources();
  let mut rows = vec![way_back];
  rows.extend(sources);
  rows.push(naming);

  for offered in &engines::EVERY {
    let Ok(mark) = Selection::from(offered.key == engine).mark();
    let key = offered.key;
    let back_2 = back.clone();
    let Ok(telling) = P::engine_command(key);
    let Ok(tells) = Task::of(telling);
    let Ok(chooses) = Handler::and_stay(move |showing| {
      let Ok(()) = P::set_engine(key);

      showing.run(tells.clone());
      back_2(showing);
    });
    let Ok(row) = Row::new(offered.says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn engine_says(engine: &str) -> Result<String, Never> {
  let known = engines::one(engine)?;

  Ok(match known.map(|found| found.says.to_string()) {
    Some(says) => says,
    None => String::new(),
  })
}

pub fn set_engine_command(engine: &str) -> Result<Command, Never> {
  <console_application_settings_controls::Linux as crate::General>::engine_command(engine)
}

pub fn game_row() -> Result<Row, Never> {
  game_row_with::<console_application_settings_controls::Linux>()
}

pub fn game_row_with<P: crate::General>() -> Result<Row, Never> {
  let Ok(game) = P::game();
  Row::new("Game Mode", Aside(""), game)
}

pub fn region_rows(
  regions: &[String],
  standing: Option<&str>,
  back: impl Chosen,
  opening: impl Fn(u32, &str) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(where_) = LocalLocale::run(text(&Word::TimeZone));
  let Ok(mut rows) = leading(&where_, back);

  let Ok(first) = console_core_number_conversion::fitted::<_, u32>(rows.len());
  let told = match standing {
    Some(told) => told,
    None => NOWHERE_SAID,
  };

  let Ok(here) = hours::part_of(told);

  for (at, region) in regions.iter().enumerate() {
    let Ok(mark) = Selection::from(*region == here).mark();
    let Ok(at_2) = console_core_number_conversion::fitted::<_, u32>(at);
    let Ok(opens) = opening(at_2.within_limits_add(first), region);
    let Ok(row) = Row::new(region, Aside(mark), opens);
    let Ok(row_2) = row.opening();

    rows.push(row_2);
  }

  Ok(rows)
}

pub fn zone_rows(
  region: &str,
  places: &[Place],
  standing: Option<&str>,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  zone_rows_with::<console_application_settings_controls::Linux>(region, places, standing, back)
}

pub fn zone_rows_with<P: crate::General>(
  region: &str,
  places: &[Place],
  standing: Option<&str>,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(mut rows) = leading(region, leaving);

  let here = match standing {
    Some(here) => here,
    None => NOWHERE_SAID,
  };

  for place in places {
    let Ok(mark) = Selection::from(place.zone == here).mark();
    let Ok(choosing) = P::set_zone(&place.zone);
    let Ok(chooses) = running(choosing, None, back.clone());
    let Ok(row) = Row::new(&place.says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn clock_rows(now: Clock, back: impl Chosen) -> Result<Vec<Row>, Never> {
  clock_rows_with::<console_application_settings_controls::Linux>(now, back)
}

pub fn clock_rows_with<P: crate::General>(
  now: Clock,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(the_clock) = LocalLocale::run(text(&Word::TimeFormat));
  let Ok(mut rows) = leading(&the_clock, leaving);

  for reading in clock::EVERY {
    let Ok(mark) = Selection::from(reading == now).mark();
    let Ok(says) = reading.says();
    let leaving_2 = back.clone();
    let Ok(chooses) = Handler::and_stay(move |showing| {
      let Ok(()) = P::set_clock(reading);

      leaving_2(showing);
    });
    let Ok(row) = Row::new(says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn called_row(name: &str) -> Result<Row, Never> {
  called_row_with::<console_application_settings_controls::Linux>(name)
}

pub fn called_row_with<P: crate::General>(name: &str) -> Result<Row, Never> {
  let Ok(says) = LocalLocale::run(text(&Word::Name));
  let asking = says.clone();
  let Ok(asks) = Handler::and_stay(move |showing| {
    let Ok(respond) = answer(move |showing_2, word| {
      let Ok(allowed) = named::allowed(word);

      match allowed {
        Allowed::Yes => {
          let Ok(naming) = P::rename(word);
          let Ok(names) = Task::of(naming);

          showing_2.run(names);
        }
        Allowed::No => {
          let Ok(()) = console_notifications_client::LocalNotifications::run(
            console_notifications_client::notify(
              console_notifications_client::Application("Settings"),
              NOT_A_NAME,
              None,
            ),
          );
        }
      }
    });
    showing.ask(&asking, respond);
  });

  Row::new(&says, Aside(name), asks)
}

const NOT_A_NAME: &str = "Use only letters, numbers and hyphens";
