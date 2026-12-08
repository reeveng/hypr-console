//! The General settings tab and its subpages.

use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_default_applications::editors::{self, Application};
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Aside, Handler, Page};

use console_application_settings_controls::rows::{computed, the_clock, where_you_are};
use console_application_settings_navigation::choosing::{
  Deeper, Destination, SettingsEvent, Under, under,
};
use console_application_settings_navigation::{
  Navigation, back_up, backed, looking_at, open, press, went_up,
};

use crate::rows::{
  called_row, clock_rows, engine_says, game_row, region_rows, search_rows, zone_rows,
};
use crate::{defaults, hours, named};

fn opening(kind: &defaults::Kind, applications: &[Application]) -> Result<String, Never> {
  match kind.editor {
    Some(editor) => {
      let Ok(app) = editors::LocalDefaults::run(editor.preferred(kind.mime, applications));

      Ok(match app.map(|app_2| app_2.id.clone()) {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => ::std::string::String::new(),
      })
    }
    None => Ok(
      match console_default_applications::opening::LocalPrograms::run(
        console_default_applications::opening::default_for(kind.mime),
      ) {
        Ok(application) => application,
        Err(_default_unavailable) => String::new(),
      },
    ),
  }
}

fn use_it(
  looking: &Navigation,
  kind: &defaults::Kind,
  application: &Application,
) -> Result<Handler, Never> {
  let Ok(every) = kind.every();

  let every_2: Vec<String> = every.map(str::to_string).collect();
  let mime_parts = kind.mime.split_once('/');
  let editor = kind.editor;
  let id = application.id.clone();
  let looking_2 = looking.clone();

  Handler::and_stay(move |showing| {
    match editor {
      Some(editor_2) => {
        let Ok(()) = editors::LocalDefaults::run(editor_2.choose(&id));
      }
      None => {
        for mime in &every_2 {
          use console_default_applications::opening::{Association, LocalPrograms, set_default};

          match LocalPrograms::run(set_default(Association { mime, desktop: &id })) {
            Ok(()) => {}
            Err(fault) => {
              console_core_logging::warn!("could not associate {mime} with {id}: {fault}")
            }
          }
        }

        match mime_parts {
          Some(("x-scheme-handler", _)) => {
            match console_default_applications::browsers::LocalPrograms::run(
              console_default_applications::browsers::set_default(&id),
            ) {
              Ok(()) => {}
              Err(fault) => {
                console_core_logging::warn!("could not select {id} as default browser: {fault}")
              }
            }
          }
          Some((_, _)) | None => {}
        }
      }
    }

    let Ok(()) = went_up(&looking_2, showing);
  })
}

fn defaults_tab(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);
  let Ok(under) = under(&onto);

  match under {
    Under::Configuration => {}
    Under::Language | Under::Wallpaper => return setting_rows(looking),
  }

  match onto {
    Destination::Settings => setting_rows(looking),
    Destination::QuickWorkspace => {
      let Ok(back) = back_up(looking);

      crate::quick_workspace::rows(back, |workspace| {
        open(looking, Destination::QuickWorkspaceApps(workspace))
      })
    }
    Destination::QuickWorkspaceApps(workspace) => {
      let Ok(back) = back_up(looking);
      crate::quick_workspace::app_rows(&workspace.name, back, |assignment| {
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
    Destination::Search => {
      let Ok(back) = back_up(looking);

      let Ok(chosen) = console_default_applications::engines::LocalDefaults::run(
        console_default_applications::engines::current(),
      );

      search_rows(&chosen, back)
    }
    Destination::Zones => {
      let Ok(back) = back_up(looking);
      let Ok(zones) = zones();
      let Ok(regions) = hours::regions(&zones);
      let Ok(here) = here();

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
    Destination::Zone(deeper) => {
      let Ok(back) = back_up(looking);
      let Ok(zones) = zones();
      let Ok(places) = hours::places(&zones, &deeper.name);
      let Ok(here) = here();

      zone_rows(&deeper.name, &places, here.as_deref(), back)
    }
    Destination::Clock => {
      let Ok(back) = back_up(looking);
      let Ok(now) = console_default_applications::clock::LocalDefaults::run(
        console_default_applications::clock::clock(),
      );

      clock_rows(now, back)
    }
    Destination::Meeting(_)
    | Destination::Dictation
    | Destination::Languages
    | Destination::Language(_)
    | Destination::Wallpaper(_)
    | Destination::Alphabets(_) => setting_rows(looking),

    Destination::Kind(at) => {
      let leaving = looking.clone();
      let chosen = looking.clone();

      let Ok(at_2) = console_core_number_conversion::index(at);

      let kind = match defaults::KINDS.get(at_2) {
        Some(kind) => kind,
        None => return Ok(Vec::new()),
      };

      let Ok(applications) =
        console_default_applications::LocalDesktopPreferences::run(editors::installed());

      defaults::choice_rows(
        kind,
        &applications,
        &|kind_3| opening(kind_3, &applications),
        move |showing| {
          let Ok(()) = went_up(&leaving, showing);
        },
        move |kind_2, application| use_it(&chosen, kind_2, application),
      )
    }
  }
}

fn defaults_meanwhile(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);

  match onto {
    Destination::Settings | Destination::Wallpaper(_) => {
      let Ok(zone) = LocalObservations::run(last(TIMEZONE));
      let Ok(here) = hours::parse_zone(&zone);
      let Ok(name) = LocalObservations::run(last(HOSTNAME));
      let Ok(called) = named::read(&name);
      let Ok(mut rows) = device_rows(looking, here.as_deref(), &called);
      let Ok(kinds) = defaults::meanwhile_rows(|at| open(looking, Destination::Kind(at)));

      rows.extend(kinds);

      Ok(rows)
    }
    Destination::Search
    | Destination::Dictation
    | Destination::Kind(_)
    | Destination::Meeting(_)
    | Destination::Languages
    | Destination::Language(_)
    | Destination::Alphabets(_)
    | Destination::Zones
    | Destination::Zone(_)
    | Destination::Clock
    | Destination::QuickWorkspace
    | Destination::QuickWorkspaceApps(_) => Ok(Vec::new()),
  }
}

const ZONES: &str = "zones";
const TIMEZONE: &str = "timezone";
const HOSTNAME: &str = "hostname";

fn zones() -> Result<Vec<String>, Never> {
  let Ok(said) = LocalObservations::run(run_and_note(
    ZONES,
    Program::Timedatectl,
    &["list-timezones"],
  ));

  hours::zones(&said)
}

fn here() -> Result<Option<String>, Never> {
  let Ok(said) = LocalObservations::run(run_and_note(
    TIMEZONE,
    Program::Timedatectl,
    &["show", "--property=Timezone", "--value"],
  ));

  hours::parse_zone(&said)
}

fn called() -> Result<String, Never> {
  let Ok(said) =
    LocalObservations::run(run_and_note(HOSTNAME, Program::Hostnamectl, &["--static"]));

  named::read(&said)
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

fn clock_row(looking: &Navigation) -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(now) = console_default_applications::clock::LocalDefaults::run(
    console_default_applications::clock::clock(),
  );
  let Ok(reads) = now.says();
  let Ok(says) = the_clock();
  let Ok(opens) = open(looking, Destination::Clock);
  let Ok(row) = console_panel_user_interface::page::Row::new(&says, Aside(reads), opens);

  row.opening()
}

fn search_row(looking: &Navigation) -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(engine) = console_default_applications::engines::LocalDefaults::run(
    console_default_applications::engines::current(),
  );
  let Ok(says) = engine_says(&engine);
  let Ok(opens) = open(looking, Destination::Search);
  let Ok(row) =
    console_panel_user_interface::page::Row::new("Search Engine", Aside(&says), opens);

  row.opening()
}

fn buttons_row() -> Result<console_panel_user_interface::page::Row, Never> {
  let Ok(mapping) = InternalProgram::MappingPanel.path();
  let Ok(runs) = Handler::run(&[mapping]);
  let Ok(row) = console_panel_user_interface::page::Row::new("Buttons", Aside(""), runs);

  row.opening()
}

fn device_rows(
  looking: &Navigation,
  here: Option<&str>,
  called: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(search) = search_row(looking);
  let Ok(where_) = where_row(looking, here);
  let Ok(clock) = clock_row(looking);
  let Ok(called_2) = called_row(called);
  let Ok(naming) = console_panel_user_interface::page::Row::naming("On this device", Aside(""));
  let Ok(buttons) = buttons_row();
  let Ok(game) = game_row();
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

fn setting_rows(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(here) = here();
  let Ok(called) = called();
  let Ok(mut rows) = device_rows(looking, here.as_deref(), &called);
  let Ok(placement) = crate::window_placement::row().run(&mut (LocalPlaces, LocalFiles));
  rows.extend(placement);
  let Ok(pointer) = crate::pointer::rows();
  rows.extend(pointer);
  let Ok(about) = crate::about::rows();
  rows.extend(about);

  let Ok(applications) =
    console_default_applications::LocalDesktopPreferences::run(editors::installed());
  let Ok(kinds) =
    defaults::defaults_rows(&applications, &|kind| opening(kind, &applications), |at| {
      open(looking, Destination::Kind(at))
    });
  rows.extend(kinds);

  Ok(rows)
}

pub fn page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing = looking.clone();
  let waiting = looking.clone();

  let Ok(asked) = computed(move || defaults_tab(&drawing));
  let Ok(page) = Page::new(title, asked);
  let Ok(page_2) = page.meanwhile(move || {
    let Ok(rows) = defaults_meanwhile(&waiting);

    rows
  });

  backed(page_2, looking)
}
