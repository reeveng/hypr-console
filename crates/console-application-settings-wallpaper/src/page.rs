//! The Wallpaper settings tab and its subpages.

use console_application_settings_controls::Reading;
use console_core_never::Never;
use console_core_number_conversion::fitted;

use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Page};

use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::rules;

use console_application_settings_controls::rows::previewed;
use console_application_settings_navigation::choosing::{
  Deeper, Destination, Under, WallpaperView, under,
};
use console_application_settings_navigation::{Navigation, back_up, looking_at, open, went_up};

use crate::wallpaper::{
  self, ActiveWallpaper, Choice, Edit, Found, Offered, Rotation, wallpaper_rows,
};

fn offered<P: crate::Wallpaper>(table: Option<&Set>) -> Result<Vec<Offered>, Never> {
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
  let Ok(every) = P::pictures();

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

fn wallpaper_tab<P: crate::Wallpaper>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(destination) = looking_at(looking);
  let Ok(table) = P::collection();

  match destination {
    Destination::Wallpaper(WallpaperView::Pictures) => {
      wallpaper_sets::<P>(looking, table.as_ref())
    }
    Destination::Wallpaper(WallpaperView::Picture(picture)) => {
      wallpaper_rule::<P>(looking, table.as_ref(), &picture.name)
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
      let Ok(up) = P::current(reading);

      wallpaper_at::<P>(looking, table.as_ref(), &up)
    }
  }
}

fn wallpaper_sets<P: crate::Wallpaper>(
  looking: &Navigation,
  table: Option<&Set>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  use console_panel_user_interface::page::Row;

  let Ok(back) = back_up(looking);
  let Ok(back_2) = Row::back("Wallpaper", back);
  let Ok(title) = Row::naming(wallpaper::SETS, Aside(""));
  let Ok(pictures) = offered::<P>(table);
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
    let Ok(custom) = P::rule(&picture.name);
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

fn wallpaper_rule<P: crate::Wallpaper>(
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
  let Ok(custom) = P::rule(name);
  let (rule, source) = match custom.as_ref() {
    Some(rule) => (rule, wallpaper::RuleSource::Customized),
    None => (&default, wallpaper::RuleSource::Default),
  };
  let Ok(back) = back_up(looking);

  wallpaper::rule_rows(&label, rule, source, back, |edit| {
    let name_2 = name.to_string();
    let default_2 = default.clone();
    let Ok(handler) = Handler::and_stay(move |showing| {
      let Ok(custom_2) = P::rule(&name_2);
      let mut rule_2 = match custom_2 {
        Some(rule_3) => rule_3,
        None => default_2.clone(),
      };
      let saved = match edit {
        Edit::Reset => P::reset_rule(&name_2),
        Edit::Automatic => {
          let Ok(()) = rule_2.toggle_mode();
          P::save_rule(&name_2, &rule_2)
        }
        Edit::Condition(category, tag) => {
          let Ok(()) = rule_2.toggle(category, tag);
          P::save_rule(&name_2, &rule_2)
        }
      };

      match saved {
        Ok(()) => showing.refresh(),
        Err(fault) => {
          let Ok(()) = console_notifications_client::LocalNotifications::run(
            console_notifications_client::saying::report(
              console_notifications_client::Application("Settings"),
              "wallpaper-rules",
              console_notifications_client::saying::Content {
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

fn wallpaper_at<P: crate::Wallpaper>(
  looking: &Navigation,
  table: Option<&Set>,
  up: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(asked) = P::choice();

  let up_2 = up.to_string();
  let Ok(pictures) = offered::<P>(table);
  let Ok(scenes) = P::scenes();
  let Ok(scenes_2): Result<Vec<_>, Never> = scenes.iter().map(|name| Offered::of(name)).collect();
  let selection = match &asked.selection {
    Selection::Following => ActiveWallpaper::Following,
    Selection::Still => ActiveWallpaper::Still,
    Selection::Live(name) => scenes_2
      .iter()
      .find(|one| one.name == *name)
      .map_or(ActiveWallpaper::Still, |offered| {
        ActiveWallpaper::Live(&offered.name)
      }),
  };
  let Ok(waiting) = P::dropped();
  let found = Found {
    pictures: &pictures,
    scenes: &scenes_2,
    selection,
    up: &up_2,
    dropped: waiting,
  };
  let jobs = match waiting {
    0 => Vec::new(),
    _ => match P::jobs() {
      Ok(items) => items,
      Err(fault) => {
        console_core_logging::warn!("listing wallpapers: {fault}");
        Vec::new()
      }
    },
  };
  let Ok(taking) = Handler::and_stay(move |showing| {
    let Ok(()) = console_notifications_client::LocalNotifications::run(
      console_notifications_client::notify(
        console_notifications_client::Application("Settings"),
        &match waiting {
          1 => "Adding the picture, about a minute".to_string(),
          many => format!("Adding {many} pictures, a minute each"),
        },
        None,
      ),
    );
    let Ok(()) = console_panel_user_interface::background_job::batch(
      showing,
      console_notifications_client::Application("Settings"),
      jobs.clone(),
    );
  });
  let Ok(finding) = P::browse();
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
        (Rotation::Retain, []) => (Selection::Still, "Wallpaper stays as it is".to_string()),
        (Rotation::Retain, [_, ..]) => (Selection::Still, format!("Wallpaper stays on {said}")),
      };
      let Ok(does) = Handler::and_stay(move |showing| {
        let Ok(()) = P::choose(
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
        let Ok(()) = P::choose(showing, &wanted, &going_on);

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
  page_with::<console_application_settings_controls::Linux>(title, looking)
}

pub fn page_with<P: crate::Wallpaper>(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing = looking.clone();
  let backing = looking.clone();
  let Ok(page) = previewed(title, move |reading| wallpaper_tab::<P>(&drawing, reading));

  page.on_back(move |showing| {
    let Ok(destination) = looking_at(&backing);

    let Ok(section) = under(&destination);

    match section {
      Under::Wallpaper => {
        let Ok(()) = went_up(&backing, showing);
        ActionOutcome::Stay
      }
      Under::Configuration | Under::Language => ActionOutcome::Close,
    }
  })
}
