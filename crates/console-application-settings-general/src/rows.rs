use crate::hours::{self, Place};
use crate::machine::MachineSetting;
use crate::named::{self, Allowed};
use console_application_settings_controls::rows::{
  Chosen, answer, configuration, leading, running,
};
use console_application_settings_controls::words::Word;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_default_applications::clock::{self, Clock};
use console_default_applications::engines;
use console_panel_user_interface::page::{Aside, Handler, NOW, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;

const NOWHERE_SAID: &str = "";

pub fn search_rows(engine: &str, back: impl Chosen) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(configuration) = configuration();
  let Ok(way_back) = Row::back(&configuration, move |showing| leaving(showing));
  let Ok(naming) = Row::naming("Search Engine", Aside(""));
  let mut rows = vec![way_back, naming];

  for offered in &engines::EVERY {
    let mark = match ::core::primitive::bool::then_some(offered.key == engine, ()) {
      ::core::option::Option::Some(()) => NOW,
      ::core::option::Option::None => "",
    };
    let key = offered.key;
    let back_2 = back.clone();
    let Ok(telling) = set_engine_command(key);
    let Ok(tells) = Task::of(telling);
    let Ok(chooses) = Handler::and_stay(move |showing| {
      let Ok(()) = engines::LocalDefaults::run(engines::choose(key));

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
  Command::external(Program::Sudo, &["-n", "console-engine", engine])
}

pub fn game_row() -> Result<Row, Never> {
  let Ok(session_game) = InternalProgram::SessionGame.path();
  let Ok(game) = Handler::run(&[session_game]);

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
    let mark = match ::core::primitive::bool::then_some(*region == here, ()) {
      ::core::option::Option::Some(()) => NOW,
      ::core::option::Option::None => "",
    };
    let Ok(at_2) = console_core_number_conversion::fitted::<_, u32>(at);
    let Ok(opens) = opening(at_2.saturating_add(first), region);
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
  let leaving = back.clone();
  let Ok(mut rows) = leading(region, leaving);

  let here = match standing {
    Some(here) => here,
    None => NOWHERE_SAID,
  };

  for place in places {
    let mark = match ::core::primitive::bool::then_some(place.zone == here, ()) {
      ::core::option::Option::Some(()) => NOW,
      ::core::option::Option::None => "",
    };
    let Ok(hour) = MachineSetting::Hour.word();
    let Ok(choosing) =
      Command::external(Program::Sudo, &["-n", "console-machine", hour, &place.zone]);
    let Ok(chooses) = running(choosing, None, back.clone());
    let Ok(row) = Row::new(&place.says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn clock_rows(now: Clock, back: impl Chosen) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(the_clock) = LocalLocale::run(text(&Word::TimeFormat));
  let Ok(mut rows) = leading(&the_clock, leaving);

  for reading in clock::EVERY {
    let mark = match ::core::primitive::bool::then_some(reading == now, ()) {
      ::core::option::Option::Some(()) => NOW,
      ::core::option::Option::None => "",
    };
    let Ok(says) = reading.says();
    let leaving_2 = back.clone();
    let Ok(chooses) = Handler::and_stay(move |showing| {
      let Ok(()) = clock::LocalDefaults::run(clock::choose(reading));

      leaving_2(showing);
    });
    let Ok(row) = Row::new(says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn called_row(name: &str) -> Result<Row, Never> {
  let Ok(says) = LocalLocale::run(text(&Word::Name));
  let asking = says.clone();
  let Ok(asks) = Handler::and_stay(move |showing| {
    let Ok(respond) = answer(move |showing_2, word| {
      let Ok(allowed) = named::allowed(word);

      match allowed {
        Allowed::Yes => {
          let Ok(name_2) = MachineSetting::Name.word();
          let Ok(naming) =
            Command::external(Program::Sudo, &["-n", "console-machine", name_2, word]);
          let Ok(names) = Task::of(naming);

          showing_2.run(names);
        }
        Allowed::No => {
          let Ok(()) =
            console_notifications::LocalNotifications::run(console_notifications::notify(
              console_notifications::Application("Settings"),
              NOT_A_NAME,
              None,
            ));
        }
      }
    });
    showing.ask(&asking, respond);
  });

  Row::new(&says, Aside(name), asks)
}

const NOT_A_NAME: &str = "Use only letters, numbers and hyphens";
