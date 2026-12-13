//! The menu: the surface every application on this machine is opened from.
//!
//! Applications come out in the order you actually use them: the ones you open
//! most, most often, and everything else alphabetically after them.
//!
//! It is drawn as a panel, like the settings, the guide and the files. It was
//! wofi for a long time, and wofi cost four separate things: it listed itself
//! under its own name, so the bar could not say whether the menu was up; it
//! could not be told to shrink when the on-screen keyboard took the bottom of
//! the screen; it wanted one press to highlight a row and another to take it;
//! and the icon that opened it could not close it. None of the four is a fault
//! in wofi. They are one fact: the menu was the only surface on this machine
//! that was not ours.
//!
//! What is typed is a name to the machine and a question to the browser, and
//! it does not stop being the second because it was the first. The last row of
//! the list offers to ask it, under everything the machine answered with.
//!
//! ## And it is where the home screen is filled from
//!
//! The home screen is the handful of applications someone put where they want
//! them, and this is every application there is, in the order they are used,
//! found by typing. They are the same list read two ways, which is why they
//! read it out of the same place -- and it is why what goes on the home screen
//! is decided here rather than on a card of its own. That card existed, it was
//! this list with a word beside some of the rows, and the word is all that is
//! left of it: Y puts the row you are standing on on the home screen, or takes
//! it off, and the row says which it is.
//!
//! A is untouched by that. A row does one thing on A -- open the application --
//! because one thing is what a thumb should have to know, and everything else
//! it could be done to is behind Y. That is what Y is on the files, on the
//! music, on the downloads and on the home screen itself.
//!
//! ## Except when the home screen asked
//!
//! `--place` is the home screen opening this on one of its empty squares, and
//! then the whole card is that one question: A puts what it is standing on
//! there, on the square that asked, and there is no Y and no browser. Subject
//! square it was travels as `console_home_screen::Spot::serialize` and comes back through
//! `Spot::read`, so only the home screen's own model says how a square is
//! spelled.
//!
//! It lives above `console_applications` rather than in it because of that reading:
//! the menu crate is what applications this machine has, the home screen is
//! built on top of it, and a surface that has to know about both belongs over
//! the two of them.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, TryLockError};

use console_actor::{Actor, SendError};
use console_applications::found::{DiscoveryServices, LocalDiscovery};
use console_applications::{counts, entry, found, narrow};
use console_compositor::socket::Connection;
use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Takes, read,
};
use console_core_atomic_writes::{Effect, LocalFiles, Reader, Stored};
use console_core_internal_programs::LAUNCHER_KEEP;
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};
use console_default_applications::engines;
use console_events::again;
use console_home_screen::shape::Shape;
use console_home_screen::{Holding, HomeScreen, Spot, Unkept};
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, LoadedRows, Page, Picture, Row, Rows,
};
use console_panel_user_interface::picker::Again;
use console_program_contract::EventGroup;

pub const WHO: &str = "launcher";

const DOOR: &str = "menu";

pub const PLACE: Flag = Flag {
  spelling: "--place",
  takes: Takes::Value("SQUARE"),
  about: "put what is chosen on this square of the home screen, written pane.row.column",
};

pub const COMMAND: Command = Command {
  name: WHO,
  about: "the menu",
  flags: &[LAUNCHER_KEEP, PLACE],
  operands: Operands::None,
};

pub fn door(arguments: &[String]) -> Result<Door, Never> {
  let Ok(read) = command_line(arguments);
  let kept = match read {
    Some(line) => line.presence(LAUNCHER_KEEP),
    None => Ok(Presence::Absent),
  };

  let again = match kept {
    Ok(Presence::Present) => Again::Keeps,
    Ok(Presence::Absent) => Again::Closes,
  };

  Door::new(DOOR, again)
}

fn command_line(arguments: &[String]) -> Result<Option<CommandLine<NoSubcommand>>, Never> {
  Ok(match read(&COMMAND, arguments) {
    Ok(line) => Some(line),
    Err(refusal) => {
      console_core_logging::warn!("{refusal}, so this is the menu as it usually opens");

      None
    }
  })
}

pub fn card(arguments: &[String]) -> Result<Card, Never> {
  let Ok(going) = asked_for(arguments);

  Card::supervised::<Menu, _>((), move |typed| {
    let Ok(page) = menu_page(typed, going);

    Ok(vec![page])
  })
}

struct Everything {
  applications: BTreeMap<String, entry::Application>,
  icon: BTreeMap<String, String>,
  order: Vec<String>,
}

struct Menu;

#[derive(Clone, Copy, Default)]
enum Catalog {
  #[default]
  Cached,
  Live,
}

#[derive(Clone, Default)]
struct View {
  word: String,
  catalog: Catalog,
  catalog_revision: u64,
}

enum Request {
  Typed(String),
  PreviewShown,
  CatalogChanged,
}

#[derive(PartialEq, Eq)]
enum MenuEffect {
  FocusFirst,
  RefreshRows,
}

impl EffectDependencies for MenuEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::FocusFirst | Self::RefreshRows => &[Service::Panels],
    })
  }
}

impl Machine for Menu {
  type Input = ();
  type State = View;
  type Request = Request;
  type Effect = MenuEffect;

  fn initialize(
    _input: &(),
    _previous: Option<View>,
    _effects: &mut Queue<MenuEffect>,
  ) -> Result<View, Never> {
    Ok(View::default())
  }

  fn handle(
    mut view: View,
    request: Request,
    effects: &mut Queue<MenuEffect>,
  ) -> Result<View, Never> {
    match request {
      Request::Typed(word) => match view.word.cmp(&word) {
        Ordering::Less | Ordering::Greater => {
          view.word = word;
          let Ok(()) = effects.offer(MenuEffect::FocusFirst);
        }
        Ordering::Equal => {}
      },
      Request::PreviewShown => match view.catalog {
        Catalog::Cached => {
          view.catalog = Catalog::Live;
          let Ok(()) = effects.offer(MenuEffect::RefreshRows);
        }
        Catalog::Live => {}
      },
      Request::CatalogChanged => view.catalog_revision = view.catalog_revision.wrapping_add(1),
    }

    Ok(view)
  }
}

type MenuActor = Actor<Menu>;

const ABOUT: &str = "Type to narrow the list";

const ON: &str = "on the home screen";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
  Opening,
  Placing(Spot),
}

fn standing(compositor: &mut impl Connection) -> Result<console_screen::Shape, Never> {
  let observed = console_home_screen::standing().run(compositor);

  Ok(match observed {
    Ok(standing) => standing,
    Err(fault) => {
      console_core_logging::warn!("launcher: which way up the screen stands: {fault}");

      console_screen::Shape::Wider
    }
  })
}

fn shape(
  home: &Path,
  orientation: console_screen::Shape,
  files: &mut impl Reader,
) -> Result<Shape, Never> {
  match console_home_screen::grid(home, orientation).run(files) {
    Ok(grid) => Ok(grid),
    Err(fault) => {
      console_core_logging::warn!("launcher: {fault}");

      Shape::usual(orientation)
    }
  }
}

#[must_use]
fn home_with<Places: Locations, Files: Reader, Compositor: Connection>(
  applications: &BTreeMap<String, entry::Application>,
) -> impl Effect<HomeScreen, Never, (Places, Files, Compositor)> {
  move |(places, files, compositor): &mut (Places, Files, Compositor)| {
    let Ok(home) = console_core_places::home().run(places);
    let hers = match home {
      Some(hers) => hers,
      None => return Ok(HomeScreen::default()),
    };
    let Ok(orientation) = standing(compositor);

    read_home(&hers, orientation, applications, files)
  }
}

fn read_home(
  home: &Path,
  orientation: console_screen::Shape,
  applications: &BTreeMap<String, entry::Application>,
  files: &mut impl Reader,
) -> Result<HomeScreen, Never> {
  let Ok(held) = console_home_screen::kept(home, orientation).run(files);

  Ok(match held {
    Stored::Text(said) => {
      let Ok(mut layout) = HomeScreen::read(&said);
      let Ok(()) = layout.update_application_names(|name| applications.contains_key(name));

      layout
    }
    Stored::Absent => HomeScreen::default(),
    Stored::Failed(fault) => {
      console_core_logging::warn!("launcher: the home screen: {fault}");

      HomeScreen::default()
    }
  })
}

enum HomeEdit<'a> {
  Toggle(&'a str),
  Place { spot: Spot, name: &'a str },
}

enum HomeEditOutcome {
  Saved,
  NoHome,
}

#[must_use]
fn edit_home<Discovery: DiscoveryServices, Compositor: Connection>(
  edit: HomeEdit<'_>,
) -> impl Effect<HomeEditOutcome, Unkept, (Discovery, Compositor)> {
  move |(discovery, compositor): &mut (Discovery, Compositor)| {
    let Ok(known) = found::load_cached().run(discovery);
    let Ok(home) = console_core_places::home().run(discovery.places());
    let hers = match home {
      Some(hers) => hers,
      None => return Ok(HomeEditOutcome::NoHome),
    };
    let Ok(orientation) = standing(compositor);
    let files = discovery.files();
    let Ok(layout) = read_home(&hers, orientation, &known.applications, files);
    let Ok(edited) = match edit {
      HomeEdit::Toggle(name) => {
        let Ok(grid) = shape(&hers, orientation, files);

        toggle_in(layout, grid, name)
      }
      HomeEdit::Place { spot, name } => place_in(layout, spot, name),
    };
    console_home_screen::keep(&hers, orientation, &edited).run(files)?;

    Ok(HomeEditOutcome::Saved)
  }
}

fn update_home(edit: HomeEdit<'_>) -> Result<(), Never> {
  let mut services = (
    LocalDiscovery::default(),
    console_screen::LocalCompositor::default(),
  );

  match edit_home(edit).run(&mut services) {
    Ok(HomeEditOutcome::Saved) => {}
    Ok(HomeEditOutcome::NoHome) => {
      console_core_logging::warn!("launcher: no home to keep the home screen in");
    }
    Err(fault) => console_core_logging::warn!("launcher: {fault}"),
  }

  Ok(())
}

fn toggle_in(mut home: HomeScreen, shape: Shape, name: &str) -> Result<HomeScreen, Never> {
  let placed = home.where_(name)?;

  match Holding::from(placed.is_some()) {
    Holding::Occupied => home.forget(name)?,
    Holding::Empty => {
      let spot = home.first_free(shape)?;

      home.place(spot, name)?;
    }
  }

  Ok(home)
}

fn place_in(mut home: HomeScreen, spot: Spot, name: &str) -> Result<HomeScreen, Never> {
  home.forget(name)?;

  home.place(spot, name)?;

  Ok(home)
}

fn everything() -> Result<Everything, Never> {
  let machine = LocalDiscovery::run(found::machine())?;

  with_counts(machine)
}

fn with_counts(found: found::Found) -> Result<Everything, Never> {
  let names: Vec<String> = found.applications.keys().cloned().collect();

  let counted = LocalDiscovery::run(found::load_counts())?;

  let order = counts::order(&names, &counted)?;

  Ok(Everything {
    applications: found.applications,
    icon: found.icon,
    order,
  })
}

fn application_row(
  all: &Everything,
  name: &str,
  going: For,
  on: &HomeScreen,
) -> Result<Row, Never> {
  let picture = all
    .icon
    .get(name)
    .map_or(Picture::Space, |at| Picture::At(PathBuf::from(at)));
  let named = name.to_string();

  match going {
    For::Placing(spot) => {
      let Ok(places) = Handler::call(move |_| {
        let Ok(()) = update_home(HomeEdit::Place { spot, name: &named });
        ActionOutcome::Close
      });
      let Ok(row) = Row::new(name, Aside(""), places);

      row.picturing(picture)
    }
    For::Opening => {
      let application = all.applications.get(name).cloned();
      let placed = on.where_(name)?;

      let aside = match Holding::from(placed.is_some()) {
        Holding::Occupied => ON,
        Holding::Empty => "",
      };
      let switching = name.to_string();

      let Ok(starts) = Handler::call(move |_| {
        let Ok(()) = start(application.as_ref(), &named);
        ActionOutcome::Close
      });
      let Ok(row) = Row::new(name, Aside(aside), starts);
      let Ok(pictured) = row.picturing(picture);

      pictured.offering(move |showing| {
        let Ok(()) = update_home(HomeEdit::Toggle(&switching));
        showing.refresh();

        ActionOutcome::Stay
      })
    }
  }
}

fn looking_up_row(said: &str) -> Result<Row, Never> {
  let word = said.to_string();
  let Ok(looks) = Handler::call(move |_| {
    let Ok(()) = looked_up(&word);
    ActionOutcome::Close
  });
  let Ok(row) = Row::new(&format!("Look up {said:?}"), Aside(""), looks);

  row.picturing(Picture::Space)
}

fn rows(word: &str, all: &Everything, going: For) -> Result<Vec<Row>, Never> {
  let Ok(on) = home_with(&all.applications).run(&mut (
    LocalPlaces,
    LocalFiles,
    console_screen::LocalCompositor::default(),
  ));
  let standing = narrow::matching(&all.order, word)?;
  let mut rows: Vec<Row> = standing
    .iter()
    .map(|name| {
      let Ok(row) = application_row(all, name, going, &on);

      row
    })
    .collect();
  let said = word.trim();

  match (going, said) {
    (For::Opening, "") | (For::Placing(_), _) => {}
    (For::Opening, query) => {
      let Ok(row) = looking_up_row(query);

      rows.push(row);
    }
  }

  Ok(rows)
}

fn title(going: For) -> Result<&'static str, Never> {
  Ok(match going {
    For::Opening => "Menu",
    For::Placing(_) => "Put one on the home screen",
  })
}

#[derive(Default)]
struct Catalogs {
  cached: OnceLock<Everything>,
  live: Mutex<Option<(u64, Everything)>>,
}

impl Catalogs {
  fn cached(&self) -> Result<Option<&Everything>, Never> {
    let remembered = self.cached.get_or_init(|| {
      let Ok(found) = LocalDiscovery::run(found::load_cached());
      let Ok(all) = with_counts(found);

      all
    });

    Ok((!remembered.order.is_empty()).then_some(remembered))
  }

  fn live_rows(&self, revision: u64, word: &str, going: For) -> Result<Vec<Row>, Never> {
    let mut live = match self.live.try_lock() {
      Ok(live) => live,
      Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
      Err(TryLockError::WouldBlock) => {
        let Ok(all) = everything();
        return rows(word, &all, going);
      }
    };

    match live.as_ref() {
      Some((cached_revision, catalog)) => match cached_revision.cmp(&revision) {
        Ordering::Equal => return rows(word, catalog, going),
        Ordering::Less | Ordering::Greater => {}
      },
      None => {}
    }

    let Ok(all) = everything();
    let Ok(listed) = rows(word, &all, going);
    *live = Some((revision, all));

    Ok(listed)
  }
}

fn menu_rows(held: &MenuActor, catalogs: &Catalogs, going: For) -> Result<LoadedRows, Never> {
  let view = match held.get() {
    Ok(view) => view,
    Err(_closed) => View::default(),
  };
  let cache = match view.catalog {
    Catalog::Cached => {
      let Ok(cached) = catalogs.cached();
      cached
    }
    Catalog::Live => None,
  };
  let (listed, source) = match cache {
    Some(cached) => {
      let Ok(listed) = rows(&view.word, cached, going);
      (listed, Catalog::Cached)
    }
    None => {
      let Ok(listed) = catalogs.live_rows(view.catalog_revision, &view.word, going);
      (listed, Catalog::Live)
    }
  };
  let Ok(loaded) = LoadedRows::new(listed);

  match source {
    Catalog::Cached => {
      let after = held.clone();

      loaded.then(move |_| match after.send(Request::PreviewShown) {
        Ok(effects) | Err(SendError::MachineDefect(effects)) => {
          for effect in effects {
            match effect {
              MenuEffect::RefreshRows => {
                let Ok(()) = console_panel_user_interface::frames::tell(
                  console_panel_user_interface::frames::Notice::Rows,
                );

                break;
              }
              MenuEffect::FocusFirst => {}
            }
          }
        }
        Err(SendError::Closed) => {
          console_core_logging::debug!("launcher: the menu closed before its preview was read")
        }
      })
    }
    Catalog::Live => Ok(loaded),
  }
}

fn menu_page(typed: &MenuActor, going: For) -> Result<Page, Never> {
  let listing = typed.clone();
  let typing = typed.clone();
  let changing = typed.clone();
  let catalogs = Catalogs::default();

  let Ok(heading) = title(going);
  let identity = match going {
    For::Opening => "launcher loading",
    For::Placing(_) => "launcher placement loading",
  };

  let Ok(asked) = Rows::with_completion(move || {
    let Ok(loaded) = menu_rows(&listing, &catalogs, going);

    loaded
  });
  let Ok(page) = Page::new(heading, asked);
  let Ok(opening) = page.fixed_opening(identity);
  let Ok(with_preview) = opening.meanwhile(|| {
    let Ok(loading) = Row::placeholder("Loading apps…");

    vec![loading]
  });
  let Ok(mut watching) = with_preview.on_subscription_refresh(move || {
    let _refreshed = changing.send(Request::CatalogChanged);
  });
  let Ok(folders) = LocalPlaces::run(console_core_places::applications());

  for folder in folders {
    let Ok(next) = watching.with_subscription(EventGroup::Path(folder), again::always);
    watching = next;
  }

  watching.searching(ABOUT, move |showing, word| {
    let narrowed = typing.send(Request::Typed(word.to_string()));

    match narrowed {
      Ok(effects) => match effects.as_slice() {
        [MenuEffect::FocusFirst] => showing.replace(0),
        _ => {}
      },
      Err(SendError::Closed | SendError::MachineDefect(_)) => showing.replace(0),
    }
  })
}

fn asked_for(asked: &[String]) -> Result<For, Never> {
  let Ok(read) = command_line(asked);
  let placing = match &read {
    Some(line) => line.value(PLACE),
    None => Ok(None),
  };

  let said = match placing {
    Ok(Some(said)) => said,
    Ok(None) => return Ok(For::Opening),
  };

  let read_2 = Spot::read(said)?;

  Ok(match read_2 {
    Some(spot) => For::Placing(spot),
    None => {
      console_core_logging::warn!(
        "launcher: --place {said:?} is not a square, so this is the menu"
      );

      For::Opening
    }
  })
}

fn start(application: Option<&entry::Application>, chosen: &str) -> Result<(), Never> {
  match application {
    Some(application_2) => {
      let command = LocalDiscovery::run(found::command(application_2))?;

      match command {
        Some(arguments) => {
          let Ok(()) = console_panel_user_interface::running::pressed(
            console_panel_user_interface::running::left_running(&arguments),
          );
        }
        None => {}
      }
    }
    None => {
      let Ok(()) = looked_up(chosen);
    }
  }

  Ok(())
}

fn looked_up(said: &str) -> Result<(), Never> {
  let chosen = engines::LocalDefaults::run(engines::current())?;
  let known = engines::one(&chosen)?;

  let engine = match known {
    Some(engine) => engine,
    None => return Ok(()),
  };

  let asked = engines::address(said, engine)?;

  let address = match asked {
    Some(address) => address,
    None => return Ok(()),
  };

  console_core_logging::warn!("the menu was asked {said:?}: {address}");
  let Ok(opening) = console_default_applications::opening::arguments(&address);
  let Ok(()) = console_panel_user_interface::running::pressed(
    console_panel_user_interface::running::left_running(&opening),
  );

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::ffi::OsString;

  struct HomePaths(PathBuf);

  impl Locations for HomePaths {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      Ok(match name {
        console_core_places::HOME => Some(self.0.clone().into_os_string()),
        console_compositor::session::SIGNATURE => Some(OsString::from("fixture")),
        _ => None,
      })
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      Ok(match name {
        "XDG_RUNTIME_DIR" => self.0.to_str().map(str::to_owned),
        _ => None,
      })
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  struct HomeDiscovery {
    places: HomePaths,
    local: LocalDiscovery,
  }

  impl DiscoveryServices for HomeDiscovery {
    type Places = HomePaths;
    type Entries = <LocalDiscovery as DiscoveryServices>::Entries;
    type Files = LocalFiles;
    type Programs = <LocalDiscovery as DiscoveryServices>::Programs;

    fn places(&mut self) -> &mut Self::Places {
      &mut self.places
    }

    fn entries(&mut self) -> &mut Self::Entries {
      self.local.entries()
    }

    fn files(&mut self) -> &mut Self::Files {
      self.local.files()
    }

    fn programs(&mut self) -> &mut Self::Programs {
      self.local.programs()
    }
  }

  struct RotatingScreen {
    places: HomePaths,
    queries: u32,
  }

  impl Connection for RotatingScreen {
    type Places = HomePaths;

    fn locations(&mut self) -> &mut Self::Places {
      &mut self.places
    }

    fn exchange(
      &mut self,
      _: &Path,
      _: &str,
    ) -> Result<Vec<u8>, console_compositor::socket::SocketError> {
      self.queries = self.queries.saturating_add(1);
      let transform = match self.queries {
        1 => 1,
        _ => 0,
      };

      Ok(format!(
        r#"[{{"name":"eDP-1","width":2560,"height":1600,"scale":2.5,"refreshRate":144,"transform":{transform}}}]"#
      ).into_bytes())
    }
  }

  #[test]
  fn an_edit_reads_and_saves_the_layout_in_one_observed_orientation()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("launcher-home-rotation"),
    )?;
    let mut services = (
      HomeDiscovery {
        places: HomePaths(home.clone()),
        local: LocalDiscovery::default(),
      },
      RotatingScreen {
        places: HomePaths(home.clone()),
        queries: 0,
      },
    );

    let outcome = edit_home(HomeEdit::Toggle("Files")).run(&mut services)?;
    assert!(matches!(outcome, HomeEditOutcome::Saved));
    assert_eq!(services.1.queries, 1);
    let Ok(tall_path) = console_home_screen::file(&home, console_screen::Shape::Taller);
    let Ok(wide_path) = console_home_screen::file(&home, console_screen::Shape::Wider);
    let tall = LocalFiles::run(console_core_atomic_writes::read_text(&tall_path))?;
    let Ok(layout) = HomeScreen::read(&tall);
    assert!(matches!(layout.where_("Files"), Ok(Some(_))));
    let Ok(wide) = LocalFiles::run(console_core_atomic_writes::read(&wide_path));
    assert!(matches!(wide, Stored::Absent));

    Ok(())
  }

  #[test]
  fn presenting_the_cache_requests_the_live_catalog_once() {
    let Ok(initial) = Menu::initial_transition(&(), None);
    let Ok(changed) = Menu::transition(initial.state, Request::CatalogChanged);
    assert_eq!(changed.state.catalog_revision, 1);
    assert!(changed.effects.is_empty());

    let Ok(first) = Menu::transition(changed.state, Request::PreviewShown);
    assert_eq!(first.state.catalog_revision, 1);
    assert!(matches!(
      first.effects.as_slice(),
      [MenuEffect::RefreshRows]
    ));
    let Ok(refresh) = Menu::transition(first.state, Request::PreviewShown);
    assert!(refresh.effects.is_empty());
  }

  const GRID: Shape = Shape::USUAL;

  fn occupied_home() -> Result<HomeScreen, Never> {
    let mut home = HomeScreen::default();
    let Ok(()) = home.place(
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
      "Files",
    );
    let Ok(()) = home.place(
      Spot {
        pane: 0,
        row: 0,
        column: 1,
      },
      "Music",
    );

    Ok(home)
  }

  #[test]
  fn y_is_a_switch() {
    let Ok(home) = occupied_home();
    let Ok(on) = toggle_in(home.clone(), GRID, "Download");
    let first = Spot {
      pane: 0,
      row: 0,
      column: 0,
    };

    let free = Spot {
      pane: 0,
      row: 0,
      column: 2,
    };

    assert_eq!(
      on.where_("Download"),
      Ok(Some(free)),
      "the first free square"
    );
    assert_eq!(on.at(first), Ok(Some("Files")), "and nothing else moved");

    let Ok(off) = toggle_in(on, GRID, "Download");
    assert_eq!(off.where_("Download"), Ok(None), "pressed again, it is off");
    assert_eq!(off, home, "and the home screen is where it was");
  }

  #[test]
  fn a_square_that_was_asked_for_is_the_square_it_lands_on() {
    let asked = Spot {
      pane: 2,
      row: 1,
      column: 3,
    };
    let Ok(home) = occupied_home();
    let Ok(placed) = place_in(home.clone(), asked, "Download");
    let Ok(free) = home.first_free(GRID);

    assert_eq!(placed.where_("Download"), Ok(Some(asked)));
    assert_ne!(asked, free, "the point of asking");
  }

  #[test]
  fn one_that_is_already_on_it_is_moved() {
    let asked = Spot {
      pane: 1,
      row: 0,
      column: 0,
    };
    let Ok(home) = occupied_home();
    let Ok(placed) = place_in(home, asked, "Files");

    let first = Spot {
      pane: 0,
      row: 0,
      column: 0,
    };

    assert_eq!(
      placed.at(first),
      Ok(None),
      "and it left the square it was on"
    );
  }

  #[test]
  fn what_the_words_after_the_program_name_ask_for() {
    let asked = |words: &[&str]| {
      asked_for(
        &words
          .iter()
          .map(|word| (*word).to_string())
          .collect::<Vec<String>>(),
      )
    };

    let spot = Spot {
      pane: 2,
      row: 1,
      column: 3,
    };

    assert_eq!(asked(&["--place", "2.1.3"]), Ok(For::Placing(spot)));
    assert_eq!(
      asked(&[]),
      Ok(For::Opening),
      "the menu, opened the way it usually is"
    );
    assert_eq!(
      asked(&["--keep"]),
      Ok(For::Opening),
      "the paddles, which only open it"
    );
    assert_eq!(
      asked(&["--place"]),
      Ok(For::Opening),
      "a square that was not said"
    );
    assert_eq!(
      asked(&["--place", "sideways"]),
      Ok(For::Opening),
      "a square that is not one"
    );
  }
}
