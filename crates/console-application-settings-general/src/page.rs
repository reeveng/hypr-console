//! The General settings tab and its subpages.

use console_application_settings_controls::Reading;
use console_core_never::Never;
use console_core_schema::Schema;
use console_device_default_applications::editors::Application;

use console_panel_user_interface::page::{Aside, Handler, Page};

use console_application_settings_controls::rows::{previewed, the_clock, where_you_are};
use console_application_settings_navigation::choosing::{
  Deeper, Destination, Section, SettingsEvent, Setup, TimePage,
};
use console_application_settings_navigation::{
  Navigation, back_up, backed, looking_at, open, press, went_up,
};

use crate::rows::{
  called_row_with, clock_rows_with, engine_says, game_row_with, region_rows, search_rows_with,
  zone_rows_with,
};
use crate::{defaults, hours};

fn use_it<P: crate::General>(
  looking: &Navigation,
  kind: &'static defaults::Kind,
  application: &Application,
) -> Result<Handler, Never> {
  let id = application.id.clone();
  let looking_2 = looking.clone();

  Handler::and_stay(move |showing| {
    let Ok(()) = P::set_default(kind, &id);
    let Ok(()) = went_up(&looking_2, showing);
  })
}

fn defaults_tab<P: crate::General>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);

  match (reading, &onto) {
    (Reading::Cached, Destination::Settings | Destination::Wallpaper(_)) => {
      return setting_rows::<P>(looking, reading);
    }
    (Reading::Cached, _) => return Ok(Vec::new()),
    (Reading::Fresh, _) => {}
  }

  fresh_rows::<P>(looking, Section::from(&onto))
}

fn fresh_rows<P: crate::General>(
  looking: &Navigation,
  section: Section<'_>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  match section {
    Section::Setup(setup) => setup_rows::<P>(looking, setup),
    Section::TimePage(time) => time_rows::<P>(looking, time),
    Section::LanguagePage(_) | Section::Background(_) => {
      setting_rows::<P>(looking, Reading::Fresh)
    }
  }
}

fn time_rows<P: crate::General>(
  looking: &Navigation,
  time: TimePage<'_>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(back) = back_up(looking);

  match time {
    TimePage::Zones => {
      let Ok(zones) = P::zones();
      let Ok(regions) = hours::regions(&zones);
      let Ok(here) = P::zone(Reading::Fresh);

      region_rows(&regions, here.as_deref(), back, |at, region| {
        open(
          looking,
          Destination::Zone(Deeper {
            name: region.to_string(),
            at,
          }),
        )
      })
    }
    TimePage::Zone(deeper) => {
      let Ok(zones) = P::zones();
      let Ok(places) = hours::places(&zones, &deeper.name);
      let Ok(here) = P::zone(Reading::Fresh);

      zone_rows_with::<P>(&deeper.name, &places, here.as_deref(), back)
    }
    TimePage::Clock => {
      let Ok(now) = P::clock();

      clock_rows_with::<P>(now, back)
    }
  }
}

fn setup_rows<P: crate::General>(
  looking: &Navigation,
  setup: Setup<'_>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  match setup {
    Setup::Settings | Setup::Meeting(_) => setting_rows::<P>(looking, Reading::Fresh),
    Setup::QuickWorkspace => {
      let Ok(back) = back_up(looking);

      crate::quick_workspace::rows_with::<P>(back, |workspace| {
        open(looking, Destination::QuickWorkspaceApps(workspace))
      })
    }
    Setup::QuickWorkspaceApps(workspace) => {
      let Ok(back) = back_up(looking);
      crate::quick_workspace::app_rows_with::<P>(&workspace.name, back, |assignment| {
        let address = looking.clone();
        Handler::and_stay(move |showing| {
          let Ok(()) = press(
            &address,
            SettingsEvent::SetWorkspaceApp(assignment.clone()),
            showing,
          );
        })
      })
    }
    Setup::Search => {
      let Ok(back) = back_up(looking);

      let Ok(chosen) = P::engine();

      search_rows_with::<P>(&chosen, back)
    }

    Setup::Kind(at) => kind_rows::<P>(looking, *at),
  }
}

fn kind_rows<P: crate::General>(
  looking: &Navigation,
  at: u32,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let leaving = looking.clone();
  let chosen = looking.clone();

  let Ok(at_2) = console_core_number_conversion::index(at);

  let kind = match defaults::KINDS.get(at_2) {
    Some(kind) => kind,
    None => return Ok(Vec::new()),
  };

  let Ok(applications) = P::applications();

  defaults::choice_rows(
    kind,
    &applications,
    &|kind_3| P::opening(kind_3, &applications),
    move |showing| {
      let Ok(()) = went_up(&leaving, showing);
    },
    move |kind_2, application| use_it::<P>(&chosen, kind_2, application),
  )
}

fn where_row(
  looking: &Navigation,
  here: Option<&str>,
) -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(says) = where_you_are();

  let zone = match here {
    Some(zone) => zone.replace('_', " "),
    None => String::new(),
  };

  let Ok(opens) = open(looking, Destination::Zones);
  let Ok(row) = console_panel_user_interface::page::Row::new(&says, Aside(&zone), opens);

  row.opening()
}

fn clock_row<P: crate::General>(
  looking: &Navigation,
) -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(now) = P::clock();
  let Ok(reads) = now.says();
  let Ok(says) = the_clock();
  let Ok(opens) = open(looking, Destination::Clock);
  let Ok(row) = console_panel_user_interface::page::Row::new(&says, Aside(reads), opens);

  row.opening()
}

fn search_row<P: crate::General>(
  looking: &Navigation,
) -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(engine) = P::engine();
  let Ok(says) = engine_says(&engine);
  let Ok(opens) = open(looking, Destination::Search);
  let Ok(row) =
    console_panel_user_interface::page::Row::new("Launcher search", Aside(&says), opens);

  row.opening()
}

fn buttons_row<P: crate::General>() -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(runs) = P::buttons();
  let Ok(row) = console_panel_user_interface::page::Row::new("Buttons", Aside(""), runs);

  row.opening()
}

fn device_rows<P: crate::General>(
  looking: &Navigation,
  here: Option<&str>,
  called: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(search) = search_row::<P>(looking);
  let Ok(where_) = where_row(looking, here);
  let Ok(clock) = clock_row::<P>(looking);
  let Ok(called_2) = called_row_with::<P>(called);
  let Ok(naming) = console_panel_user_interface::page::Row::naming("On this device", Aside(""));
  let Ok(buttons) = buttons_row::<P>();
  let Ok(game) = game_row_with::<P>();
  let Ok(quick) = open(looking, Destination::QuickWorkspace);
  let Ok(quick_row) =
    console_panel_user_interface::page::Row::new(crate::quick_workspace::TITLE, Aside(""), quick);
  let Ok(quick_row_2) = quick_row.opening();

  Ok(vec![
    search,
    where_,
    clock,
    called_2,
    naming,
    buttons,
    game,
    quick_row_2,
  ])
}

fn setting_rows<P: crate::General>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(here) = P::zone(reading);
  let Ok(called) = P::hostname(reading);
  let Ok(mut rows) = device_rows::<P>(looking, here.as_deref(), &called);

  match reading {
    Reading::Cached => {
      let Ok(kinds) = defaults::meanwhile_rows(|at| open(looking, Destination::Kind(at)));
      rows.extend(kinds);
      return Ok(rows);
    }
    Reading::Fresh => {}
  }

  let Ok(preferences) = P::preferences();
  rows.extend(preferences);
  let Ok(about) = P::about();
  rows.extend(about);

  let Ok(applications) = P::applications();
  let Ok(kinds) = defaults::defaults_rows(
    &applications,
    &|kind| P::opening(kind, &applications),
    |at| open(looking, Destination::Kind(at)),
  );
  rows.extend(kinds);

  Ok(rows)
}

pub fn page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title, looking)
}

pub fn page_with<P: crate::General>(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing = looking.clone();
  let Ok(page) = previewed(title, move |reading| defaults_tab::<P>(&drawing, reading));

  let mut watching = page;
  let Ok(fields) = console_device_preferences::input::DESKTOP.describe();
  let input_keys = fields.iter().map(|field| {
    let Ok(definition) = field.describe();
    definition.key
  });
  let source_keys = crate::search_sources::Source::EVERY
    .into_iter()
    .map(|source| {
      let Ok((key, _)) = source.preference();
      key
    });

  for key in [
    console_device_default_applications::clock::CLOCK.key,
    console_device_default_applications::engines::SEARCH.key,
    console_device_preferences::haptics::ROUTER.key,
    console_device_preferences::haptics::GAME.key,
  ]
  .into_iter()
  .chain(input_keys)
  .chain(source_keys)
  {
    let Ok(updated) = watching.with_subscription(
      console_program_contract::EventGroup::Default(key.to_owned()),
      console_device_events_client::again::always,
    );
    watching = updated;
  }

  backed(watching, looking)
}
