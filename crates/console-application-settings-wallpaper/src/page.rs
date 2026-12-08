//! The Wallpaper settings tab and its subpages.

use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_panel_user_interface::before::{self, LocalObservations, ObservationServices, last};
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Page, Showing};
use console_panel_user_interface::tasks::Task;
use console_paper::{LocalWallpaper, Request, WallpaperServices};
use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::{place, rules, scene};

use console_application_settings_controls::rows::computed;
use console_application_settings_navigation::choosing::{Deeper, Destination, WallpaperView};
use console_application_settings_navigation::{Navigation, back_up, looking_at, open, went_up};

use crate::wallpaper::{
  self, ActiveWallpaper, Choice, Edit, Found, Offered, Rotation, wallpaper_rows,
};

const UP: &str = "wallpaper";

#[must_use]
fn on_the_screen<Wallpaper: WallpaperServices, Observations: ObservationServices>()
-> impl Effect<String, Never, (Wallpaper, Observations)> {
  |(wallpaper, observations): &mut (Wallpaper, Observations)| {
    let said = match console_paper::ask(&Request::Query).run(wallpaper) {
      Ok(said) => {
        let Ok(()) = before::keep(UP, said.as_bytes()).run(observations);
        said
      }
      Err(fault) => {
        console_core_logging::warn!("could not query the wallpaper: {fault}");
        return was_on_the_screen().run(observations);
      }
    };

    place::current_picture(&said)
  }
}

#[must_use]
fn was_on_the_screen<Observations: ObservationServices>()
-> impl Effect<String, Never, Observations> {
  |observations: &mut Observations| {
    let Ok(said) = last(UP).run(observations);

    place::current_picture(&said)
  }
}

fn ask_for(showing: &dyn Showing, wanted: &Wanted, going_on: &str) -> Result<(), Never> {
  match place::LocalWallpaperFiles::run(wanted.save()) {
    Ok(()) => {
      let Ok(keeping) = console_program_contract::Command::internal(
        InternalProgram::Wallpaper,
        &[console_wallpaper::keeping::NOW.spelling],
      );
      let Ok(keeps) = Task::of(keeping);

      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Settings"),
        going_on,
        None,
      ));
      showing.run(keeps);
    }
    Err(why) => {
      let Ok(()) =
        console_notifications::LocalNotifications::run(console_notifications::saying::report(
          console_notifications::Application("Settings"),
          "wallpaper-choice",
          console_notifications::saying::Content {
            summary: "Couldn't change the wallpaper",
            body: &why.to_string(),
          },
        ));
    }
  }

  Ok(())
}

fn offered(table: Option<&Set>) -> Result<Vec<Offered>, Never> {
  let written_down = |name: &str| {
    let set = table?;

    set
      .pictures
      .iter()
      .find(|picture| picture.name == name)
      .map(|picture| Offered {
        name: picture.name.clone(),
        says: picture.says.clone(),
        by: picture.by.clone(),
      })
  };
  let Ok(every) = place::LocalWallpaperFiles::run(place::every());

  Ok(
    every
      .into_iter()
      .map(|name| match written_down(&name) {
        Some(offered) => offered,
        None => {
          let Ok(offered) = Offered::of(&name);

          offered
        }
      })
      .collect(),
  )
}

#[derive(Clone, Copy)]
enum WallpaperReading {
  Live,
  Cached,
}

fn wallpaper_tab(
  looking: &Navigation,
  reading: WallpaperReading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(destination) = looking_at(looking);
  let Ok(table) = LocalFiles::run(Set::load());

  match destination {
    Destination::Wallpaper(WallpaperView::Pictures) => wallpaper_sets(looking, table.as_ref()),
    Destination::Wallpaper(WallpaperView::Picture(picture)) => {
      wallpaper_rule(looking, table.as_ref(), &picture.name)
    }
    Destination::Settings
    | Destination::Search
    | Destination::Dictation
    | Destination::Kind(_)
    | Destination::QuickWorkspace
    | Destination::QuickWorkspaceApps(_)
    | Destination::Meeting(_)
    | Destination::Languages
    | Destination::Language(_)
    | Destination::Alphabets(_)
    | Destination::Zones
    | Destination::Zone(_)
    | Destination::Clock => {
      let Ok(up) = match reading {
        WallpaperReading::Cached => LocalObservations::run(was_on_the_screen()),
        WallpaperReading::Live => {
          let Ok(wallpaper) = LocalWallpaper::new();
          let Ok(observations) = LocalObservations::new();
          on_the_screen().run(&mut (wallpaper, observations))
        }
      };

      wallpaper_at(looking, table.as_ref(), &up)
    }
  }
}

fn wallpaper_sets(
  looking: &Navigation,
  table: Option<&Set>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  use console_panel_user_interface::page::Row;

  let Ok(back) = back_up(looking);
  let Ok(back_2) = Row::back("Wallpaper", back);
  let Ok(title) = Row::naming(wallpaper::SETS, Aside(""));
  let Ok(pictures) = offered(table);
  let bundled: std::collections::HashSet<_> = table
    .into_iter()
    .flat_map(|set| &set.pictures)
    .map(|entry| entry.name.as_str())
    .collect();
  let mut rows = vec![back_2, title];

  match pictures.as_slice() {
    [] => {
      let Ok(empty) = Row::placeholder("There are no pictures on this machine");
      rows.push(empty);
    }
    [_, ..] => {}
  }

  for picture in pictures {
    let Ok(at) = fitted(rows.len());
    let Ok(custom) = place::LocalWallpaperFiles::run(rules::load(&picture.name));
    let status = match (custom, bundled.get(picture.name.as_str())) {
      (Some(rule), _) => {
        let Ok(mode) = rule.mode();

        match mode {
          rules::RuleMode::Automatic => "Custom",
          rules::RuleMode::Manual => "Off",
        }
      }
      (None, Some(_bundled)) => "Default",
      (None, None) => "Off",
    };
    let Ok(handler) = open(
      looking,
      Destination::Wallpaper(WallpaperView::Picture(Deeper {
        name: picture.name,
        at,
      })),
    );
    let Ok(row) = Row::new(&picture.says, Aside(status), handler);
    let Ok(row_2) = row.opening();
    rows.push(row_2);
  }

  Ok(rows)
}

fn wallpaper_rule(
  looking: &Navigation,
  table: Option<&Set>,
  name: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let bundled = table.and_then(|set| set.pictures.iter().find(|picture| picture.name == name));
  let label = match bundled {
    Some(picture) => picture.says.clone(),
    None => {
      let Ok(picture) = Offered::of(name);
      picture.says
    }
  };
  let default = match bundled {
    Some(picture) => {
      let Ok(rule) = rules::Rule::bundled(picture);
      rule
    }
    None => rules::Rule::default(),
  };
  let Ok(custom) = place::LocalWallpaperFiles::run(rules::load(name));
  let (rule, source) = match custom.as_ref() {
    Some(rule) => (rule, wallpaper::RuleSource::Customized),
    None => (&default, wallpaper::RuleSource::Default),
  };
  let Ok(back) = back_up(looking);

  wallpaper::rule_rows(&label, rule, source, back, |edit| {
    let name_2 = name.to_string();
    let default_2 = default.clone();
    let Ok(handler) = Handler::and_stay(move |showing| {
      let Ok(custom_2) = place::LocalWallpaperFiles::run(rules::load(&name_2));
      let mut rule_2 = match custom_2 {
        Some(rule_3) => rule_3,
        None => default_2.clone(),
      };
      let saved = match edit {
        Edit::Reset => place::LocalWallpaperFiles::run(rules::reset(&name_2)),
        Edit::Automatic => {
          let Ok(()) = rule_2.toggle_mode();
          place::LocalWallpaperFiles::run(rules::save(&name_2, &rule_2))
        }
        Edit::Condition(category, tag) => {
          let Ok(()) = rule_2.toggle(category, tag);
          place::LocalWallpaperFiles::run(rules::save(&name_2, &rule_2))
        }
      };

      match saved {
        Ok(()) => showing.refresh(),
        Err(fault) => {
          let Ok(()) = console_notifications::LocalNotifications::run(
            console_notifications::saying::report(
              console_notifications::Application("Settings"),
              "wallpaper-rules",
              console_notifications::saying::Content {
                summary: "Couldn't save the wallpaper rules",
                body: &fault.to_string(),
              },
            ),
          );
        }
      }
    });

    handler
  })
}

fn picture_label(pictures: &[Offered], name: &str) -> Result<String, Never> {
  let found = pictures
    .iter()
    .find(|picture| picture.name == name)
    .map(|one| one.says.clone());

  Ok(match found {
    Some(says) => says,
    None => {
      let Ok(offered) = Offered::of(name);

      offered.says
    }
  })
}

fn wallpaper_at(
  looking: &Navigation,
  table: Option<&Set>,
  up: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(asked) = place::LocalWallpaperFiles::run(Wanted::load());

  let up_2 = up.to_string();
  let Ok(pictures) = offered(table);
  let Ok(scenes) = place::LocalWallpaperFiles::run(scene::every());
  let Ok(scenes_2): Result<Vec<_>, Never> = scenes.iter().map(|name| Offered::of(name)).collect();
  let selection = match &asked.selection {
    Selection::Following => ActiveWallpaper::Following,
    Selection::Still => ActiveWallpaper::Still,
    Selection::Live(name) => match scenes_2.iter().find(|one| one.name == *name) {
      Some(offered) => ActiveWallpaper::Live(&offered.name),
      None => ActiveWallpaper::Still,
    },
  };
  let Ok(waiting) = place::LocalWallpaperFiles::run(place::count_dropped());
  let found = Found {
    pictures: &pictures,
    scenes: &scenes_2,
    selection,
    up: &up_2,
    dropped: waiting,
  };
  let Ok(rendering) = console_program_contract::Command::internal(
    InternalProgram::WallpaperRender,
    &[console_core_internal_programs::WALLPAPER_DROPPED.spelling],
  );
  let Ok(renders) = Task::of(rendering);
  let Ok(taking) = Handler::and_stay(move |showing| {
    let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
      console_notifications::Application("Settings"),
      &match waiting {
        1 => "Adding the picture, about a minute".to_string(),
        many => format!("Adding {many} pictures, a minute each"),
      },
      None,
    ));
    showing.run(renders.clone());
  });
  let Ok(finding) = Handler::run(&["files", "Pictures"]);
  let Ok(sets) = open(looking, Destination::Wallpaper(WallpaperView::Pictures));

  wallpaper_rows(
    &found,
    |rotation| {
      let picture = up_2.clone();
      let Ok(said) = picture_label(&pictures, &up_2);
      let (requested, going_on) = match (rotation, up_2.as_bytes()) {
        (Rotation::Follow, _) => (
          Selection::Following,
          "Wallpaper follows time and weather".to_string(),
        ),
        (Rotation::Keep, []) => (Selection::Still, "Wallpaper stays as it is".to_string()),
        (Rotation::Keep, [_, ..]) => (Selection::Still, format!("Wallpaper stays on {said}")),
      };
      let Ok(does) = Handler::and_stay(move |showing| {
        let Ok(()) = ask_for(
          showing,
          &Wanted {
            selection: requested.clone(),
            picture: picture.clone(),
          },
          &going_on,
        );

        showing.refresh();
      });

      does
    },
    |choice| {
      let (wanted, said) = match choice {
        Choice::Picture(name) => {
          let Ok(said) = picture_label(&pictures, name);
          (
            Wanted {
              selection: Selection::Still,
              picture: name.to_string(),
            },
            said,
          )
        }
        Choice::Scene(name) => {
          let Ok(said) = picture_label(&scenes_2, name);
          (
            Wanted {
              selection: Selection::Live(name.to_string()),
              picture: up_2.clone(),
            },
            said,
          )
        }
      };
      let going_on = format!("{said} is going up");
      let Ok(does) = Handler::and_stay(move |showing| {
        let Ok(()) = ask_for(showing, &wanted, &going_on);

        showing.refresh();
      });

      does
    },
    sets,
    taking,
    finding,
  )
}

pub fn page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing = looking.clone();
  let waiting = looking.clone();
  let backing = looking.clone();
  let Ok(asked) = computed(move || wallpaper_tab(&drawing, WallpaperReading::Live));
  let Ok(page) = Page::new(title, asked);

  let Ok(page_2) = page.meanwhile(move || {
    let Ok(rows) = wallpaper_tab(&waiting, WallpaperReading::Cached);

    rows
  });
  page_2.on_back(move |showing| {
    let Ok(destination) = looking_at(&backing);

    match destination {
      Destination::Wallpaper(_) => {
        let Ok(()) = went_up(&backing, showing);
        ActionOutcome::Stay
      }
      Destination::Settings
      | Destination::Search
      | Destination::Dictation
      | Destination::Kind(_)
      | Destination::QuickWorkspace
      | Destination::QuickWorkspaceApps(_)
      | Destination::Meeting(_)
      | Destination::Languages
      | Destination::Language(_)
      | Destination::Alphabets(_)
      | Destination::Zones
      | Destination::Zone(_)
      | Destination::Clock => ActionOutcome::Close,
    }
  })
}
