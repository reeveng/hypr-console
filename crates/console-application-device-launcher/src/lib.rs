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
//! While searching, installed apps come first, followed by settings, files,
//! the web search action, and folders.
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
//! square it was travels as `console_application_home_screen::Spot::serialize` and comes back through
//! `Spot::read`, so only the home screen's own model says how a square is
//! spelled.
//!
//! It lives above `console_device_applications` rather than in it because of that reading:
//! the menu crate is what applications this machine has, the home screen is
//! built on top of it, and a surface that has to know about both belongs over
//! the two of them.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use console_application_settings::search_sources::{self, Source, Sources, State};
use console_device_applications::found::{DiscoveryServices, LocalDiscovery};
use console_device_applications::{counts, entry, found, narrow};
use console_compositor::socket::Connection;
use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Takes, read,
};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_concurrency_actors::{Actor, SendError};
use console_core_never::Never;
use console_core_schema::{Identity, Schema};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service,
};
use console_core_synchronization::nonpoison::try_guard;
use console_device_default_applications::engines;
use console_device_events_client::again;
use console_device_internal_programs::{InternalProgram, LAUNCHER_KEEP};
use console_device_locations::{LocalPlaces, Locations};
use console_application_home_screen::shape::Shape;
use console_application_home_screen::{HomeScreen, Spot, Unkept};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Stored};
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, LoadedRows, Page, Picture, Row, Rows, Subject,
};
use console_panel_user_interface::picker::Again;
use console_program_contract::EventGroup;

mod search;

pub const WHO: &str = "launcher";
pub const OPENING: &str = "launcher loading";

const DOOR: &str = "menu";

pub const PLACE: Flag = Flag {
  spelling: "--place",
  takes: Takes::Value("SQUARE"),
  about: "put what is chosen on this square of the home screen, written pane.row.column",
};

const DISPOSABLE: Flag = Flag {
  spelling: "--disposable",
  takes: Takes::None,
  about: "open a Wayland app with a temporary home and a network choice",
};

pub const COMMAND: Command = Command {
  name: WHO,
  about: "the menu",
  flags: &[LAUNCHER_KEEP, PLACE, DISPOSABLE],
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

  Card::supervised::<Menu, _>(going, move |typed| {
    let Ok(page) = menu_page(typed, going);

    Ok(vec![page])
  })
}

struct Everything {
  applications: BTreeMap<String, entry::Application>,
  icon: BTreeMap<String, String>,
  order: narrow::Catalogue,
}

struct Menu;

#[derive(Clone, Copy, Default)]
enum Catalogue {
  #[default]
  Cached,
  Live,
}

enum SearchScope {
  Applications,
  Configured,
}

#[derive(Clone, Default)]
struct View {
  going: For,
  word: String,
  first_app: u64,
  catalogue: Catalogue,
  catalogue_revision: u64,
  search: search::Results,
  sources: Sources,
}

enum Request {
  Typed(String),
  Browse {
    word: String,
    from: u64,
    to: u64,
  },
  PreviewShown,
  CatalogueChanged,
  ReadSearch {
    revisions: search::Revisions,
    sources: Sources,
  },
  Preview(search::Preview),
  Found(search::Answer),
}

enum Action {
  Navigation(Navigation),
  CatalogueEvent(CatalogueEvent),
  SearchEvent(SearchEvent),
}

enum Navigation {
  Typed(String),
  Browse { word: String, from: u64, to: u64 },
}

enum CatalogueEvent {
  PreviewShown,
  CatalogueChanged,
}

enum SearchEvent {
  ReadSearch {
    revisions: search::Revisions,
    sources: Sources,
  },
  Preview(search::Preview),
  Found(search::Answer),
}

impl From<Request> for Action {
  fn from(message: Request) -> Self {
    match message {
      Request::Typed(word) => Self::Navigation(Navigation::Typed(word)),
      Request::Browse { word, from, to } => {
        Self::Navigation(Navigation::Browse { word, from, to })
      }
      Request::PreviewShown => Self::CatalogueEvent(CatalogueEvent::PreviewShown),
      Request::CatalogueChanged => Self::CatalogueEvent(CatalogueEvent::CatalogueChanged),
      Request::ReadSearch { revisions, sources } => {
        Self::SearchEvent(SearchEvent::ReadSearch { revisions, sources })
      }
      Request::Preview(update) => Self::SearchEvent(SearchEvent::Preview(update)),
      Request::Found(answer) => Self::SearchEvent(SearchEvent::Found(answer)),
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
enum MenuEffect {
  FocusFirst,
  RefreshRows,
  Find(search::Ticket),
}

impl EffectDependencies for MenuEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::FocusFirst | Self::RefreshRows => &[Service::Panels],
      Self::Find(ticket) => return ticket.source.services(),
    })
  }
}

#[doc = "Owner = Launcher view"]
#[doc = "Lifetime = 1 menu opening"]
#[doc = "Cost = 1 search per enabled provider per revision"]
#[doc = "Failure = A failed search records an unavailable provider."]
#[doc = "Recovery = A new word or revision schedules new searches."]
#[doc = "Late events = Reject stale navigation coordinates and replies with obsolete search tickets."]
#[doc = "Authorize Initialize by launcher -> none"]
#[doc = "Authorize Browse by menu controls -> FocusFirst"]
#[doc = "Authorize Typed by menu controls -> FocusFirst"]
#[doc = "Authorize PreviewShown by preview renderer -> RefreshRows"]
#[doc = "Authorize CatalogueChanged by catalogue watcher -> none"]
#[doc = "Authorize ReadSearch by menu reader -> Find"]
#[doc = "Authorize Preview by provider worker -> RefreshRows"]
#[doc = "Authorize Found by provider worker -> RefreshRows"]
impl MultiEffectMachine for Menu {
  type Input = For;
  type State = View;
  type Request = Request;
  type Effect = MenuEffect;

  fn initialize(
    going: &For,
    _previous: Option<View>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<View, Never> {
    Ok(View {
      going: *going,
      ..View::default()
    })
  }

  fn handle(
    mut view: View,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<View, Never> {
    let Ok(()) = match Action::from(request) {
      Action::Navigation(change) => view.navigate(change, effects),
      Action::CatalogueEvent(event) => view.update_catalogue(event, effects),
      Action::SearchEvent(event) => view.update_search(event, effects),
    };

    Ok(view)
  }
}

impl View {
  fn search_scope(&self) -> Result<SearchScope, Never> {
    Ok(match (self.going, self.word.as_str()) {
      (For::Opening, "") | (For::Placing(_) | For::Disposable, _) => SearchScope::Applications,
      (For::Opening, _) => SearchScope::Configured,
    })
  }

  fn navigate(
    &mut self,
    change: Navigation,
    effects: &mut impl EffectCollector<MenuEffect>,
  ) -> Result<(), Never> {
    match change {
      Navigation::Typed(word) => self.type_word(word, effects),
      Navigation::Browse { word, from, to } => {
        match (self.word.cmp(&word), self.first_app.cmp(&from)) {
          (Ordering::Equal, Ordering::Equal) => self.first_app = to,
          _ => return Ok(()),
        }

        effects.offer(MenuEffect::FocusFirst)
      }
    }
  }

  fn type_word(
    &mut self,
    word: String,
    effects: &mut impl EffectCollector<MenuEffect>,
  ) -> Result<(), Never> {
    match self.word.cmp(&word) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => {
        self.word = word;
        self.first_app = 0;
        let Ok(()) = self.search.clear();
        effects.offer(MenuEffect::FocusFirst)
      }
    }
  }

  fn update_catalogue(
    &mut self,
    event: CatalogueEvent,
    effects: &mut impl EffectCollector<MenuEffect>,
  ) -> Result<(), Never> {
    match (event, self.catalogue) {
      (CatalogueEvent::PreviewShown, Catalogue::Cached) => {
        self.catalogue = Catalogue::Live;
        effects.offer(MenuEffect::RefreshRows)
      }
      (CatalogueEvent::PreviewShown, Catalogue::Live) => Ok(()),
      (CatalogueEvent::CatalogueChanged, _) => {
        self.catalogue_revision = self.catalogue_revision.wrapping_add(1);
        Ok(())
      }
    }
  }

  fn update_search(
    &mut self,
    event: SearchEvent,
    effects: &mut impl EffectCollector<MenuEffect>,
  ) -> Result<(), Never> {
    let Ok(reply) = match event {
      SearchEvent::ReadSearch { revisions, sources } => {
        let Ok(()) = self.update_sources(sources);

        return self.request_search(revisions, effects);
      }
      SearchEvent::Preview(update) => self.search.preview(update),
      SearchEvent::Found(answer) => self.search.apply(answer),
    };

    match reply {
      search::Reply::Applied => effects.offer(MenuEffect::RefreshRows),
      search::Reply::Unchanged | search::Reply::Stale => Ok(()),
    }
  }

  fn update_sources(&mut self, sources: Sources) -> Result<(), Never> {
    match self.sources.cmp(&sources) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => {
        self.sources = sources;
        self.search.clear()
      }
    }
  }

  fn request_search(
    &mut self,
    revisions: search::Revisions,
    effects: &mut impl EffectCollector<MenuEffect>,
  ) -> Result<(), Never> {
    let Ok(scope) = self.search_scope();

    match scope {
      SearchScope::Applications => return Ok(()),
      SearchScope::Configured => {}
    }

    for (source, revision) in revisions {
      let Ok(pending) = self.search.schedule(source, self.sources, revision);

      match pending {
        search::SearchWork::Find(ticket) => {
          let Ok(()) = effects.offer(MenuEffect::Find(ticket));
        }
        search::SearchWork::Current | search::SearchWork::Skipped => {}
      }
    }

    Ok(())
  }

  fn query_rows(&self, applications: Vec<Row>) -> Result<Vec<Row>, Never> {
    let Ok(web) = self.sources.state(Source::Web);
    let web_row = match web {
      State::Included => {
        let Ok(row) = looking_up_row(&self.word);

        Some(row)
      }
      State::Excluded => None,
    };

    self.search.sections(self.sources, applications, web_row)
  }
}

type MenuActor = Actor<Menu>;

const ABOUT: &str = "Type to narrow the list";

const ON: &str = "on the home screen";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum For {
  #[default]
  Opening,
  Disposable,
  Placing(Spot),
}

fn standing(compositor: &mut impl Connection) -> Result<console_device_screen::Shape, Never> {
  let observed = console_application_home_screen::standing().run(compositor);

  Ok(match observed {
    Ok(standing) => standing,
    Err(fault) => {
      console_core_logging::warn!("launcher: which way up the screen stands: {fault}");

      console_device_screen::Shape::Wider
    }
  })
}

fn shape(
  home: &Path,
  orientation: console_device_screen::Shape,
  files: &mut impl Reader,
) -> Result<Shape, Never> {
  match console_application_home_screen::grid(home, orientation).run(files) {
    Ok(grid) => Ok(grid),
    Err(fault) => {
      console_core_logging::warn!("launcher: {fault}");

      Shape::usual(orientation)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn home_with<Places: Locations, Files: Reader, Compositor: Connection>(
  applications: &BTreeMap<String, entry::Application>,
) -> impl Effect<HomeScreen, Never, (Places, Files, Compositor)> {
  move |(places, files, compositor): &mut (Places, Files, Compositor)| {
    let Ok(home) = console_device_locations::home().run(places);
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
  orientation: console_device_screen::Shape,
  applications: &BTreeMap<String, entry::Application>,
  files: &mut impl Reader,
) -> Result<HomeScreen, Never> {
  let Ok(held) = console_application_home_screen::kept(home, orientation).run(files);

  Ok(match held {
    Stored::Text(said) => {
      let Ok(mut layout) = HomeScreen::read(&said);
      let Ok(()) = layout.update_application_names(|name| applications.get(name));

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

#[must_use = "this effect does nothing until it is run"]
fn edit_home<Discovery: DiscoveryServices, Compositor: Connection>(
  edit: HomeEdit<'_>,
) -> impl Effect<HomeEditOutcome, Unkept, (Discovery, Compositor)> {
  move |(discovery, compositor): &mut (Discovery, Compositor)| {
    let Ok(known) = found::load_cached().run(discovery);
    let Ok(home) = console_device_locations::home().run(discovery.places());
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
    console_application_home_screen::keep(&hers, orientation, &edited).run(files)?;

    Ok(HomeEditOutcome::Saved)
  }
}

fn update_home(edit: HomeEdit<'_>) -> Result<(), Never> {
  let mut services = (
    LocalDiscovery::default(),
    console_device_screen::LocalCompositor::default(),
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

  match placed {
    Some(_) => home.forget(name)?,
    None => {
      toggle_in_first_free(&mut home, shape, name)?;
    }
  }

  Ok(home)
}

fn toggle_in_first_free(home: &mut HomeScreen, shape: Shape, name: &str) -> Result<(), Never> {
  let spot = home.first_free(shape)?;

  home.place(spot, name)?;
  Ok(())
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

  let ordered = counts::order_owned(names, &counted)?;
  let order = narrow::Catalogue::ordered(ordered)?;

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
    For::Disposable => disposable_row(all.applications.get(name), name, picture),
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
      let Ok(placed) = on.where_(name);

      let aside = match placed {
        Some(_) => ON,
        None => "",
      };
      let switching = name.to_string();

      let Ok(starts) = Handler::after_close(move || start(application.as_ref(), &named));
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

fn disposable_program(command: &str) -> Result<Option<Vec<String>>, Never> {
  let Ok(parsed) = console_device_applications::words::split(command);
  Ok(parsed.and_then(|mut words| {
    let program = words.first_mut()?;
    let path = Path::new(program);

    match (
      path.is_absolute(),
      path.file_name() == Some(path.as_os_str()),
      program.starts_with('-'),
    ) {
      (true, _, _) => {}
      (false, true, false) => *program = format!("/usr/bin/{program}"),
      (false, false, _) | (false, true, true) => return None,
    }

    Some(words)
  }))
}

fn disposable_row(
  application: Option<&entry::Application>,
  name: &str,
  picture: Picture,
) -> Result<Row, Never> {
  let command = match application {
    Some(entry::Application {
      terminal: false,
      command,
      ..
    }) => disposable_program(command)?,
    Some(entry::Application { terminal: true, .. }) | None => None,
  };
  let words = match command {
    Some(words) => words,
    None => return Row::text(name, Aside("No direct window command")),
  };
  let Ok(choose) = choose_network(words);
  let Ok(row) = Row::new(name, Aside("Temporary home"), choose);
  row.picturing(picture)
}

fn choose_network(words: Vec<String>) -> Result<Handler, Never> {
  let Ok(security) = InternalProgram::Security.name();
  Handler::and_stay(move |showing| {
    let launch = words.clone();
    showing.sure(
      "Share the Wayland display? Files in this app disappear on exit.",
      Subject(&words.join(" ")),
      &["Open offline", "Request network"],
      Box::new(move |confirmed, position| {
        let network = match position {
          0 => "offline",
          1 => "online",
          _ => return,
        };
        let mut arguments = vec![
          security.to_owned(),
          "disposable".to_owned(),
          network.to_owned(),
          "--wayland".to_owned(),
        ];
        arguments.extend(launch);
        confirmed.leave_running(arguments);
      }),
    );
  })
}

fn looking_up_row(said: &str) -> Result<Row, Never> {
  let word = said.to_string();
  let Ok(looks) = Handler::after_close(move || looked_up(&word));
  let Ok(row) = Row::new(&format!("Look up {said:?}"), Aside(""), looks);

  row.picturing(Picture::Space)
}

fn browse(menu: &MenuActor, view: &View, title: &str, to: u64) -> Result<Row, Never> {
  let browsing = menu.clone();
  let word = view.word.clone();
  let from = view.first_app;
  let Ok(turn) = Handler::and_stay(move |showing| {
    match browsing
      .send(Request::Browse {
        word: word.clone(),
        from,
        to,
      })
      .as_deref()
    {
      Ok([MenuEffect::FocusFirst]) => showing.replace(0),
      Ok(_) => {}
      Err(SendError::Closed | SendError::Stopped(_) | SendError::TimedOut) => {
        console_core_logging::debug!("launcher: the menu closed before the page changed")
      }
      Err(SendError::MachineDefect(_)) => {
        console_core_logging::warn!("launcher: the menu could not change pages")
      }
    }
  });

  Row::new(title, Aside(""), turn)
}

fn rows(view: &View, all: &Everything, menu: &MenuActor) -> Result<Vec<Row>, Never> {
  let Ok(on) = home_with(&all.applications).run(&mut (
    LocalPlaces,
    LocalFiles,
    console_device_screen::LocalCompositor::default(),
  ));
  let page = all.order.page(&view.word, view.first_app)?;
  let mut applications = Vec::new();

  for name in page.names {
    let Ok(row) = application_row(all, name, view.going, &on);
    applications.push(row);
  }

  let Ok(()) = navigation(menu, view, page.next, &mut applications);

  let Ok(scope) = view.search_scope();

  match scope {
    SearchScope::Applications => Ok(applications),
    SearchScope::Configured => view.query_rows(applications),
  }
}

#[doc = "Append navigation after applications so the first match retains focus and other search sources remain reachable."]
fn navigation(
  menu: &MenuActor,
  view: &View,
  next_page: Option<u64>,
  applications: &mut Vec<Row>,
) -> Result<(), Never> {
  match next_page {
    Some(next) => {
      let Ok(row) = browse(menu, view, "Next apps", next);
      applications.push(row);
    }
    None => {}
  }

  match view.first_app {
    0 => {}
    first => {
      let previous = first.within_limits_subtract(narrow::PAGE_SIZE);
      let Ok(row) = browse(menu, view, "Previous apps", previous);
      applications.push(row);
    }
  }

  Ok(())
}

fn title(going: For) -> Result<&'static str, Never> {
  Ok(match going {
    For::Opening => "Menu",
    For::Disposable => "Open a Disposable App",
    For::Placing(_) => "Put one on the home screen",
  })
}

#[derive(Default)]
struct Catalogues {
  cached: OnceLock<Everything>,
  live: Mutex<Option<(u64, Everything)>>,
}

impl Catalogues {
  fn cached(&self) -> Result<Option<&Everything>, Never> {
    let remembered = self.cached.get_or_init(|| {
      let Ok(found) = LocalDiscovery::run(found::load_cached());
      let Ok(all) = with_counts(found);

      all
    });

    use console_core_iteration::Emptiness;
    let Ok(availability) = remembered.order.emptiness();

    Ok(match availability {
      Emptiness::Empty => None,
      Emptiness::NonEmpty => Some(remembered),
    })
  }

  fn live_rows(&self, view: &View, menu: &MenuActor) -> Result<Vec<Row>, Never> {
    let mut live = match try_guard(self.live.try_lock()) {
      Some(live) => live,
      None => {
        let Ok(all) = everything();
        return rows(view, &all, menu);
      }
    };

    let Ok(current) = Identity::<u64>::SCHEMA
      .first_by_key(live.as_slice(), &view.catalogue_revision, |entry| entry.0)
      .run(&mut ());

    match current {
      Some((_, catalogue)) => return rows(view, catalogue, menu),
      None => {}
    }

    let Ok(all) = everything();
    let Ok(listed) = rows(view, &all, menu);
    *live = Some((view.catalogue_revision, all));

    Ok(listed)
  }

  fn load(&self, view: &View, menu: &MenuActor) -> Result<LoadedRows, Never> {
    let Ok(preview) = match view.catalogue {
      Catalogue::Cached => self.cached(),
      Catalogue::Live => Ok(None),
    };

    match preview {
      Some(cached) => {
        let Ok(listed) = rows(view, cached, menu);
        let Ok(loaded) = LoadedRows::new(listed);
        let after = menu.clone();
        loaded.then(move |_| {
          let Ok(()) = preview_shown(&after);
        })
      }
      None => {
        let Ok(listed) = self.live_rows(view, menu);
        LoadedRows::new(listed)
      }
    }
  }
}

fn preview_shown(menu: &MenuActor) -> Result<(), Never> {
  let effects = match menu.send(Request::PreviewShown) {
    Ok(effects) | Err(SendError::MachineDefect(effects)) => effects,
    Err(SendError::Closed | SendError::Stopped(_) | SendError::TimedOut) => {
      console_core_logging::debug!("launcher: the menu closed before its preview was read");
      return Ok(());
    }
  };

  for effect in effects {
    match effect {
      MenuEffect::RefreshRows => {
        return console_panel_user_interface::frames::tell(
          console_panel_user_interface::frames::Notice::Rows,
        );
      }
      MenuEffect::FocusFirst | MenuEffect::Find(_) => {}
    }
  }

  Ok(())
}

fn menu_rows(
  held: &MenuActor,
  catalogues: &Catalogues,
  searches: &search::Workers,
) -> Result<LoadedRows, Never> {
  let view = match held.get() {
    Ok(view) => view,
    Err(_closed) => View::default(),
  };
  let Ok(scope) = view.search_scope();

  match scope {
    SearchScope::Applications => catalogues.load(&view, held),
    SearchScope::Configured => search_rows(held, catalogues, searches, view),
  }
}

fn search_rows(
  held: &MenuActor,
  catalogues: &Catalogues,
  searches: &search::Workers,
  previous: View,
) -> Result<LoadedRows, Never> {
  let Ok(sources) = search_sources::LocalDefaults::run(search_sources::current());
  let Ok(()) = searches.read(held, sources);
  let view = match held.get() {
    Ok(updated) => updated,
    Err(_closed) => previous,
  };
  let Ok(apps) = view.sources.state(Source::Apps);

  match apps {
    State::Included => catalogues.load(&view, held),
    State::Excluded => {
      let Ok(listed) = view.query_rows(Vec::new());
      LoadedRows::new(listed)
    }
  }
}

fn menu_page(typed: &MenuActor, going: For) -> Result<Page, Never> {
  let listing = typed.clone();
  let changing = typed.clone();
  let catalogues = Catalogues::default();
  let searches = search::Workers::default();

  let Ok(heading) = title(going);
  let identity = match going {
    For::Opening => OPENING,
    For::Disposable => "launcher disposable loading",
    For::Placing(_) => "launcher placement loading",
  };

  let Ok(asked) = Rows::with_completion(move || {
    let Ok(loaded) = menu_rows(&listing, &catalogues, &searches);

    loaded
  });
  let Ok(page) = Page::new(heading, asked);
  let Ok(opening) = page.fixed_opening(identity);
  let Ok(with_preview) = opening.meanwhile(|| {
    let Ok(loading) = Row::placeholder("Loading apps…");

    vec![loading]
  });
  let Ok(mut watching) = with_preview.on_subscription_refresh(move || {
    let _refreshed = changing.send(Request::CatalogueChanged);
  });
  let Ok(folders) = LocalPlaces::run(console_device_locations::applications());

  for folder in folders {
    let Ok(path) = console_operating_system::files::file_paths::encode(&folder);
    let Ok(next) = watching.with_subscription(EventGroup::Path(path), again::always);
    watching = next;
  }

  searchable(watching, typed.clone())
}

fn searchable(watching: Page, typing: MenuActor) -> Result<Page, Never> {
  watching.searching(ABOUT, move |showing, word| {
    match typing.send(Request::Typed(word.trim().to_owned())) {
      Ok(effects) => match effects.as_slice() {
        [MenuEffect::FocusFirst] => showing.replace(0),
        _ => {}
      },
      Err(
        SendError::Closed
        | SendError::Stopped(_)
        | SendError::TimedOut
        | SendError::MachineDefect(_),
      ) => showing.replace(0),
    }
  })
}

fn asked_for(asked: &[String]) -> Result<For, Never> {
  let Ok(disposable) = Identity::<&str>::SCHEMA
    .first_by_key(asked, &DISPOSABLE.spelling, String::as_str)
    .run(&mut ());

  match disposable {
    Some(_disposable) => return Ok(For::Disposable),
    None => {}
  }

  let Ok(read) = command_line(asked);
  let placing = match &read {
    Some(line) => line.value(PLACE),
    None => Ok(None),
  };

  asked_for_with_placing(placing)
}

fn asked_for_with_placing(
  placing: core::result::Result<Option<&str>, Never>,
) -> Result<For, Never> {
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
      let command = found::arguments(application_2)?;

      match command {
        Some(arguments) => {
          let Ok(()) = console_panel_user_interface::running::open_application(&arguments);
        }
        None => {}
      }

      let Ok(()) = LocalDiscovery::run(found::bump(&application_2.name));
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

  looked_up_with_engine(said, engine)
}

fn looked_up_with_engine(
  said: &str,
  engine: &console_device_default_applications::engines::Engine,
) -> Result<(), Never> {
  let asked = engines::address(said, engine)?;

  let address = match asked {
    Some(address) => address,
    None => return Ok(()),
  };

  let Ok(opening) = console_device_default_applications::opening::arguments(&address);
  console_panel_user_interface::running::pressed(
    console_panel_user_interface::running::left_running(&opening),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use std::ffi::OsString;

  struct HomePaths(PathBuf);

  impl Locations for HomePaths {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      Ok(match name {
        console_device_locations::HOME => Some(self.0.clone().into_os_string()),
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
      self.queries = self.queries.within_limits_add(1);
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
    let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("launcher-home-rotation"),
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
    let Ok(tall_path) = console_application_home_screen::file(&home, console_device_screen::Shape::Taller);
    let Ok(wide_path) = console_application_home_screen::file(&home, console_device_screen::Shape::Wider);
    let tall = LocalFiles::run(console_operating_system_atomic_writes::read_text(
      &tall_path,
    ))?;
    let Ok(layout) = HomeScreen::read(&tall);
    assert!(matches!(layout.where_("Files"), Ok(Some(_))));
    let Ok(wide) = LocalFiles::run(console_operating_system_atomic_writes::read(&wide_path));
    assert!(matches!(wide, Stored::Absent));

    Ok(())
  }

  #[test]
  fn a_new_query_resets_the_page_and_ignores_old_navigation() {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let next = || Request::Browse {
      word: String::new(),
      from: 0,
      to: narrow::PAGE_SIZE,
    };
    let Ok(second) = Menu::transition(initial.state, next());
    assert_eq!(second.state.first_app, narrow::PAGE_SIZE);
    assert!(matches!(
      second.effects.as_slice(),
      [MenuEffect::FocusFirst]
    ));
    let Ok(repeated) = Menu::transition(second.state, next());
    assert!(repeated.effects.is_empty());
    let Ok(typed) = Menu::transition(repeated.state, Request::Typed("files".to_owned()));
    let Ok(stale) = Menu::transition(typed.state, next());
    assert_eq!(stale.state.first_app, 0);
    assert!(stale.effects.is_empty());
  }

  #[test]
  fn presenting_the_cache_requests_the_live_catalogue_once() {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let Ok(changed) = Menu::transition(initial.state, Request::CatalogueChanged);
    assert_eq!(changed.state.catalogue_revision, 1);
    assert!(changed.effects.is_empty());

    let Ok(first) = Menu::transition(changed.state, Request::PreviewShown);
    assert_eq!(first.state.catalogue_revision, 1);
    assert!(matches!(
      first.effects.as_slice(),
      [MenuEffect::RefreshRows]
    ));
    let Ok(refresh) = Menu::transition(first.state, Request::PreviewShown);
    assert!(refresh.effects.is_empty());
  }

  #[test]
  fn only_the_regular_launcher_requests_other_sources_for_a_query() {
    let sources = Sources::default();
    let Ok(opening) = Menu::initial_transition(&For::Opening, None);
    let Ok(blank) = Menu::transition(
      opening.state,
      Request::ReadSearch {
        revisions: search::ProviderId::ALL
          .into_iter()
          .map(|provider| (provider, 0))
          .collect(),
        sources,
      },
    );
    assert!(blank.effects.is_empty());

    let Ok(typed) = Menu::transition(blank.state, Request::Typed("sound".to_owned()));
    let Ok(search) = Menu::transition(
      typed.state,
      Request::ReadSearch {
        revisions: search::ProviderId::ALL
          .into_iter()
          .map(|provider| (provider, 0))
          .collect(),
        sources,
      },
    );
    assert!(matches!(
      search.effects.as_slice(),
      [
        MenuEffect::Find(search::Ticket {
          source: search::ProviderId::Settings,
          ..
        }),
        MenuEffect::Find(search::Ticket {
          source: search::ProviderId::Paths,
          ..
        })
      ]
    ));

    let spot = Spot {
      pane: 0,
      row: 0,
      column: 0,
    };
    let Ok(placing) = Menu::initial_transition(&For::Placing(spot), None);
    let Ok(placement_query) = Menu::transition(placing.state, Request::Typed("sound".to_owned()));
    let Ok(placement_read) = Menu::transition(
      placement_query.state,
      Request::ReadSearch {
        revisions: search::ProviderId::ALL
          .into_iter()
          .map(|provider| (provider, 0))
          .collect(),
        sources,
      },
    );
    assert!(placement_read.effects.is_empty());
  }

  #[test]
  fn repeated_searches_only_schedule_new_path_revisions() {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let Ok(typed) = Menu::transition(initial.state, Request::Typed("sound".to_owned()));
    let read = |path_revision: Option<u64>| Request::ReadSearch {
      revisions: std::iter::once((search::ProviderId::Settings, 0))
        .chain(path_revision.map(|revision| (search::ProviderId::Paths, revision)))
        .collect(),
      sources: Sources::default(),
    };
    let Ok(settings) = Menu::transition(typed.state, read(None));
    assert!(matches!(
      settings.effects.as_slice(),
      [MenuEffect::Find(search::Ticket {
        source: search::ProviderId::Settings,
        ..
      })]
    ));
    let Ok(paths) = Menu::transition(settings.state, read(Some(1)));
    assert!(matches!(
      paths.effects.as_slice(),
      [MenuEffect::Find(search::Ticket {
        source: search::ProviderId::Paths,
        ..
      })]
    ));
    let Ok(repeated) = Menu::transition(paths.state, read(Some(1)));
    assert!(repeated.effects.is_empty());
    let Ok(revised) = Menu::transition(repeated.state, read(Some(2)));
    assert!(matches!(
      revised.effects.as_slice(),
      [MenuEffect::Find(search::Ticket {
        source: search::ProviderId::Paths,
        ..
      })]
    ));
  }

  #[test]
  fn excluded_sources_emit_no_search_effects_or_web_rows() {
    let Ok(sources) = Sources::default().with(Source::Settings, State::Excluded);
    let Ok(no_files) = sources.with(Source::Files, State::Excluded);
    let Ok(no_web) = no_files.with(Source::Web, State::Excluded);
    let Ok(opening) = Menu::initial_transition(&For::Opening, None);
    let Ok(typed) = Menu::transition(opening.state, Request::Typed("sound".to_owned()));
    let Ok(folders) = Menu::transition(
      typed.state,
      Request::ReadSearch {
        revisions: search::ProviderId::ALL
          .into_iter()
          .map(|provider| (provider, 0))
          .collect(),
        sources: no_web,
      },
    );

    assert!(matches!(
      folders.effects.as_slice(),
      [MenuEffect::Find(search::Ticket {
        source: search::ProviderId::Paths,
        ..
      })]
    ));

    let Ok(no_local_search) = no_web.with(Source::Folders, State::Excluded);
    let Ok(excluded) = Menu::transition(
      folders.state,
      Request::ReadSearch {
        revisions: search::ProviderId::ALL
          .into_iter()
          .map(|provider| (provider, 0))
          .collect(),
        sources: no_local_search,
      },
    );
    let Ok(rows) = excluded.state.query_rows(Vec::new());

    assert!(excluded.effects.is_empty());
    assert!(matches!(rows.as_slice(), [row] if row.says == "No results"));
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
  fn disposable_launch_preserves_arguments_and_rejects_relative_paths() {
    assert_eq!(
      disposable_program("editor --new 'two words'"),
      Ok(Some(
        ["/usr/bin/editor", "--new", "two words"]
          .map(String::from)
          .to_vec()
      ))
    );
    assert_eq!(disposable_program("./relative"), Ok(None));
    assert_eq!(disposable_program(""), Ok(None));
    assert_eq!(disposable_program("--help"), Ok(None));
    assert_eq!(asked_for(&["--disposable".to_owned()]), Ok(For::Disposable));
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
