//! A native Console window for finding and managing packages.

#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
mod catalogue;
mod detail_view;
mod footprint;
mod installation;
mod maintenance;
mod packages;
mod search;
mod view;

use console_core_computer_concepts::Equality;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::io;
use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::time::Instant;

use catalogue::{Package, Source};
use console_concurrency::{HostWorkers, WorkQueue, Workers};
use console_core_external_programs::Installed;
use console_core_geometry::{Containment, Point, Size};
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::toward_zero_i32;
use console_core_state_machine::{Machine, SingleEffectMachine};
use console_core_time::{Duration, MonotonicClock};
use console_input_text::{InputDeletion, TextField, Typed};
use console_package_manager::catalogue::{Catalogue, LocalPackages, Manager, Matches};
use console_package_manager::user::Profile;
use console_panel_user_interface::canvas::{Area, AreaLayout, FocusDirection};
use console_panel_user_interface::field::menu::{self, FieldMenu};
use console_panel_user_interface::keys::{
  Driving, Meaning, Navigation, NavigationEffect, NavigationInput, NavigationKeys, TabMotion,
};
use console_panel_user_interface::scrolling::{self, LogicalPixels};
use console_panel_user_interface::strip::{self, Stop};
use console_panel_user_interface::ui::list::scrollbar::Grab;
use console_panel_user_interface::ui::surface::{
  Closed, Composition, Hover, InputContent, KeyPress, KeyPressKind, KeyboardFocus, Keysym,
  PhysicalKeyPress, PointerEvent, RepaintHover, Scale, Surface, Surrounding, TextInputChange,
  TextInputState, Window,
};
use console_waiting::clock::SystemMonotonicClock;
use detail_view::DetailView;
use maintenance::{Change, InventoryRead, Maintenance, Operation, PackageChange};
use packages::{Local, sources};
use view::{Frame, Theme};

const APP_ID: &str = "console-application-software-store";
const TITLE: &str = "Console Store";
const WINDOW: Size<u32> = Size {
  width: 1080,
  height: 740,
};
const DEBOUNCE: Duration = Duration::from_millis(300);
const UI_WAIT: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
  Browse,
  Installed,
}

impl Page {
  fn index(self) -> Result<u32, Infallible> {
    Ok(match self {
      Self::Browse => 0,
      Self::Installed => 1,
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
  Page(Page),
  SelectTab(u32),
  PreviousTab,
  NextTab,
  Search,
  ClearSearch,
  Details(u32),
  Back,
  DismissDetails,
  Install,
  Open,
  Remove,
  ConfirmRemove,
  SearchDetails,
  RetrySearch,
  Refresh,
  Close,
}

#[derive(Clone, Debug)]
enum DetailPage {
  Package(Package),
  Remove(Local),
  Error { summary: String, text: String },
}

impl DetailPage {
  fn title(&self) -> Result<&str, Infallible> {
    Ok(match self {
      Self::Package(package) => &package.title,
      Self::Remove(local) => &local.package.title,
      Self::Error { summary, .. } => summary,
    })
  }
}

struct Notice {
  title: String,
  detail: Option<String>,
  error: Option<String>,
}

enum FailureSource {
  Application,
  PackageManager,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileAvailability {
  Ready,
  Unavailable,
}

enum Availability {
  Ready,
  Busy,
  Absent,
}

struct ChangeFeedback {
  source: Source,
  status: ChangeStatus,
}

enum ChangeStatus {
  Synchronizing(Operation),
  Failed(Notice),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchStatus {
  Idle,
  Opening,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchStatus {
  Searching,
  Ready,
}

enum BrowseCatalogue {
  Unread,
  Reading,
  Ready,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Editing {
  Updated,
  Unchanged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowFlow {
  Stay,
  ShowDetails,
  Close,
}

enum Reply {
  Search(Manager, search::SearchId, io::Result<Matches>),
  BrowseCatalogue(io::Result<console_package_manager::catalogue::Available>),
  Maintenance(Box<maintenance::Request>),
  Footprint(footprint::Ticket, io::Result<Option<String>>),
  Open(io::Result<()>),
}

type ReplyWork = Box<dyn FnOnce() -> Reply + Send>;

#[cfg(not(test))]
type StoreNotifications = console_notifications_client::LocalNotifications;
#[cfg(test)]
type StoreNotifications = console_notifications_client::saying::RecordedNotifications;

fn notify(
  delivery: &mut StoreNotifications,
  summary: &str,
  body: Option<&str>,
) -> Result<(), Infallible> {
  let effect = console_notifications_client::notify(
    console_notifications_client::Application(TITLE),
    summary,
    body,
  );
  let Ok(()) = console_notifications_client::saying::Effect::run(effect, delivery);
  Ok(())
}

struct Shop {
  notifications: StoreNotifications,
  clock: &'static (dyn MonotonicClock<Instant = Instant> + Sync),
  page: Page,
  query: TextField,
  preedit: Option<Composition>,
  search: search::Schedule,
  search_problem: Option<Notice>,
  suggestions: Vec<Package>,
  results: BTreeMap<Manager, Matches>,
  catalogue: Catalogue,
  browse_catalogue: BrowseCatalogue,
  cached_results: Matches,
  pacman_changes: Installed,
  terminal: Installed,
  installed: Vec<Local>,
  profile: Profile,
  profile_available: ProfileAvailability,
  maintenance: maintenance::State,
  change_feedback: Option<ChangeFeedback>,
  launching: LaunchStatus,
  nix_available: Installed,
  scroll: ScrollPositions,
  wheel: scrolling::Position,
  focus: Option<Action>,
  navigation: Navigation,
  hover: Hover<(Area, Action)>,
  detail: Option<DetailPage>,
  footprint: footprint::State,
  workers: Option<WorkQueue<ReplyWork>>,
  replies: Receiver<Reply>,
}

#[derive(Default)]
struct ScrollPositions {
  browse: i32,
  installed: i32,
  search: i32,
  installed_search: i32,
}

impl ScrollPositions {
  fn current(&mut self, page: view::PageView) -> Result<&mut i32, Infallible> {
    Ok(match page {
      view::PageView::Browse => &mut self.browse,
      view::PageView::Installed => &mut self.installed,
      view::PageView::Search => &mut self.search,
      view::PageView::InstalledSearch => &mut self.installed_search,
    })
  }
}

impl Shop {
  #[must_use = "this effect does nothing until it is run"]
  fn new<Dependency: Workers<StartError = io::Error>>(
    clock: &'static (dyn MonotonicClock<Instant = Instant> + Sync),
  ) -> impl console_core_time::Effect<Self, io::Error, Dependency> {
    move |workers: &mut Dependency| Self::open(clock, workers)
  }

  fn open(
    clock: &'static (dyn MonotonicClock<Instant = Instant> + Sync),
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<Self> {
    let (send, replies) = mpsc::sync_channel(4);
    let width = match NonZeroU32::new(4) {
      ::core::option::Option::Some(option_value) => option_value,
      ::core::option::Option::None => NonZeroU32::MIN,
    };
    let capacity = match NonZeroU32::new(16) {
      ::core::option::Option::Some(option_value) => option_value,
      ::core::option::Option::None => NonZeroU32::MIN,
    };
    let worker_queue = console_concurrency::Effect::run(
      WorkQueue::start(
        "software store",
        width,
        capacity,
        move |work: ReplyWork| match send.send(work()) {
          Ok(()) => {}
          Err(_window_closed) => {
            console_core_logging::debug!(
              "software store worker finished after the window closed"
            );
          }
        },
      ),
      workers,
    )?;
    let profile = packages::LocalPlaces::run(packages::profile())?;
    let Ok(nix_available) = LocalPackages::run(Manager::Nix.availability());
    let Ok(catalogue) = LocalPackages::run(Catalogue::detecting());
    let Ok(pacman_changes) = console_package_manager::system::LocalPacman::run(
      console_package_manager::system::applications::can_change(),
    );
    let Ok(terminal) = packages::LocalPrograms::run(packages::has(
      console_core_external_programs::Program::Alacritty,
    ));
    let mut shop = Self {
      notifications: StoreNotifications::default(),
      clock,
      page: Page::Browse,
      query: TextField::default(),
      preedit: None,
      search: search::Schedule::default(),
      search_problem: None,
      suggestions: Vec::new(),
      results: BTreeMap::new(),
      catalogue,
      browse_catalogue: BrowseCatalogue::Unread,
      cached_results: Matches::default(),
      pacman_changes,
      terminal,
      installed: Vec::new(),
      profile,
      profile_available: ProfileAvailability::Unavailable,
      maintenance: maintenance::State::default(),
      change_feedback: None,
      launching: LaunchStatus::Idle,
      nix_available,
      scroll: ScrollPositions::default(),
      wheel: scrolling::Position::default(),
      focus: None,
      navigation: Navigation::Ready,
      hover: Hover::default(),
      detail: None,
      footprint: footprint::State::default(),
      workers: Some(worker_queue),
      replies,
    };
    let Ok(()) = shop.maintain(maintenance::Request::Refresh);
    Ok(shop)
  }

  #[must_use]
  fn query(&self) -> core::result::Result<&str, core::convert::Infallible> {
    let Ok(text) = self.query.text();

    Ok(text)
  }

  #[must_use]
  fn searching(&self) -> Result<SearchStatus, Infallible> {
    match (self.page, &self.browse_catalogue) {
      (Page::Browse, BrowseCatalogue::Reading) => Ok(SearchStatus::Searching),
      (Page::Browse, BrowseCatalogue::Unread | BrowseCatalogue::Ready) => {
        let Ok(status) = self.search.status();
        Ok(status)
      }
      (Page::Installed, _) => Ok(SearchStatus::Ready),
    }
  }

  #[must_use]
  fn rows(&self) -> core::result::Result<Vec<Package>, core::convert::Infallible> {
    let Ok(query) = self.query();

    match (self.page, query.trim()) {
      (Page::Browse, "") => catalogue::featured(),
      (Page::Browse, _) => self.results_for_view(),
      (Page::Installed, search) => {
        let terms: Vec<_> = search.split_whitespace().map(str::to_lowercase).collect();
        Ok(
          self
            .installed
            .iter()
            .flat_map(|entry| {
              let Ok(selected) = catalogue::matching(&entry.package, &terms);
              selected
            })
            .cloned()
            .collect(),
        )
      }
    }
  }

  fn results_for_view(&self) -> Result<Vec<Package>, Infallible> {
    let remote = self
      .results
      .values()
      .flat_map(|result| &result.packages)
      .reject(|package| {
        let Ok(included) = self.catalogue.includes(package);

        included.is_none()
      });
    let mut packages: Vec<_> = self
      .cached_results
      .packages
      .iter()
      .chain(remote)
      .cloned()
      .map(|raw| {
        let Ok(package) = catalogue::present(raw);

        package
      })
      .collect();
    let present: BTreeSet<_> = packages.iter().map(|package| &package.source).collect();
    let suggestions: Vec<_> = self
      .suggestions
      .iter()
      .reject(|suggestion| present.contains(&suggestion.source))
      .cloned()
      .collect();
    packages.extend(suggestions);

    Ok(packages)
  }

  fn match_count(&self) -> Result<u32, Infallible> {
    Ok(
      self
        .results
        .values()
        .fold(self.cached_results.total, |total, result| {
          total.within_limits_add(result.total)
        }),
    )
  }

  #[must_use]
  fn local(
    &self,
    package: &Package,
  ) -> core::result::Result<Option<&Local>, core::convert::Infallible> {
    Ok(
      self
        .installed
        .iter()
        .find(|row| match (&package.source, &row.package.source) {
          (Source::Aur(requested), Source::Pacman(installed)) => requested == installed,
          (requested, installed) => requested == installed,
        }),
    )
  }

  fn can_change(&self, source: &Source) -> Result<Availability, Infallible> {
    let Ok(pending) = self.maintenance.pending();
    let synchronizing = matches!(
      &self.change_feedback,
      Some(ChangeFeedback { source: changing, status: ChangeStatus::Synchronizing(_) })
        if changing == source
    );

    match (pending, synchronizing) {
      (None, false) => {}
      (Some(_), _) | (None, true) => return Ok(Availability::Busy),
    }

    self.can_change_supported(source)
  }

  fn can_change_supported(&self, source: &Source) -> Result<Availability, Infallible> {
    let supported = match source {
      Source::Nix(_) => self.nix_available,
      Source::Pacman(_) => self.pacman_changes,
      Source::Aur(_) => self.terminal,
      Source::Flatpak(_) | Source::Mise { .. } => Installed::Yes,
    };

    Self::can_change_with_supported(supported)
  }

  fn can_change_with_supported(supported: Installed) -> Result<Availability, Infallible> {
    Ok(match supported {
      Installed::Yes => Availability::Ready,
      Installed::No => Availability::Absent,
    })
  }

  fn edit_query(&mut self) -> Result<(), Infallible> {
    self.wheel = scrolling::Position::default();

    match self.page {
      Page::Installed => {
        self.scroll.installed_search = 0;
        return Ok(());
      }
      Page::Browse => self.scroll.search = 0,
    }

    self.search_problem = None;
    self.results.clear();
    let Ok(()) = self.match_catalogue();

    let Ok(written) = self.query();
    let query = written.split_whitespace().collect::<Vec<_>>().join(" ");
    let (features, managers) = match query.as_str() {
      "" => (Vec::new(), BTreeSet::new()),
      pattern => {
        let Ok(()) = self.load_browse_catalogue();
        let Ok(features) = catalogue::suggested(pattern);
        let Ok(managers) = self.catalogue.remote_managers();
        (features, managers.collect())
      }
    };
    self.suggestions = features;
    let Ok(now) = self.clock.now();
    let Ok(_) = self.search_event(search::Request::Edit {
      query,
      managers,
      now,
    });
    Ok(())
  }

  fn match_catalogue(&mut self) -> Result<(), Infallible> {
    match self.page {
      Page::Browse => {
        let Ok(query) = self.query();
        let Ok(matches) = self.catalogue.cached_matches(query.trim(), None);
        self.cached_results = matches;
      }
      Page::Installed => {}
    }

    Ok(())
  }

  fn clear_query(&mut self) -> core::result::Result<(), core::convert::Infallible> {
    {
      self.query = TextField::default();
      self.preedit = None;
      let Ok(()) = self.edit_query();
    };

    Ok(())
  }

  fn load_browse_catalogue(&mut self) -> Result<(), Infallible> {
    match self.browse_catalogue {
      BrowseCatalogue::Unread => {}
      BrowseCatalogue::Reading | BrowseCatalogue::Ready => return Ok(()),
    }

    let submitted = self.submit(
      || {
        let Ok(available) =
          LocalPackages::run(console_package_manager::catalogue::Available::read());
        Reply::BrowseCatalogue(Ok(available))
      },
      |fault| Reply::BrowseCatalogue(Err(fault)),
    );

    match submitted {
      Ok(()) => {
        self.browse_catalogue = BrowseCatalogue::Reading;
        Ok(())
      }
      Err(fault) => self.receive(Reply::BrowseCatalogue(Err(fault))),
    }
  }

  #[must_use]
  fn failure(
    &mut self,
    title: String,
    fault: &io::Error,
    source: FailureSource,
  ) -> core::result::Result<Notice, core::convert::Infallible> {
    let message = fault.to_string();
    console_core_logging::warn!("console-application-software-store: {title} {message}");
    let detail = match source {
      FailureSource::Application => None,
      FailureSource::PackageManager => {
        let Ok(detail) = packages::problem(fault);
        detail.map(str::to_owned)
      }
    };
    let body = match detail.as_deref() {
      Some(explanation) => format!("{explanation}\n{message}"),
      None => message.clone(),
    };
    let Ok(()) = notify(&mut self.notifications, &title, Some(&body));

    Ok(Notice {
      title,
      detail,
      error: Some(message),
    })
  }

  fn maintain(&mut self, request: maintenance::Request) -> Result<(), Infallible> {
    let handled = iterate((self, request), |(shop, next_request)| {
      let Ok(turn) = Maintenance::transition(std::mem::take(&mut shop.maintenance), next_request);
      shop.maintenance = turn.state;
      let mut failure = None;

      for effect in turn.effects {
        let Ok(next) = shop.maintenance_effect(effect);

        match next {
          Some(failed) => failure = Some(failed),
          None => {}
        }
      }

      Ok(match failure {
        Some(failed) => Step::Again((shop, failed)),
        None => Step::Halt(()),
      })
    });

    Self::maintain_with_handled(handled)
  }

  fn maintain_with_handled(
    handled: core::result::Result<(), console_core_iteration::Endless>,
  ) -> Result<(), Infallible> {
    match handled {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("Console Store could not apply a worker reply: {fault:?}")
      }
    }

    Ok(())
  }

  fn maintenance_effect(
    &mut self,
    effect: maintenance::Effect,
  ) -> Result<Option<maintenance::Request>, Infallible> {
    use maintenance::{Effect, Failure, Request};

    Ok(match effect {
      Effect::Read(ticket) => {
        let profile = self.profile.clone();
        let started = self.submit(
          move || {
            let Ok(inventory) = LocalPackages::run(sources::inventory(&profile));
            Reply::Maintenance(Box::new(Request::ReadFinished(ticket, Ok(inventory))))
          },
          move |fault| Reply::Maintenance(Box::new(Request::ReadFinished(ticket, Err(fault)))),
        );

        match started {
          Ok(()) => None,
          Err(fault) => Some(Request::ReadFinished(ticket, Err(fault))),
        }
      }
      Effect::Change(ticket, change) => {
        self.change_feedback = None;
        let profile = self.profile.clone();
        let started = self.submit(
          move || {
            let outcome = match change {
              Change::Install(package) => installation::schedule(&package),
              Change::Remove(package) => LocalPackages::run(package.remove(&profile)),
            };
            Reply::Maintenance(Box::new(Request::ChangeFinished(
              ticket,
              outcome.map_err(Failure::Command),
            )))
          },
          move |fault| {
            Reply::Maintenance(Box::new(Request::ChangeFinished(
              ticket,
              Err(Failure::Start(fault)),
            )))
          },
        );

        match started {
          Ok(()) => None,
          Err(fault) => Some(Request::ChangeFinished(ticket, Err(Failure::Start(fault)))),
        }
      }
      Effect::PresentInventory(Ok(inventory)) => {
        let Ok(()) = self.update_profile(inventory);
        None
      }
      Effect::PresentInventory(Err(fault)) => {
        let Ok(_notice) = self.failure(
          String::from("Reading installed packages could not start."),
          &fault,
          FailureSource::Application,
        );
        let Ok(()) = self.inventory_finished();
        None
      }
      Effect::PresentChange(pending, result) => {
        let Ok(()) = self.changed_package(pending, result);
        None
      }
    })
  }

  fn inventory_finished(&mut self) -> Result<(), Infallible> {
    match self
      .change_feedback
      .as_ref()
      .map(|feedback| &feedback.status)
    {
      Some(ChangeStatus::Synchronizing(_)) => self.change_feedback = None,
      Some(ChangeStatus::Failed(_)) | None => {}
    }

    Ok(())
  }

  fn update_profile(&mut self, inventory: sources::Inventory) -> Result<(), Infallible> {
    let Ok(previous) = self.catalogue.remote_managers();
    let known: BTreeSet<_> = previous.collect();
    self.nix_available = inventory.nix;
    self.pacman_changes = inventory.pacman_changes;
    self.terminal = inventory.terminal;
    let Ok(()) = self.catalogue.update_installed(inventory.catalogue);

    self
      .installed
      .retain(|local| matches!(&local.package.source, Source::Nix(_)));

    match inventory.profile {
      Ok(rows) => {
        self.profile_available = ProfileAvailability::Ready;
        self.installed = rows;
      }
      Err(fault) => {
        self.profile_available = ProfileAvailability::Unavailable;
        let Ok(_notice) = self.failure(
          String::from("Installed packages could not be read."),
          &fault,
          FailureSource::PackageManager,
        );
      }
    }

    self
      .installed
      .extend(self.catalogue.installed.iter().map(|registered| {
        let Ok(local) = Local::packaged(registered.package.clone(), registered.launcher.clone());

        local
      }));
    self
      .installed
      .sort_by_cached_key(|local| local.package.title.to_lowercase());
    let Ok(()) = self.match_catalogue();
    let Ok(current) = self.catalogue.remote_managers();
    let active: BTreeSet<_> = current.collect();
    self.results.retain(|manager, _| active.contains(manager));
    let added = active.difference(&known).copied().collect();
    let Ok(now) = self.clock.now();
    let Ok(_) = self.search_event(search::Request::Sources { active, added, now });

    let Ok(()) = self.inventory_finished();
    self.refresh_footprint()
  }

  fn advance(&mut self) -> Result<Editing, Infallible> {
    let Ok(now) = self.clock.now();
    let Ok(mut changed) = self.search_event(search::Request::Poll(now));

    for _ in 0..4 {
      let reply = match self.replies.try_recv() {
        Ok(reply) => reply,
        Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
      };
      let Ok(()) = self.receive(reply);
      changed = Editing::Updated;
    }

    Ok(changed)
  }

  fn search_event(&mut self, event: search::Request) -> Result<Editing, Infallible> {
    let Ok(turn) = search::Search::transition(std::mem::take(&mut self.search), event);
    self.search = turn.state;
    let changed = match turn.effects.as_slice() {
      [] => Editing::Unchanged,
      [_, ..] => Editing::Updated,
    };

    for effect in turn.effects {
      match effect {
        search::Effect::Query { manager, id, query } => {
          let Ok(()) = self.request_search(manager, id, query);
        }
        search::Effect::Present { manager, result } => {
          let Ok(()) = self.present_search(manager, result);
        }
      }
    }

    Ok(changed)
  }

  fn request_search(
    &mut self,
    manager: Manager,
    id: search::SearchId,
    query: String,
  ) -> Result<(), Infallible> {
    match self.submit(
      move || {
        Reply::Search(
          manager,
          id,
          LocalPackages::run(manager.search_remote(&query)),
        )
      },
      move |fault| Reply::Search(manager, id, Err(fault)),
    ) {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = self.complete_search(manager, id, Err(search::Failure::Launch(fault)));
      }
    }

    Ok(())
  }

  fn complete_search(
    &mut self,
    source: Manager,
    id: search::SearchId,
    outcome: Result<Matches, search::Failure>,
  ) -> Result<(), Infallible> {
    let Ok(now) = self.clock.now();
    let event = search::Request::Finished {
      manager: source,
      id,
      now,
      result: outcome,
    };
    let Ok(turn) = search::Search::transition(std::mem::take(&mut self.search), event);
    self.search = turn.state;

    for effect in turn.effects {
      match effect {
        search::Effect::Present {
          manager: completed_by,
          result: finished,
        } => {
          let Ok(()) = self.present_search(completed_by, finished);
        }
        search::Effect::Query { .. } => {
          console_core_logging::warn!("Store returned a search launch from a completion");
        }
      }
    }

    Ok(())
  }

  fn receive(&mut self, reply: Reply) -> Result<(), Infallible> {
    match reply {
      Reply::Search(manager, request, result) => {
        let Ok(now) = self.clock.now();
        let Ok(_) = self.search_event(search::Request::Finished {
          manager,
          id: request,
          now,
          result: result.map_err(search::Failure::Search),
        });
        Ok(())
      }
      Reply::BrowseCatalogue(Ok(available)) => {
        self.browse_catalogue = BrowseCatalogue::Ready;
        let Ok(()) = self.catalogue.set_available(available);

        match (self.page, self.focus) {
          (Page::Browse, Some(Action::Details(_))) => self.focus = None,
          (Page::Installed, _) | (Page::Browse, _) => {}
        }

        self.match_catalogue()
      }
      Reply::BrowseCatalogue(Err(fault)) => {
        self.browse_catalogue = BrowseCatalogue::Unread;
        let Ok(notice) = self.failure(
          String::from("Package catalogue could not be read."),
          &fault,
          FailureSource::Application,
        );
        self.search_problem = Some(notice);

        Ok(())
      }
      Reply::Maintenance(request) => self.maintain(*request),
      Reply::Footprint(ticket, result) => {
        let outcome = match result {
          Ok(value) => value,
          Err(fault) => {
            console_core_logging::debug!("Console Store could not read package size: {fault}");
            None
          }
        };
        self.footprint_event(footprint::Request::Finished(ticket, outcome))
      }
      Reply::Open(result) => {
        self.launching = LaunchStatus::Idle;

        match result {
          Ok(()) => {}
          Err(fault) => {
            let Ok(_notice) = self.failure(
              String::from("The application could not be opened."),
              &fault,
              FailureSource::Application,
            );
          }
        }

        Ok(())
      }
    }
  }

  fn changed_package(
    &mut self,
    pending: maintenance::Pending,
    result: Result<(), maintenance::Failure>,
  ) -> Result<(), Infallible> {
    let maintenance::Pending { package, operation } = pending;
    let name = package.title;
    let status = match result {
      Ok(()) => {
        let title = match operation {
          Operation::Install => format!("{name} is installed."),
          Operation::Remove => format!("{name} was removed."),
        };
        let Ok(()) = notify(&mut self.notifications, &title, None);
        ChangeStatus::Synchronizing(operation)
      }
      Err(failure) => {
        let (fault, origin) = match failure {
          maintenance::Failure::Start(fault) => (fault, FailureSource::Application),
          maintenance::Failure::Command(fault) => (fault, FailureSource::PackageManager),
        };

        match fault.kind().cmp(&io::ErrorKind::Interrupted) {
          ::core::cmp::Ordering::Equal => {
            console_core_logging::debug!("Store transaction canceled: {fault}");
            return Ok(());
          }
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
        }

        let title = match operation {
          Operation::Install => format!("{name} could not be installed."),
          Operation::Remove => format!("{name} could not be removed."),
        };
        let Ok(notice) = self.failure(title, &fault, origin);
        ChangeStatus::Failed(notice)
      }
    };
    self.change_feedback = Some(ChangeFeedback {
      source: package.source,
      status,
    });
    Ok(())
  }

  fn present_search(
    &mut self,
    manager: Manager,
    result: Result<Matches, search::Failure>,
  ) -> Result<(), Infallible> {
    match self.focus {
      Some(Action::Details(_)) => self.focus = None,
      Some(_) | None => {}
    }

    self.present_search_manager(manager, result)
  }

  fn present_search_manager(
    &mut self,
    manager: Manager,
    result: Result<Matches, search::Failure>,
  ) -> Result<(), Infallible> {
    match result {
      Ok(found) => {
        let _previous = self.results.insert(manager, found);
      }
      Err(failure) => {
        let Ok(source) = manager.label();
        let (suffix, fault, origin) = match failure {
          search::Failure::Launch(fault) => {
            ("could not start", fault, FailureSource::Application)
          }
          search::Failure::Search(fault) => ("failed", fault, FailureSource::PackageManager),
        };
        let Ok(notice) = self.failure(format!("{source} search {suffix}."), &fault, origin);
        self.search_problem = Some(notice);
      }
    }

    Ok(())
  }

  fn change(&mut self, change: Change) -> Result<(), Infallible> {
    let Ok(source) = change.source();
    let Ok(availability) = self.can_change(source);

    match availability {
      Availability::Ready => self.maintain(maintenance::Request::Apply(change)),
      Availability::Busy | Availability::Absent => Ok(()),
    }
  }

  fn selected_local(&self) -> Result<Option<Local>, Infallible> {
    Ok(match self.detail.as_ref() {
      Some(DetailPage::Package(package)) => {
        let Ok(local) = self.local(package);
        local.cloned()
      }
      Some(DetailPage::Remove(_) | DetailPage::Error { .. }) | None => None,
    })
  }

  fn launch(&mut self) -> Result<(), Infallible> {
    let Ok(selected) = self.selected_local();
    let local = match (self.launching, selected) {
      (LaunchStatus::Idle, Some(local)) => local,
      (LaunchStatus::Idle, None) | (LaunchStatus::Opening, _) => return Ok(()),
    };

    match self.submit(
      move || Reply::Open(packages::LocalPrograms::run(local.launch())),
      |fault| Reply::Open(Err(fault)),
    ) {
      Ok(()) => {
        self.launching = LaunchStatus::Opening;
      }
      Err(fault) => {
        let Ok(()) = self.receive(Reply::Open(Err(fault)));
      }
    }

    Ok(())
  }

  fn show(&mut self, detail: DetailPage) -> Result<(), Infallible> {
    self.detail = Some(detail);
    self.refresh_footprint()
  }

  fn dismiss_details(&mut self) -> Result<(), Infallible> {
    self.detail = None;
    self.refresh_footprint()
  }

  fn refresh_footprint(&mut self) -> Result<(), Infallible> {
    let selection = match self.detail.as_ref() {
      Some(DetailPage::Package(package)) => {
        let Ok(local) = self.local(package);
        let Ok(reading) = self.maintenance.reading();

        Some(
          match (local, &package.source, self.profile_available, reading) {
            (Some(installed), _, _, _) => {
              let Ok(query) = installed.footprint();
              query
            }
            (None, Source::Nix(_), ProfileAvailability::Unavailable, InventoryRead::Pending) => {
              return Ok(());
            }
            (None, _, _, _) => footprint::Query::Estimate(package.source.clone()),
          },
        )
      }
      Some(DetailPage::Remove(_)) => return Ok(()),
      Some(DetailPage::Error { .. }) | None => None,
    };
    self.footprint_event(footprint::Request::Select(selection))
  }

  fn footprint_event(&mut self, request: footprint::Request) -> Result<(), Infallible> {
    let Ok(effect) = footprint::Footprint::apply_to(&mut self.footprint, request);
    let footprint::Read { ticket, query } = match effect {
      Some(read) => read,
      None => return Ok(()),
    };

    match self.submit(
      move || Reply::Footprint(ticket, query.measure()),
      move |fault| Reply::Footprint(ticket, Err(fault)),
    ) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!(
          "Console Store could not start reading package size: {fault}"
        );
        let event = footprint::Request::Finished(ticket, None);
        let Ok(_finished) = footprint::Footprint::apply_to(&mut self.footprint, event);
      }
    }

    Ok(())
  }

  fn install_selected(&mut self) -> Result<(), Infallible> {
    let package = match self.detail.clone() {
      Some(DetailPage::Package(package)) => package,
      None | Some(DetailPage::Remove(_) | DetailPage::Error { .. }) => return Ok(()),
    };
    let Ok(local) = self.local(&package);
    let request = local.is_none().then_some(Change::Install(package));

    match request {
      Some(change) => self.change(change),
      None => Ok(()),
    }
  }

  fn confirm_removal(&mut self) -> Result<(), Infallible> {
    let Ok(selected) = self.selected_local();
    let local = match selected {
      Some(local) => local,
      None => return Ok(()),
    };
    let Ok(removable) = local.removable();

    match removable {
      packages::Removal::Optional => self.show(DetailPage::Remove(local)),
      packages::Removal::Required => Ok(()),
    }
  }

  fn remove_selected(&mut self) -> Result<(), Infallible> {
    let local = match self.detail.as_ref() {
      Some(DetailPage::Remove(local)) => local,
      None | Some(DetailPage::Package(_) | DetailPage::Error { .. }) => return Ok(()),
    };
    let Ok(availability) = self.can_change(&local.package.source);

    match availability {
      Availability::Ready => {
        let removal = local.clone();
        let Ok(()) = self.show(DetailPage::Package(removal.package.clone()));
        self.maintain(maintenance::Request::Apply(Change::Remove(removal)))
      }
      Availability::Busy | Availability::Absent => Ok(()),
    }
  }

  fn action(&mut self, action: Action) -> Result<WindowFlow, Infallible> {
    match action {
      Action::SelectTab(position) => {
        let Ok(()) = self.select_tab(position);
      }
      Action::PreviousTab => return self.step_tab(-1),
      Action::NextTab => return self.step_tab(1),
      Action::Page(page) => {
        let Ok(()) = self.show_page(page);
      }
      Action::Search => self.focus = Some(Action::Search),
      Action::ClearSearch => {
        let Ok(()) = self.clear_query();
        self.focus = Some(Action::Search);
      }
      Action::Details(index) => {
        let Ok(rows) = self.rows();

        let Ok(position) = console_core_number_conversion::index(index);

        match rows.into_iter().nth(position) {
          Some(package) => {
            self.focus = Some(action);
            let Ok(()) = self.show(DetailPage::Package(package));
            return Ok(WindowFlow::ShowDetails);
          }
          None => {}
        };
      }
      Action::Back => {
        let Ok(()) = match self.detail.take() {
          Some(DetailPage::Remove(local)) => self.show(DetailPage::Package(local.package)),
          None | Some(DetailPage::Package(_) | DetailPage::Error { .. }) => {
            self.dismiss_details()
          }
        };
      }
      Action::DismissDetails => {
        let Ok(()) = self.dismiss_details();
      }
      Action::Install => {
        let Ok(()) = self.install_selected();
      }
      Action::Open => {
        let Ok(()) = self.launch();
      }
      Action::Remove => {
        let Ok(()) = self.confirm_removal();
      }
      Action::ConfirmRemove => {
        let Ok(()) = self.remove_selected();
      }
      Action::SearchDetails => {
        let notice = self.search_problem.as_ref();

        let details = notice.and_then(|entry| {
          let text = entry.error.as_ref()?;
          Some(DetailPage::Error {
            summary: entry.title.clone(),
            text: text.clone(),
          })
        });

        match details {
          Some(detail) => {
            let Ok(()) = self.show(detail);
            return Ok(WindowFlow::ShowDetails);
          }
          None => {}
        }
      }
      Action::RetrySearch => {
        let Ok(()) = self.edit_query();
        let Ok(now) = self.clock.now();
        let Ok(_) = self.search_event(search::Request::Expedite(now));
      }
      Action::Refresh => {
        let Ok(refresh) = self.maintain(maintenance::Request::Refresh);

        refresh
      }
      Action::Close => {
        let Ok(pending) = self.maintenance.pending();
        return Ok(
          pending
            .as_ref()
            .map_or(WindowFlow::Close, |_| WindowFlow::Stay),
        );
      }
    }

    Ok(WindowFlow::Stay)
  }

  fn select_tab(&mut self, position: u32) -> Result<(), Infallible> {
    match position {
      0 => self.show_page(Page::Browse),
      1 => self.show_page(Page::Installed),
      2.. => Ok(()),
    }
  }

  fn show_page(&mut self, page: Page) -> Result<(), Infallible> {
    let Ok(()) = self.clear_query();
    self.page = page;
    self.focus = None;
    let Ok(_redrawn_for_page) = self.hover.observe(None);

    match page {
      Page::Browse => Ok(()),
      Page::Installed => self.maintain(maintenance::Request::Refresh),
    }
  }

  fn tab_stop(&self) -> Result<Stop, Infallible> {
    let Ok(current) = self.page.index();
    Ok(match Equality::from(self.focus == Some(Action::Close)) {
      Equality::Equal => Stop::Outside,
      Equality::Unequal => Stop::Tab(current),
    })
  }

  fn step_tab(&mut self, step: i32) -> Result<WindowFlow, Infallible> {
    let Ok(from) = self.tab_stop();
    let Ok(next) = strip::along(2, from, step);

    match next {
      Stop::Outside => {
        self.focus = Some(Action::Close);
        self.preedit = None;
        Ok(WindowFlow::Stay)
      }
      Stop::Tab(tab) => {
        match Equality::from(next == from) {
          Equality::Unequal => {
            let Ok(()) = self.select_tab(tab);
          }
          Equality::Equal => {}
        }

        Ok(WindowFlow::Stay)
      }
    }
  }

  fn keyboard(
    &mut self,
    press: PhysicalKeyPress,
    frame: &Frame,
  ) -> Result<WindowFlow, Infallible> {
    let KeyPress {
      key,
      modifiers,
      kind,
    } = press.translated;
    let control = modifiers & KeyPress::CONTROL;
    let Ok(slash) = console_panel_user_interface::field::FocusShortcut::slash(press.translated);
    let driving = match Equality::from(self.focus == Some(Action::Search)) {
      Equality::Equal => Driving::Search,
      Equality::Unequal => Driving::Panel,
    };

    match (key, control, driving, slash) {
      (_, _, Driving::Panel, Some(())) | (Keysym::k | Keysym::f, KeyPress::CONTROL, _, _) => {
        return self.action(Action::Search);
      }
      (Keysym::u, KeyPress::CONTROL, Driving::Search, _) => {
        return self.action(Action::ClearSearch);
      }
      (Keysym::Tab | Keysym::ISO_Left_Tab, _, _, _) => {
        let Ok(direction) = tab_direction(key, modifiers);
        let Ok(tab) = frame.canvas.targets.tab(self.focus, direction);
        self.focus = tab;
        return Ok(WindowFlow::Stay);
      }
      _ => {}
    }

    let Ok(transition) = NavigationKeys::handle(
      self.navigation,
      NavigationInput::Press {
        key: press,
        driving,
      },
    );
    self.navigation = transition.state;
    let meaning = match transition.effect {
      Some(NavigationEffect::Apply(meaning)) => meaning,
      Some(NavigationEffect::Tab(motion)) => return self.switch_tab(motion),
      None => return Ok(WindowFlow::Stay),
    };

    match meaning {
      Meaning::Abandon => {
        match (kind, driving) {
          (KeyPressKind::Initial, Driving::Search) => {
            self.focus = None;
            self.preedit = None;
          }
          _ => {}
        }

        return Ok(WindowFlow::Stay);
      }
      Meaning::Close => return self.backspace(),
      Meaning::Tab(step) => return self.step_tab(step),
      Meaning::Step(step) => {
        let Ok(()) = self.step_row(step, frame);
        return Ok(WindowFlow::Stay);
      }
      Meaning::Nudge(_) => return Ok(WindowFlow::Stay),
      Meaning::Choose => return self.choose(frame),
      Meaning::None | Meaning::More => {}
    }

    let Ok(()) = self.type_search(press.translated);
    Ok(WindowFlow::Stay)
  }

  fn switch_tab(&mut self, motion: TabMotion) -> Result<WindowFlow, Infallible> {
    let Ok(from) = self.tab_stop();
    let Ok(next) = strip::switched(2, from, motion);

    match next {
      Some(tab) => {
        let Ok(()) = self.select_tab(tab);
      }
      None => {}
    }

    Ok(WindowFlow::Stay)
  }

  fn walk_controls(&mut self, step: i32, frame: &Frame) -> Result<(), Infallible> {
    let direction = match ::core::cmp::PartialOrd::partial_cmp(&(step), &(0)) {
      Some(::core::cmp::Ordering::Less) => FocusDirection::Previous,
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        FocusDirection::Next
      }
    };
    let Ok(target) = frame.canvas.targets.tab(self.focus, direction);
    self.focus = target;
    Ok(())
  }

  fn step_row(&mut self, step: i32, frame: &Frame) -> Result<(), Infallible> {
    let first = match frame.entries.first() {
      Some(first) => first,
      None => return self.walk_controls(step, frame),
    };
    let current = (0_i32..)
      .zip(&frame.entries)
      .find_map(|(row, (action, _))| (Some(*action) == self.focus).then_some(row));
    let entry = match current {
      Some(row) => {
        let Ok(last) = console_core_number_conversion::fitted::<_, i32>(
          frame.entries.len().within_limits_subtract(1),
        );
        let Ok(next) = console_core_number_conversion::fitted::<_, u32>(
          row.within_limits_add(step).clamp(0, last),
        );
        let Ok(index) = console_core_number_conversion::index(next);

        match frame.entries.get(index) {
          Some(entry) => entry,
          None => first,
        }
      }
      None => first,
    };
    self.step_row_scroll_by(frame, entry)
  }

  fn step_row_scroll_by(
    &mut self,
    frame: &Frame,
    entry: &(Action, console_core_geometry::Rectangle<i32>),
  ) -> Result<(), Infallible> {
    let (action, area) = *entry;
    self.preedit = None;
    let Ok(bottom) = area.bottom();
    let Ok(view_bottom) = frame.scroll_area.bottom();
    let needed = match area.origin.y.cmp(&frame.scroll_area.origin.y) {
      Ordering::Less => area
        .origin
        .y
        .within_limits_subtract(frame.scroll_area.origin.y),
      Ordering::Equal | Ordering::Greater => bottom.within_limits_subtract(view_bottom).max(0),
    };
    self.focus = Some(action);
    self.scroll_by(needed, frame)
  }

  fn choose(&mut self, frame: &Frame) -> Result<WindowFlow, Infallible> {
    match self.focus {
      Some(Action::Search) => {
        let Ok(now) = self.clock.now();
        let Ok(_) = self.search_event(search::Request::Expedite(now));
        let Ok(()) = self.step_row(1, frame);
        Ok(WindowFlow::Stay)
      }
      Some(action) => self.action(action),
      None => {
        let Ok(()) = self.step_row(1, frame);
        Ok(WindowFlow::Stay)
      }
    }
  }

  fn backspace(&mut self) -> Result<WindowFlow, Infallible> {
    let Ok(query) = self.query();

    match query {
      "" => self.action(Action::Close),
      _ => {
        let Ok(()) = self.clear_query();
        self.focus = None;
        Ok(WindowFlow::Stay)
      }
    }
  }

  fn type_search(&mut self, press: KeyPress) -> Result<(), Infallible> {
    const COMMAND_MODIFIERS: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);

    match (press.modifiers & COMMAND_MODIFIERS, press.key) {
      (0, _) | (KeyPress::CONTROL, Keysym::BackSpace) => {}
      _ => return Ok(()),
    }

    let Ok(letter) = press.key.char();

    match (self.focus, letter.reject(|value| value.is_control())) {
      (Some(Action::Search), _) | (_, Some(_)) => self.focus = Some(Action::Search),
      (_, None) => return Ok(()),
    }

    let Ok(typed) = self.query.typed_press(press);

    self.type_search_with_typed(typed)
  }

  fn type_search_with_typed(&mut self, typed: Typed) -> Result<(), Infallible> {
    match typed {
      Typed::Edited => self.edit_query(),
      Typed::Moved | Typed::None => Ok(()),
    }
  }

  fn input(
    &mut self,
    change: TextInputChange,
  ) -> core::result::Result<(), core::convert::Infallible> {
    {
      match Equality::from(self.focus == Some(Action::Search)) {
        Equality::Unequal => {
          return Ok(());
        }
        Equality::Equal => {}
      }

      self.preedit = change.preedit;
      let Ok(typed) = self.query.apply_input(
        InputDeletion {
          before: change.delete_before,
          after: change.delete_after,
        },
        match change.commit.as_deref() {
          Some(present) => present,
          None => "",
        },
      );

      match typed {
        Typed::Edited => {
          let Ok(()) = self.edit_query();
        }
        Typed::Moved | Typed::None => {}
      }
    };

    Ok(())
  }

  fn scroll_by(
    &mut self,
    by: i32,
    frame: &Frame,
  ) -> core::result::Result<(), core::convert::Infallible> {
    let Ok(page) = view::PageView::current(self);
    let Ok(scroll) = self.scroll.current(page);
    let next = scroll.within_limits_add(by);
    self.scroll_to(next, frame)
  }

  fn scroll_to(&mut self, position: i32, frame: &Frame) -> Result<(), Infallible> {
    let Ok(page) = view::PageView::current(self);
    let Ok(scroll) = self.scroll.current(page);
    *scroll = position.clamp(0, frame.canvas.max_scroll);
    self.wheel = scrolling::Position::default();

    Ok(())
  }

  fn scroll_position(&self) -> Result<i32, Infallible> {
    let Ok(page) = view::PageView::current(self);

    Ok(match page {
      view::PageView::Browse => self.scroll.browse,
      view::PageView::Installed => self.scroll.installed,
      view::PageView::Search => self.scroll.search,
      view::PageView::InstalledSearch => self.scroll.installed_search,
    })
  }

  fn fit_scroll(&mut self, maximum: i32) -> Result<Editing, Infallible> {
    let Ok(page) = view::PageView::current(self);
    let Ok(scroll) = self.scroll.current(page);
    let limit = maximum.max(0);

    Ok(match (*scroll).cmp(&limit) {
      Ordering::Greater => {
        *scroll = limit;
        Editing::Updated
      }
      Ordering::Less | Ordering::Equal => Editing::Unchanged,
    })
  }

  fn wheel(&mut self, by: LogicalPixels, limit: i32) -> Result<Editing, Infallible> {
    let Ok(page) = view::PageView::current(self);
    let Ok(scroll) = self.scroll.current(page);
    let Ok(turn) = scrolling::Wheel::handle(
      self.wheel,
      scrolling::Motion {
        at: *scroll,
        by,
        limit,
      },
    );
    self.wheel = turn.state;

    Ok(match turn.effect {
      Some(scrolling::ScrollTo(next)) => {
        *scroll = next;
        Editing::Updated
      }
      None => Editing::Unchanged,
    })
  }

  #[must_use]
  fn input_state(
    &self,
    frame: &Frame,
  ) -> core::result::Result<Option<TextInputState>, core::convert::Infallible> {
    match Equality::from(self.focus == Some(Action::Search)) {
      Equality::Unequal => {
        return Ok(None);
      }
      Equality::Equal => {}
    }

    let Ok(before) = self.query.before_caret();
    let cursor = match u32::try_from(before.len()) {
      Ok(offset) => offset,
      Err(_offset_out_of_range) => u32::MAX,
    };
    let Ok(query) = self.query();

    Ok(Some(TextInputState {
      cursor: frame.caret,
      identity: 1,
      content: InputContent::Plain(Some(Surrounding {
        text: query.to_owned(),
        cursor,
      })),
    }))
  }
}

fn tab_direction(key: Keysym, modifiers: u32) -> Result<FocusDirection, Infallible> {
  Ok(match (key, modifiers & 1) {
    (Keysym::ISO_Left_Tab, _) | (_, 1) => FocusDirection::Previous,
    (_, _) => FocusDirection::Next,
  })
}

impl Shop {
  fn submit(
    &self,
    work: impl FnOnce() -> Reply + Send + 'static,
    failed: impl FnOnce(io::Error) -> Reply + Send + 'static,
  ) -> io::Result<()> {
    let queue = self.workers.as_ref().ok_or(io::ErrorKind::BrokenPipe)?;
    let guarded: ReplyWork =
      Box::new(
        move || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
          Ok(reply) => reply,
          Err(panic) => {
            let fault = console_program_lifetime::Defect::Panic(panic);
            failed(io::Error::other(format!("software store worker {fault}")))
          }
        },
      );
    queue.try_submit(guarded).map_err(|fault| match fault {
      TrySendError::Full(_) => io::Error::from(io::ErrorKind::WouldBlock),
      TrySendError::Disconnected(_) => io::Error::from(io::ErrorKind::BrokenPipe),
    })
  }
}

impl Drop for Shop {
  fn drop(&mut self) {
    match self.workers.take() {
      Some(workers) => {
        let Ok(()) = workers.stop_in_background();
      }
      None => {}
    }
  }
}

fn open() -> Result<(), Box<dyn std::error::Error>> {
  let mut surface = Surface::run(Surface::connect())?;
  let Ok(()) = surface.accept_context_presses();
  surface.perform(Surface::request_window_sized(
    &Window {
      app_id: APP_ID.to_owned(),
      title: TITLE.to_owned(),
    },
    WINDOW,
  ))?;
  let shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
  let theme = Theme::new()?;
  surface.perform(Surface::configured())?;
  let initial = StoreWindow {
    edit_menu: FieldMenu::default(),
    shop,
    theme,
    surface,
    frame: Frame::default(),
    drawing: Drawing::Pending,
    gesture: None,
    content: WindowContent::Catalogue,
  };

  open_initial(initial)
}

fn open_initial(initial: StoreWindow) -> Result<(), Box<dyn std::error::Error>> {
  iterate(initial, |mut window| {
    Ok(match window.turn() {
      Ok(WindowFlow::Stay) => Step::Again(window),
      Ok(WindowFlow::ShowDetails) => {
        let Ok(()) = window.show_details();
        Step::Again(window)
      }
      Ok(WindowFlow::Close) => {
        let Ok(()) = window.surface.perform(Surface::hide());
        Step::Halt(Ok(()))
      }
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

#[derive(Clone, Copy, PartialEq)]
enum Drawing {
  Pending,
  Shown { room: Size<u32>, scale: Scale },
}

#[derive(Clone, Copy)]
enum Drag {
  Click,
  Scroll,
  Scrollbar(Grab),
}

struct Gesture {
  start: Point<f64>,
  last: Point<f64>,
  target: Option<Action>,
  drag: Drag,
}

enum WindowContent {
  Catalogue,
  Details(Box<DetailView>),
  Closing,
}

struct StoreWindow {
  edit_menu: FieldMenu,
  shop: Shop,
  theme: Theme,
  surface: Surface,
  frame: Frame,
  drawing: Drawing,
  gesture: Option<Gesture>,
  content: WindowContent,
}

impl StoreWindow {
  fn turn(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    let Ok(advance) = self.shop.advance();

    match advance {
      Editing::Updated => {
        self.gesture = self
          .gesture
          .take()
          .reject(|gesture| !matches!(gesture.drag, Drag::Scrollbar(_)));
        self.drawing = Drawing::Pending;
      }
      Editing::Unchanged => {}
    }

    match &mut self.content {
      WindowContent::Closing => {
        let Ok(activity) = self.shop.maintenance.package_change();

        return self.turn_for_closing(activity);
      }
      WindowContent::Details(details) => {
        let Ok(()) = details.update(advance);
        details.paint(&mut self.surface, &self.shop, &self.theme)?;
      }
      WindowContent::Catalogue => self.paint()?,
    }

    let Ok(clipboard) = self.edit_menu.clipboard.descriptor();
    self
      .surface
      .perform(Surface::wait(clipboard.as_slice(), Some(UI_WAIT)))?;
    let Ok(closed) = self.surface.closed();

    match closed {
      Closed::Yes => {
        self.content = WindowContent::Closing;
        return Ok(WindowFlow::Stay);
      }
      Closed::No => {}
    }

    match &mut self.content {
      WindowContent::Details(details) => {
        let Ok(_context) = self.surface.context_presses();
        details.events(&mut self.surface, &mut self.shop, &self.theme)?;

        self.turn_for_details()
      }
      WindowContent::Catalogue => self.catalogue_events(),
      WindowContent::Closing => Ok(WindowFlow::Stay),
    }
  }

  fn turn_for_closing(
    &mut self,
    activity: PackageChange,
  ) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    match activity {
      PackageChange::Idle => Ok(WindowFlow::Close),
      PackageChange::Pending => {
        self.surface.perform(Surface::wait(&[], Some(UI_WAIT)))?;

        Ok(WindowFlow::Stay)
      }
    }
  }

  fn turn_for_details(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    match self.shop.detail {
      Some(DetailPage::Package(_) | DetailPage::Remove(_) | DetailPage::Error { .. }) => {}
      None => {
        let Ok(()) = self.return_to_catalogue();
      }
    }

    Ok(WindowFlow::Stay)
  }

  fn menu_edited(&mut self, typed: Typed) -> Result<(), Infallible> {
    self.drawing = Drawing::Pending;

    match typed {
      Typed::Edited => {
        self.shop.preedit = None;
        self.shop.edit_query()
      }
      Typed::Moved | Typed::None => Ok(()),
    }
  }

  fn search_menu(&mut self) -> Result<(), Infallible> {
    let Ok(search) = self.frame.canvas.targets.area_of(Action::Search);
    let Ok(logical) = self.surface.logical();
    let Ok(update) =
      self
        .edit_menu
        .poll(&mut self.surface, &mut self.shop.query, search.zip(logical));

    match update {
      menu::Update::Focus => {
        self.shop.focus = Some(Action::Search);
        self.shop.navigation = Navigation::Ready;
        self.gesture = None;
        self.drawing = Drawing::Pending;
      }
      menu::Update::Redraw => self.drawing = Drawing::Pending,
      menu::Update::Edited => return self.menu_edited(Typed::Edited),
      menu::Update::None => {}
    }

    Ok(())
  }

  fn catalogue_events(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    let keys = self.surface.physical_key_presses()?;

    for (position, key) in (0_u32..).zip(keys) {
      match ::core::cmp::PartialOrd::partial_cmp(&(position), &(0)) {
        Some(::core::cmp::Ordering::Greater) => {
          let Ok(logical) = self.surface.logical();

          match logical {
            Some(room) => {
              let Ok(()) = self.layout(room);
            }
            None => {}
          }
        }
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
      }

      let Ok(search) = self.frame.canvas.targets.area_of(Action::Search);
      let Ok(logical) = self.surface.logical();

      match (self.shop.focus, search, logical) {
        (Some(Action::Search), Some(area), Some(room)) => {
          let Ok(handled) =
            self
              .edit_menu
              .key(&mut self.shop.query, key.translated, (area.origin, room));

          match handled {
            Some(typed) => {
              let Ok(()) = self.menu_edited(typed);
              continue;
            }
            None => {}
          }
        }
        _ => {}
      }

      let Ok(result) = self.shop.keyboard(key, &self.frame);

      match result {
        WindowFlow::Close | WindowFlow::ShowDetails => return Ok(result),
        WindowFlow::Stay => self.drawing = Drawing::Pending,
      }
    }

    self.catalogue_events_keyboard_focus()
  }

  fn catalogue_events_keyboard_focus(
    &mut self,
  ) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    let Ok(focus) = self.surface.keyboard_focus();

    let pointers = self.catalogue_events_pointers(focus)?;

    for event in pointers {
      let result = self.pointer(event)?;

      match result {
        WindowFlow::Close | WindowFlow::ShowDetails => return Ok(result),
        WindowFlow::Stay => {}
      }
    }

    let Ok(()) = self.search_menu();
    let Ok(target) = self.frame.canvas.targets.under_pointer(&self.surface);
    let Ok(feedback) = self.shop.hover.observe(target);

    self.catalogue_events_with_feedback(feedback)
  }

  fn catalogue_events_pointers(
    &mut self,
    focus: KeyboardFocus,
  ) -> Result<Vec<PointerEvent>, Box<dyn std::error::Error>> {
    match focus {
      KeyboardFocus::Elsewhere => self.shop.navigation = Navigation::Ready,
      KeyboardFocus::Here => {}
    }

    let committed = self.surface.text_input_changes()?;

    for change in committed {
      let Ok(()) = self.edit_menu.cancel();
      let Ok(()) = self.shop.input(change);
      self.drawing = Drawing::Pending;
    }

    let pointers = self.surface.pointer_events()?;
    Ok(pointers)
  }

  fn catalogue_events_with_feedback(
    &mut self,
    feedback: Option<RepaintHover>,
  ) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    match feedback {
      Some(RepaintHover) => self.drawing = Drawing::Pending,
      None => {}
    }

    Ok(WindowFlow::Stay)
  }

  fn show_details(&mut self) -> Result<(), Infallible> {
    let detail = match self.shop.detail.as_ref() {
      Some(detail) => detail,
      None => return Ok(()),
    };

    let Ok(()) = self.edit_menu.cancel();
    let Ok(title) = detail.title();
    let Ok(()) = self.surface.set_window_title(title);
    let Ok(()) = self.surface.set_text_input(None);
    let Ok(_pointers) = self.surface.pointer_events();
    let Ok(_text) = self.surface.text_input_changes();
    self.shop.preedit = None;
    self.gesture = None;
    let Ok(details) = DetailView::new();
    self.content = WindowContent::Details(Box::new(details));
    Ok(())
  }

  fn return_to_catalogue(&mut self) -> Result<(), Infallible> {
    self.content = WindowContent::Catalogue;
    let Ok(()) = self.surface.set_window_title(TITLE);
    self.drawing = Drawing::Pending;
    Ok(())
  }

  fn paint(&mut self) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(logical) = self.surface.logical();
    let room = match logical {
      Some(room) => room,
      None => return Ok(()),
    };
    let Ok(scale) = self.surface.scale();
    let drawing = Drawing::Shown { room, scale };

    match Equality::from(self.drawing == drawing) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(()) = self.layout(room);
    self.paint_drawing(room, drawing)
  }

  fn paint_drawing(
    &mut self,
    room: Size<u32>,
    drawing: Drawing,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(target) = self.frame.canvas.targets.under_pointer(&self.surface);
    let Ok(feedback) = self.shop.hover.observe(target);

    match feedback {
      Some(RepaintHover) => {
        let Ok(()) = self.layout(room);
      }
      None => {}
    }

    let Ok(()) = self
      .edit_menu
      .menu
      .paint(&mut self.frame.canvas.shapes, &self.theme.colors);
    let painted = self.frame.canvas.paint(&mut self.surface, room);
    painted?;
    let Ok(state) = self.shop.input_state(&self.frame);
    self.surface.set_text_input(state)?;
    self.drawing = drawing;
    Ok(())
  }

  fn layout(&mut self, room: Size<u32>) -> Result<(), Infallible> {
    let Ok(frame) = view::draw(&self.shop, room, &self.theme);
    self.frame = frame;

    let Ok(changed) = self.shop.fit_scroll(self.frame.canvas.max_scroll);

    match changed {
      Editing::Updated => {
        let Ok(scrolled) = view::draw(&self.shop, room, &self.theme);
        self.frame = scrolled;
      }
      Editing::Unchanged => {}
    }

    Ok(())
  }

  fn pointer(&mut self, event: PointerEvent) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    match event {
      PointerEvent::Down { at: (x, y) } => self.pointer_down(Point { x, y })?,
      PointerEvent::Moved { at: (x, y) } => {
        let Ok(()) = self.pointer_moved(Point { x, y });
      }
      PointerEvent::Up => {
        let Ok(next) = self.pointer_up();
        return Ok(next);
      }
      PointerEvent::Scrolled { by } => {
        let Ok(changed) = self
          .shop
          .wheel(LogicalPixels(by), self.frame.canvas.max_scroll);

        match changed {
          Editing::Updated => self.drawing = Drawing::Pending,
          Editing::Unchanged => {}
        }
      }
      PointerEvent::Cancelled | PointerEvent::Left => {
        self.gesture = None;
      }
      PointerEvent::Pinched { .. } => self.gesture = None,
    }

    Ok(WindowFlow::Stay)
  }

  fn pointer_down(&mut self, point: Point<f64>) -> Result<(), Box<dyn std::error::Error>> {
    self.shop.navigation = Navigation::Ready;
    let Ok(x) = toward_zero_i32(point.x);
    let Ok(y) = toward_zero_i32(point.y);
    let Ok(handled) = self.edit_menu.click(&mut self.shop.query, Point { x, y });

    match handled {
      Some(typed) => {
        self.gesture = None;
        let Ok(()) = self.menu_edited(typed);
        return Ok(());
      }
      None => {}
    }

    let press = self.frame.canvas.scrollbar.and_then(|bar| {
      let Ok(hit) = bar.press(point);
      hit
    });

    match press {
      Some(scrollbar) => {
        self.gesture = Some(Gesture {
          start: point,
          last: point,
          target: None,
          drag: Drag::Scrollbar(scrollbar.grab),
        });

        match scrollbar.scroll {
          Some(next) => {
            let Ok(()) = self.shop.scroll_to(next, &self.frame);
            self.drawing = Drawing::Pending;
          }
          None => {}
        }

        return Ok(());
      }
      None => {}
    }

    self.pointer_down_gesture(point)
  }

  fn pointer_down_gesture(
    &mut self,
    point: Point<f64>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(target) = self.frame.canvas.targets.action(point);
    self.gesture = Some(Gesture {
      start: point,
      last: point,
      target,
      drag: Drag::Click,
    });
    let title_bottom = f64::from(strip::MARGIN.within_limits_add(strip::HEIGHT));

    match (target, point.y.partial_cmp(&title_bottom)) {
      (None, Some(Ordering::Less)) => {
        let Ok(()) = self.surface.move_window();
      }
      (Some(_), _) | (None, Some(Ordering::Equal | Ordering::Greater) | None) => {}
    }

    Ok(())
  }

  fn pointer_moved(&mut self, point: Point<f64>) -> Result<(), Infallible> {
    let gesture = match self.gesture.as_mut() {
      Some(gesture) => gesture,
      None => return Ok(()),
    };

    match gesture.drag {
      Drag::Scrollbar(held) => return self.drag_scrollbar(point, held),
      Drag::Click | Drag::Scroll => {}
    }

    let scrollable =
      self.frame.scroll_area.contains_point(gesture.start) == Ok(Containment::Inside);
    let distant = (gesture.start.y - point.y).abs() > 10.0;

    match (scrollable, gesture.drag, distant) {
      (true, Drag::Scroll, _) | (true, Drag::Click, true) => {
        let Ok(pixels) = toward_zero_i32(gesture.last.y - point.y);
        let Ok(()) = self.shop.scroll_by(pixels, &self.frame);
        gesture.target = None;
        gesture.drag = Drag::Scroll;
        self.drawing = Drawing::Pending;
      }
      (false, _, _) | (true, Drag::Click, false) | (true, Drag::Scrollbar(_), _) => {}
    }

    gesture.last = point;
    Ok(())
  }

  fn drag_scrollbar(&mut self, point: Point<f64>, grab: Grab) -> Result<(), Infallible> {
    match self.frame.canvas.scrollbar {
      Some(bar) => {
        let Ok(next) = bar.position(point, grab);
        let Ok(()) = self.shop.scroll_to(next, &self.frame);
        self.drawing = Drawing::Pending;
      }
      None => self.gesture = None,
    }

    Ok(())
  }

  fn pointer_up(&mut self) -> Result<WindowFlow, Infallible> {
    let gesture = match self.gesture.take() {
      Some(Gesture {
        drag: Drag::Click,
        target: Some(target),
        last,
        ..
      }) => (target, last),
      Some(
        Gesture {
          drag: Drag::Scroll | Drag::Scrollbar(_),
          ..
        }
        | Gesture { target: None, .. },
      )
      | None => {
        return Ok(WindowFlow::Stay);
      }
    };
    let (target, last) = gesture;
    let Ok(hit) = self.frame.canvas.targets.action(last);

    match Equality::from(hit == Some(target)) {
      Equality::Equal => {
        let Ok(flow) = self.shop.action(target);
        self.drawing = Drawing::Pending;
        Ok(flow)
      }
      Equality::Unequal => Ok(WindowFlow::Stay),
    }
  }
}

enum Usage {
  PrintHelp,
  OpenStore,
}

impl From<bool> for Usage {
  fn from(help: bool) -> Self {
    match help {
      true => Self::PrintHelp,
      false => Self::OpenStore,
    }
  }
}

fn main() -> ExitCode {
  let args: Vec<_> = std::env::args().skip(1).collect();

  match (args.first().map(String::as_str), args.as_slice()) {
    (
      Some(console_operating_system::program_runtime::background_job::queue::WORKER),
      [_, key],
    ) => {
      return match installation::perform(key) {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::warn!("installing package: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    _ => {}
  }

  let usage = Usage::from(
    args
      .into_iter()
      .any(|arg| matches!(arg.as_str(), "--help" | "-h")),
  );

  match usage {
    Usage::PrintHelp => {
      println!(
        "console-application-software-store\n\nOpen the Console package store with console-application-software-store."
      );
      ExitCode::SUCCESS
    }
    Usage::OpenStore => match open() {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        console_core_logging::warn!("console-application-software-store: {fault}");
        ExitCode::FAILURE
      }
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimits, WithinLimitsAdd};
  use std::path::{Component, Path, PathBuf};

  use console_core_places::{Base, LocalPlaces};
  use console_panel_user_interface::ui::shapes::Shape;
  use console_waiting::{Outcome, Ready, Schedule, until_handed};

  fn key(key: Keysym) -> Result<PhysicalKeyPress, Infallible> {
    let Ok(translated) = KeyPress::unmodified(key);

    Ok(PhysicalKeyPress {
      code: 0,
      depressed_modifiers: 0,
      translated,
    })
  }

  #[test]
  fn escape_leaves_the_store_search_and_keeps_the_window_open()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);
    let Ok(query) = TextField::holding("obs");
    shop.query = query;
    shop.focus = Some(Action::Search);
    let Ok(escape) = key(Keysym::Escape);
    let repeated = PhysicalKeyPress {
      translated: KeyPress {
        kind: KeyPressKind::Repeated,
        ..escape.translated
      },
      ..escape
    };

    assert!(matches!(
      shop.keyboard(escape, &frame),
      Ok(WindowFlow::Stay)
    ));
    assert_eq!(shop.query(), Ok("obs"));
    assert_eq!(shop.focus, None);
    assert!(matches!(
      shop.keyboard(repeated, &frame),
      Ok(WindowFlow::Stay)
    ));
    assert!(matches!(
      shop.keyboard(escape, &frame),
      Ok(WindowFlow::Stay)
    ));
    assert_eq!(shop.query(), Ok("obs"));
    assert_eq!(shop.focus, None);
    Ok(())
  }

  #[test]
  fn store_details_and_other_tabs_keep_the_list_scroll() -> Result<(), Box<dyn std::error::Error>>
  {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let Ok(_) = shop.wheel(LogicalPixels(128.5), 500);
    let Ok(_) = shop.action(Action::Details(0));
    assert!(matches!(shop.detail, Some(DetailPage::Package(_))));
    assert!(shop.fit_scroll(500) == Ok(Editing::Unchanged));
    let Ok(_) = shop.action(Action::Back);
    assert_eq!(shop.scroll_position(), Ok(128));

    let Ok(_) = shop.action(Action::Page(Page::Installed));
    assert_eq!(shop.scroll_position(), Ok(0));
    let Ok(_) = shop.wheel(LogicalPixels(72.0), 500);
    let Ok(_) = shop.action(Action::Page(Page::Browse));
    assert_eq!(shop.scroll_position(), Ok(128));
    let Ok(_) = shop.action(Action::Page(Page::Installed));
    assert_eq!(shop.scroll_position(), Ok(72));

    Ok(())
  }

  #[test]
  fn tabs_and_search_use_the_same_header_for_keys_and_clicks()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);

    for mark in [
      console_panel_user_interface::marks::BEFORE,
      console_panel_user_interface::marks::AFTER,
      console_panel_user_interface::marks::SHUT,
    ] {
      assert!(
        frame
          .canvas
          .shapes
          .iter()
          .any(|shape| matches!(shape, Shape::Text(label) if label.said == mark))
      );
    }

    let Ok(next) = frame.canvas.targets.action(Point { x: 990.0, y: 32.0 });
    assert_eq!(next, Some(Action::NextTab));
    let Ok(press) = key(Keysym::Page_Down);
    let Ok(_flow) = shop.keyboard(press, &frame);
    assert_eq!(shop.page, Page::Installed);
    let Ok(installed) = view::draw(&shop, WINDOW, &theme);
    let Ok(previous) = installed.canvas.targets.action(Point { x: 32.0, y: 32.0 });
    assert_eq!(previous, Some(Action::PreviousTab));
    let Ok(_flow) = shop.action(Action::PreviousTab);
    assert_eq!(shop.page, Page::Browse);
    let Ok(slash) = key(Keysym::slash);
    let Ok(_flow) = shop.keyboard(slash, &installed);
    assert_eq!(shop.focus, Some(Action::Search));
    Ok(())
  }

  #[test]
  fn installed_search_rejects_unmatched_local_entries_without_scheduling_sources()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let zen = Package {
      source: Source::Pacman("zen-browser-bin".to_owned()),
      title: "Zen Browser".to_owned(),
      description: "Browse the web".to_owned(),
      version: String::new(),
    };
    let Ok(local) = Local::packaged(zen.clone(), None);
    shop.installed = vec![local];
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(_) = shop.search_event(search::Request::Edit {
      query: "browse".to_owned(),
      managers: BTreeSet::from([Manager::Nix, Manager::Aur]),
      now,
    });

    let Ok(_) = shop.action(Action::Page(Page::Installed));
    let Ok(query) = TextField::holding("ZEN-BROWSER web");
    shop.query = query;
    let Ok(()) = shop.edit_query();
    assert_eq!(shop.rows(), Ok(vec![zen.clone()]));
    assert!(matches!(shop.browse_catalogue, BrowseCatalogue::Unread));
    assert!(shop.search.status() == Ok(SearchStatus::Ready));
    let Ok(_) = shop.action(Action::Details(0));
    assert!(matches!(&shop.detail, Some(DetailPage::Package(package)) if *package == zen));

    let Ok(_) = shop.action(Action::Back);
    let Ok(uninstalled_query) = TextField::holding("obs");
    shop.query = uninstalled_query;
    let Ok(()) = shop.edit_query();
    assert_eq!(shop.rows(), Ok(Vec::new()));
    assert!(view::PageView::current(&shop) == Ok(view::PageView::InstalledSearch));

    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);
    assert!(frame.canvas.shapes.iter().any(|shape| {
      matches!(shape, Shape::Text(label) if label.said == "No installed packages match")
    }));

    let Ok(_) = shop.action(Action::Page(Page::Browse));
    assert_eq!(shop.query(), Ok(""));
    let Ok(browse_query) = TextField::holding("obs");
    shop.query = browse_query;
    let Ok(()) = shop.edit_query();
    let Ok(rows) = shop.rows();
    assert!(rows.iter().any(|package| package.title == "OBS Studio"));
    Ok(())
  }

  #[test]
  fn browse_results_start_directly_below_search() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    shop.nix_available = Installed::Yes;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);
    let (action, area) = frame.entries.first().ok_or("Missing first package")?;
    let expected = strip::CONTENT_TOP
      .within_limits_add(strip::HEIGHT)
      .within_limits_add(strip::GAP)
      .within_limits_add(4);
    assert_eq!(area.origin.y, expected);
    assert_eq!(*action, Action::Details(0));
    assert!(!frame.canvas.shapes.iter().any(|shape| matches!(shape,
      Shape::Text(label) if matches!(label.said.as_str(), "▶" | "✦" | "▦" | "›_")
    )));
    Ok(())
  }

  #[test]
  fn failed_search_shows_an_error_and_keeps_the_original_diagnostic()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let Ok(query) = TextField::holding("no match");
    shop.query = query;
    let diagnostic = "error: opening lock file '/nix/var/nix/db/big-lock': Read-only file system";
    let Ok(()) = shop.present_search(
      Manager::Nix,
      Err(search::Failure::Search(io::Error::other(diagnostic))),
    );
    assert_eq!(shop.notifications.posted.len(), 1);
    let notification = shop
      .notifications
      .posted
      .first()
      .ok_or("Missing search failure notification")?;
    let body = format!("The filesystem the store needs is read-only.\n{diagnostic}");
    assert!(notification.get_args().eq([
      "--app-name=Console Store",
      "--",
      "Nixpkgs search failed.",
      body.as_str(),
    ]));
    let notice = shop
      .search_problem
      .as_ref()
      .ok_or_else(|| io::Error::other("Missing search error"))?;
    assert_eq!(
      notice.detail.as_deref(),
      Some("The filesystem the store needs is read-only.")
    );

    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);
    let shows = |message| {
      frame
        .canvas
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == message))
    };
    assert!(shows("Nixpkgs search failed."));
    let icon = frame
      .canvas
      .shapes
      .iter()
      .find_map(|shape| match shape {
        Shape::Text(label) => {
          (label.said == console_panel_user_interface::marks::RELOAD).then_some(label.at)
        }
        Shape::Panel(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .ok_or("Missing retry icon")?;
    let Ok(retry) = frame.canvas.targets.action(Point {
      x: f64::from(icon.x),
      y: f64::from(icon.y),
    });
    assert_eq!(retry, Some(Action::RetrySearch));
    assert!(!shows("No featured matches"));

    let Ok(_) = shop.action(Action::SearchDetails);
    assert!(matches!(&shop.detail, Some(DetailPage::Error { text, .. }) if text == diagnostic));

    Ok(())
  }

  #[test]
  fn zen_uses_its_pacman_actions_without_a_nix_profile() -> Result<(), Box<dyn std::error::Error>>
  {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    shop.nix_available = Installed::No;
    shop.pacman_changes = Installed::Yes;
    shop.profile_available = ProfileAvailability::Ready;
    shop.page = Page::Installed;
    let source = Source::Pacman(String::from("zen-browser-bin"));
    let zen = Package {
      source: source.clone(),
      title: String::from("Zen Browser"),
      description: String::new(),
      version: String::from("1.24.2b-1"),
    };
    let Ok(local) = Local::packaged(zen, None);
    shop.installed = vec![local];
    let Ok(installable) = console_package_manager::user::Installable::nixpkgs("zen-browser-bin");
    let nix = Package {
      source: Source::Nix(installable),
      title: String::from("Zen Browser"),
      description: String::new(),
      version: String::new(),
    };
    let Ok(nix_copy) = shop.local(&nix);
    assert!(nix_copy.is_none());

    let theme = Theme::new()?;
    let Ok(_) = shop.action(Action::Details(0));
    let installed = details(&shop, &theme)?;
    assert!(
      installed
        .canvas
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == "Remove"))
    );
    let Ok(_) = shop.action(Action::Remove);
    assert!(
      matches!(&shop.detail, Some(DetailPage::Remove(selected)) if selected.package.source == source)
    );

    shop.installed.clear();
    let Ok(_) = shop.action(Action::Back);
    let available = details(&shop, &theme)?;
    assert!(
      available
        .canvas
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == "Install"))
    );

    Ok(())
  }

  #[test]
  fn browse_lists_obs_as_a_regular_package_row() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    shop.nix_available = Installed::Yes;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);

    assert!(
      !frame
        .canvas
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Picture(_) | Shape::Cropped(_)))
    );
    let entry = frame.entries.first().ok_or("Missing OBS row")?;
    let (featured, area) = *entry;
    assert_eq!(featured, Action::Details(0));
    let point = Point {
      x: f64::from(area.origin.x.within_limits_add(20)),
      y: f64::from(area.origin.y.within_limits_add(20)),
    };
    let Ok(hit) = frame.canvas.targets.action(point);
    assert_eq!(hit, Some(featured));
    let Ok(tab) = Frame::default()
      .canvas
      .targets
      .tab(None, FocusDirection::Next);
    assert_eq!(tab, None);
    let Ok(frame_tab) = frame.canvas.targets.tab(None, FocusDirection::Next);
    let first = frame_tab.ok_or("Missing first focusable control")?;
    let Ok(frame_end) = frame.canvas.targets.tab(None, FocusDirection::Previous);
    let last = frame_end.ok_or("Missing last focusable control")?;
    let Ok(wrapped_next) = frame.canvas.targets.tab(Some(last), FocusDirection::Next);
    let Ok(wrapped_previous) = frame
      .canvas
      .targets
      .tab(Some(first), FocusDirection::Previous);
    assert_eq!(wrapped_next, Some(first));
    assert_eq!(wrapped_previous, Some(last));
    check_painting(&frame)?;

    let Ok(press) = key(Keysym::Down);
    let Ok(_flow) = shop.keyboard(press, &frame);
    assert_eq!(shop.focus, Some(featured));
    let Ok(enter) = key(Keysym::Return);
    assert!(matches!(
      shop.keyboard(enter, &frame),
      Ok(WindowFlow::ShowDetails)
    ));
    assert!(
      matches!(&shop.detail, Some(DetailPage::Package(row)) if row.source.name() == Ok("obs-studio"))
    );
    let Ok(catalogue) = view::draw(&shop, WINDOW, &theme);
    assert_eq!(catalogue.entries.len(), frame.entries.len());
    let detail = details(&shop, &theme)?;
    let Ok(close) = detail.canvas.targets.action(Point { x: 617.0, y: 44.0 });
    assert_eq!(close, Some(Action::DismissDetails));
    Ok(())
  }

  fn details(shop: &Shop, theme: &Theme) -> Result<Frame, Box<dyn std::error::Error>> {
    let detail = shop.detail.as_ref().ok_or("No details selected")?;
    let Ok(frame) = view::draw_details(
      shop,
      detail,
      Size {
        width: 660,
        height: 310,
      },
      theme,
      console_panel_user_interface::canvas::Interaction {
        focus: None,
        hover: None,
      },
    );
    Ok(frame)
  }

  #[test]
  fn focused_search_keeps_its_caret_and_clear_target() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    let Ok(query) = TextField::holding("obs");
    shop.query = query;
    shop.focus = Some(Action::Search);
    shop.preedit = Some(Composition {
      text: " studio".to_owned(),
      cursor_begin: 7,
      cursor_end: 7,
    });
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);
    let Ok(input) = shop.input_state(&frame);
    let state = input.ok_or("Search text input is inactive")?;
    assert!(state.cursor.is_some());

    let Ok(search) = frame.canvas.targets.action(Point { x: 265.0, y: 85.0 });
    let Ok(clear) = frame.canvas.targets.action(Point { x: 1030.0, y: 85.0 });
    assert_eq!(search, Some(Action::Search));
    assert_eq!(clear, Some(Action::ClearSearch));
    assert!(frame.canvas.shapes.iter().any(|shape| matches!(shape,
      Shape::Text(label) if matches!((label.said.as_str(), label.at.y), (console_panel_user_interface::marks::SHUT, 64..))
    )));
    assert!(frame.canvas.shapes.iter().any(|shape| matches!(shape,
      Shape::Text(label) if label.said == "/"
    )));
    let Ok(slash) = key(Keysym::slash);
    let Ok(_) = shop.keyboard(slash, &frame);
    assert_eq!(shop.query(), Ok("obs/"));
    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "this fixture owns the optional CONSOLE_STORE_TEST_SCREENSHOT destination"
    )
  )]
  fn screenshot_destination() -> Result<Option<PathBuf>, Infallible> {
    Ok(std::env::var_os("CONSOLE_STORE_TEST_SCREENSHOT").map(PathBuf::from))
  }

  fn check_painting(frame: &Frame) -> Result<(), Box<dyn std::error::Error>> {
    const BYTES: u32 = {
      let Ok(partial) = WithinLimits(WINDOW.width).multiply(WINDOW.height);
      let Ok(value) = WithinLimits(partial).multiply(4);
      value
    };
    let Ok(length) = console_core_number_conversion::index(BYTES);
    let mut pixels = vec![0; length.min(const { 4 * 1024 * 1024 })];
    console_panel_user_interface::ui::painting::onto(
      &mut pixels,
      console_panel_user_interface::ui::painting::Frame {
        device: WINDOW,
        points: WINDOW,
      },
      &frame.canvas.shapes,
    )?;
    let (rgba, _) = pixels.as_chunks::<4>();
    assert!(rgba.iter().all(|[_, _, _, alpha]| *alpha == 255));
    save_screenshot(&mut pixels)
  }

  fn save_screenshot(pixels: &mut Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(destination) = screenshot_destination();

    match destination {
      Some(path) => {
        let (bgra, _) = pixels.as_chunks_mut::<4>();

        for [blue, _, red, _alpha] in bgra {
          std::mem::swap(blue, red);
        }

        let encoded = console_core_portable_network_graphics_files::encoded_rgba(WINDOW, pixels)?;
        console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
          &path, &encoded,
        ))?;
      }
      None => {}
    }

    Ok(())
  }

  struct NixFixture {
    root: PathBuf,
    store: PathBuf,
    nix_state: PathBuf,
    xdg_state: PathBuf,
  }

  impl NixFixture {
    #[cfg_attr(
      dylint_lib = "explicit026_env_read_once",
      expect(
        explicit026_env_read_once,
        reason = "the Nix integration fixture owns the isolation checks for CONSOLE_STORE_TEST_ROOT, NIX_STORE_DIR, and NIX_STATE_DIR"
      )
    )]
    fn configured() -> Result<Self, Box<dyn std::error::Error>> {
      let root =
        std::env::var_os("CONSOLE_STORE_TEST_ROOT").ok_or("Missing CONSOLE_STORE_TEST_ROOT")?;
      let store = std::env::var_os("NIX_STORE_DIR").ok_or("Missing NIX_STORE_DIR")?;
      let nix_state = std::env::var_os("NIX_STATE_DIR").ok_or("Missing NIX_STATE_DIR")?;
      let Ok(state) = LocalPlaces::run(Base::State.configured());
      let xdg_state = state.ok_or("Missing XDG_STATE_HOME")?;
      Ok(Self {
        root: PathBuf::from(root),
        store: PathBuf::from(store),
        nix_state: PathBuf::from(nix_state),
        xdg_state,
      })
    }

    fn ensure_isolation(&self) -> Result<(), Infallible> {
      assert!(self.root.is_absolute());
      assert!(
        self
          .root
          .components()
          .all(|part| part != Component::ParentDir)
      );

      for path in [&self.store, &self.nix_state, &self.xdg_state] {
        let remainder = path.strip_prefix(&self.root);
        assert!(matches!(remainder, Ok(relative) if relative != Path::new("")));
        assert!(path.components().all(|part| part != Component::ParentDir));
      }

      Ok(())
    }
  }

  #[test]
  #[ignore = "requires an isolated local Nix store and test catalogue"]
  fn searches_installs_opens_and_removes_using_nix() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = prepare_shop()?;
    assert!(shop.profile_available == ProfileAvailability::Ready);
    let Ok(featured) = catalogue::featured();
    let studio = featured
      .into_iter()
      .next()
      .ok_or("Missing featured OBS Studio")?;
    assert!(shop.local(&studio).is_ok_and(|local| local.is_none()));

    let Ok(query) = TextField::holding("obs");
    shop.query = query;
    let Ok(()) = shop.edit_query();
    wait_for(&mut shop, FixtureWait::Search)?;
    assert_eq!(
      shop.results.get(&Manager::Nix).map(|matches| matches.total),
      Some(1)
    );

    let Ok(results) = shop.rows();
    let search_result = results
      .into_iter()
      .find(|package| package.source == studio.source)
      .ok_or("Missing OBS Studio search result")?;
    let Ok(()) = shop.show(DetailPage::Package(search_result.clone()));
    let Ok(_install) = shop.action(Action::Install);
    check_search_result(&mut shop, studio, &search_result)
  }

  #[cfg(test)]
  fn prepare_shop() -> Result<Shop, Box<dyn std::error::Error>> {
    let fixture = NixFixture::configured()?;
    let Ok(()) = fixture.ensure_isolation();
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock))?;
    assert_eq!(shop.nix_available, Installed::Yes);
    wait_for(&mut shop, FixtureWait::Profile)?;
    Ok(shop)
  }

  #[cfg(test)]
  fn check_search_result(
    shop: &mut Shop,
    studio: Package,
    search_result: &Package,
  ) -> Result<(), Box<dyn std::error::Error>> {
    wait_for(shop, FixtureWait::Change)?;
    let Ok(observed) = shop.local(search_result);
    let installed = observed.ok_or("OBS Studio was not installed")?;
    assert_eq!(installed.package.title, "OBS Studio");
    assert!(shop.change_feedback.is_none());
    let Ok(launch_label) = packages::LocalPrograms::run(installed.launch_label());
    assert_eq!(launch_label, Some("Open"));

    let Ok(_installed_page) = shop.action(Action::Page(Page::Installed));
    wait_for(shop, FixtureWait::Profile)?;
    let Ok(_open) = shop.action(Action::Open);
    wait_for(shop, FixtureWait::Launch)?;

    let Ok(_remove) = shop.action(Action::Remove);
    let Ok(_confirm) = shop.action(Action::ConfirmRemove);
    wait_for(shop, FixtureWait::Change)?;
    assert!(shop.profile_available == ProfileAvailability::Ready);
    assert!(shop.local(&studio).is_ok_and(|local| local.is_none()));
    Ok(())
  }

  #[derive(Debug)]
  enum FixtureWait {
    Profile,
    Search,
    Change,
    Launch,
  }

  fn wait_for(shop: &mut Shop, event: FixtureWait) -> io::Result<()> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(20), Duration::from_millis(20));
    let Ok(outcome) =
      console_waiting::clock::LiveClock::run(until_handed(patience, shop, |fixture| {
        let Ok(_advance) = fixture.advance();
        let settled = match event {
          FixtureWait::Profile => fixture.maintenance.reading() == Ok(InventoryRead::Idle),
          FixtureWait::Search => fixture.searching() == Ok(SearchStatus::Ready),
          FixtureWait::Change => matches!(
            (
              fixture.maintenance.package_change(),
              fixture.maintenance.reading()
            ),
            (Ok(PackageChange::Idle), Ok(InventoryRead::Idle))
          ),
          FixtureWait::Launch => fixture.launching == LaunchStatus::Idle,
        };
        Ok(Ready::from(settled))
      }));

    match outcome {
      Outcome::Happened => Ok(()),
      Outcome::RanOut => Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("Waiting for Nix {event:?} timed out"),
      )),
    }
  }
}
