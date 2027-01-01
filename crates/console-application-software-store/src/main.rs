//! A native Console window for finding and managing packages.

#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsAdd;
mod catalogue;
mod detail_view;
mod footprint;
mod installation;
mod maintenance;
mod packages;
mod search;
mod view;

use console_core_schema::{Equivalence, Identity, Schema};
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::io;
use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, TrySendError};

use catalogue::{Package, Source};
use console_core_geometry::Size;
use console_core_iteration::{Step, iterate};
use console_core_state_machine::{MultiEffectMachine, SingleEffectMachine};
use console_core_time::{Duration, MonotonicClock};
use console_device_external_programs::Installed;
use console_input_text::{InputDeletion, TextField, Typed};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use console_operating_system_workers::{HostWorkers, WorkQueue, Workers};
use console_package_manager::catalogue::{
  Catalogue, LocalPackages, Manager, Matches, PackageFilter,
};
use console_package_manager::user::Profile;
use console_panel_user_interface::canvas::Area;
use console_panel_user_interface::field::TextParts;
use console_panel_user_interface::field::menu::{self, FieldMenu};
use console_panel_user_interface::keys::TabMotion;
use console_panel_user_interface::scrolling::{self, LogicalPixels};
use console_panel_user_interface::storefront::input::{
  CatalogueKey, Focus, Input, PointerAction, Scroll, SearchKey, Tabs,
};
use console_panel_user_interface::strip::{self, Stop};
use console_panel_user_interface::ui::surface::{
  Closed, Composition, Hover, KeyboardFocus, PhysicalKeyPress, PointerEvent, RepaintHover, Scale,
  Surface, TextInputChange, TextInputState, Window,
};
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

enum ActionGroup {
  TabAction(TabAction),
  SearchAction(SearchAction),
  DetailAction(DetailAction),
  PackageAction(PackageAction),
  WindowAction(WindowAction),
}

enum TabAction {
  Page(Page),
  SelectTab(u32),
  PreviousTab,
  NextTab,
}

enum SearchAction {
  Search,
  ClearSearch,
}

enum DetailAction {
  Details(u32),
  Back,
  DismissDetails,
}

enum PackageAction {
  Install,
  Open,
  Remove,
  ConfirmRemove,
}

enum WindowAction {
  SearchDetails,
  RetrySearch,
  Refresh,
  Close,
}

impl From<Action> for ActionGroup {
  fn from(message: Action) -> Self {
    match message {
      Action::Page(page) => Self::TabAction(TabAction::Page(page)),
      Action::SelectTab(position) => Self::TabAction(TabAction::SelectTab(position)),
      Action::PreviousTab => Self::TabAction(TabAction::PreviousTab),
      Action::NextTab => Self::TabAction(TabAction::NextTab),
      Action::Search => Self::SearchAction(SearchAction::Search),
      Action::ClearSearch => Self::SearchAction(SearchAction::ClearSearch),
      Action::Details(index) => Self::DetailAction(DetailAction::Details(index)),
      Action::Back => Self::DetailAction(DetailAction::Back),
      Action::DismissDetails => Self::DetailAction(DetailAction::DismissDetails),
      Action::Install => Self::PackageAction(PackageAction::Install),
      Action::Open => Self::PackageAction(PackageAction::Open),
      Action::Remove => Self::PackageAction(PackageAction::Remove),
      Action::ConfirmRemove => Self::PackageAction(PackageAction::ConfirmRemove),
      Action::SearchDetails => Self::WindowAction(WindowAction::SearchDetails),
      Action::RetrySearch => Self::WindowAction(WindowAction::RetrySearch),
      Action::Refresh => Self::WindowAction(WindowAction::Refresh),
      Action::Close => Self::WindowAction(WindowAction::Close),
    }
  }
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
  controls: Input<Action>,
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
    controls: Input<Action>,
  ) -> impl console_core_time::Effect<Self, io::Error, Dependency> {
    move |workers: &mut Dependency| Self::open(clock, controls, workers)
  }

  fn start_workers(
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<(WorkQueue<ReplyWork>, Receiver<Reply>)> {
    let (send, replies) = mpsc::sync_channel(4);
    let Ok(width) = Self::queue_limit(4);
    let Ok(capacity) = Self::queue_limit(16);
    let worker_queue = console_operating_system_workers::Effect::run(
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

    Ok((worker_queue, replies))
  }

  fn queue_limit(limit: u32) -> Result<NonZeroU32, Infallible> {
    Ok(match NonZeroU32::new(limit) {
      Some(size) => size,
      None => NonZeroU32::MIN,
    })
  }

  fn open(
    clock: &'static (dyn MonotonicClock<Instant = Instant> + Sync),
    controls: Input<Action>,
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<Self> {
    let (worker_queue, replies) = Self::start_workers(workers)?;
    let profile = packages::LocalPlaces::run(packages::profile())?;
    let Ok(nix_available) = LocalPackages::run(Manager::Nix.availability());
    let Ok(catalogue) = LocalPackages::run(Catalogue::detecting());
    let Ok(pacman_changes) = console_package_manager::system::LocalPacman::run(
      console_package_manager::system::applications::can_change(),
    );
    let Ok(terminal) = packages::LocalPrograms::run(packages::has(
      console_device_external_programs::Program::Alacritty,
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
      controls,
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
        let Ok(filter) = PackageFilter::new(search);
        Ok(
          self
            .installed
            .iter()
            .flat_map(|entry| {
              let Ok(selected) = filter.matching(&entry.package);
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
      .flat_map(|package| {
        let Ok(included) = self.catalogue.includes(package);
        included.map(|()| package)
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
      .flat_map(|suggestion| match present.get(&suggestion.source) {
        Some(_) => None,
        None => Some(suggestion),
      })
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
    Ok(self.installed.iter().find_map(|row| {
      let Ok(found) = match (&package.source, &row.package.source) {
        (Source::Aur(requested), Source::Pacman(installed)) => {
          Identity::SCHEMA.when_equivalent(requested, installed, || row)
        }
        (requested, installed) => Identity::SCHEMA.when_equivalent(requested, installed, || row),
      };
      found
    }))
  }

  fn feedback_for(&self, source: &Source) -> Result<Option<&ChangeStatus>, Infallible> {
    match &self.change_feedback {
      None => Ok(None),
      Some(entry) => {
        let Ok(found) = Identity::SCHEMA.when_equivalent(&entry.source, source, || &entry.status);
        Ok(found)
      }
    }
  }

  fn can_change(&self, source: &Source) -> Result<Availability, Infallible> {
    let Ok(pending) = self.maintenance.pending();
    let Ok(feedback) = self.feedback_for(source);

    match (pending, feedback) {
      (Some(_), _) | (_, Some(ChangeStatus::Synchronizing(_))) => Ok(Availability::Busy),
      (None, None | Some(ChangeStatus::Failed(_))) => self.can_change_supported(source),
    }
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
    use maintenance::Effect;
    Ok(match effect {
      Effect::Read(ticket) => return self.read_inventory(ticket),
      Effect::Change(ticket, change) => return self.start_change(ticket, change),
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

  fn read_inventory(
    &self,
    ticket: maintenance::ReadTicket,
  ) -> Result<Option<maintenance::Request>, Infallible> {
    use maintenance::Request;
    let profile = self.profile.clone();
    let started = self.submit(
      move || {
        let Ok(inventory) = LocalPackages::run(sources::inventory(&profile));
        Reply::Maintenance(Box::new(Request::ReadFinished(ticket, Ok(inventory))))
      },
      move |fault| Reply::Maintenance(Box::new(Request::ReadFinished(ticket, Err(fault)))),
    );

    Ok(match started {
      Ok(()) => None,
      Err(fault) => Some(Request::ReadFinished(ticket, Err(fault))),
    })
  }

  fn start_change(
    &mut self,
    ticket: maintenance::ChangeTicket,
    change: Change,
  ) -> Result<Option<maintenance::Request>, Infallible> {
    use maintenance::{Failure, Request};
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

    Ok(match started {
      Ok(()) => None,
      Err(fault) => Some(Request::ChangeFinished(ticket, Err(Failure::Start(fault)))),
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

    match inventory.profile {
      Ok(rows) => {
        self.profile_available = ProfileAvailability::Ready;
        self.installed = rows;
      }
      Err(fault) => {
        self.profile_available = ProfileAvailability::Unavailable;
        self.installed = self
          .installed
          .drain(..)
          .flat_map(|local| match &local.package.source {
            Source::Nix(_) => Some(local),
            Source::Pacman(_) | Source::Aur(_) | Source::Flatpak(_) | Source::Mise { .. } => None,
          })
          .collect();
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
    self.results = std::mem::take(&mut self.results)
      .into_iter()
      .flat_map(|(manager, rows)| active.get(&manager).map(|_| (manager, rows)))
      .collect();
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

  fn search_effects(
    &mut self,
    event: search::Request,
  ) -> Result<Vec<search::Effect>, Infallible> {
    let Ok(turn) = search::Search::transition(std::mem::take(&mut self.search), event);
    self.search = turn.state;
    Ok(turn.effects)
  }

  fn search_event(&mut self, event: search::Request) -> Result<Editing, Infallible> {
    let Ok(effects) = self.search_effects(event);
    let changed = match effects.as_slice() {
      [] => Editing::Unchanged,
      [_, ..] => Editing::Updated,
    };

    for effect in effects {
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
    let Ok(effects) = self.search_effects(search::Request::Finished {
      manager: source,
      id,
      now,
      result: outcome,
    });

    for effect in effects {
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
        self.complete_search(manager, request, result.map_err(search::Failure::Search))
      }
      Reply::BrowseCatalogue(result) => self.receive_catalogue(result),
      Reply::Maintenance(request) => self.maintain(*request),
      Reply::Footprint(ticket, result) => self.receive_footprint(ticket, result),
      Reply::Open(result) => self.receive_launch(result),
    }
  }

  fn receive_catalogue(
    &mut self,
    result: io::Result<console_package_manager::catalogue::Available>,
  ) -> Result<(), Infallible> {
    match result {
      Ok(available) => {
        self.browse_catalogue = BrowseCatalogue::Ready;
        let Ok(()) = self.catalogue.set_available(available);

        match (self.page, self.focus) {
          (Page::Browse, Some(Action::Details(_))) => self.focus = None,
          (Page::Installed, _) | (Page::Browse, _) => {}
        }

        self.match_catalogue()
      }
      Err(fault) => {
        self.browse_catalogue = BrowseCatalogue::Unread;
        let Ok(notice) = self.failure(
          String::from("Package catalogue could not be read."),
          &fault,
          FailureSource::Application,
        );
        self.search_problem = Some(notice);

        Ok(())
      }
    }
  }

  fn receive_footprint(
    &mut self,
    ticket: footprint::Ticket,
    result: io::Result<Option<String>>,
  ) -> Result<(), Infallible> {
    let outcome = match result {
      Ok(value) => value,
      Err(fault) => {
        console_core_logging::debug!("Console Store could not read package size: {fault}");
        None
      }
    };
    self.footprint_event(footprint::Request::Finished(ticket, outcome))
  }

  fn receive_launch(&mut self, result: io::Result<()>) -> Result<(), Infallible> {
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

  fn changed_package(
    &mut self,
    pending: maintenance::Pending,
    result: Result<(), maintenance::Failure>,
  ) -> Result<(), Infallible> {
    let maintenance::Pending { package, operation } = pending;
    let name = package.title;
    let status = match result {
      Ok(()) => {
        let Ok(status) = self.change_success(operation, &name);
        status
      }
      Err(failure) => {
        let Ok(notice) = self.change_failure(operation, &name, failure);

        match notice {
          Some(problem) => ChangeStatus::Failed(problem),
          None => return Ok(()),
        }
      }
    };
    self.change_feedback = Some(ChangeFeedback {
      source: package.source,
      status,
    });
    Ok(())
  }

  fn change_success(
    &mut self,
    operation: Operation,
    name: &str,
  ) -> Result<ChangeStatus, Infallible> {
    let title = match operation {
      Operation::Install => format!("{name} is installed."),
      Operation::Remove => format!("{name} was removed."),
    };
    let Ok(()) = notify(&mut self.notifications, &title, None);
    Ok(ChangeStatus::Synchronizing(operation))
  }

  fn change_failure(
    &mut self,
    operation: Operation,
    name: &str,
    failure: maintenance::Failure,
  ) -> Result<Option<Notice>, Infallible> {
    let (fault, origin) = match failure {
      maintenance::Failure::Start(fault) => (fault, FailureSource::Application),
      maintenance::Failure::Command(fault) => (fault, FailureSource::PackageManager),
    };

    match fault.kind().cmp(&io::ErrorKind::Interrupted) {
      ::core::cmp::Ordering::Equal => {
        console_core_logging::debug!("Store transaction canceled: {fault}");
        return Ok(None);
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
    }

    let Ok(title) = Self::change_failure_title(operation, name);
    let Ok(notice) = self.failure(title, &fault, origin);
    Ok(Some(notice))
  }

  fn change_failure_title(operation: Operation, name: &str) -> Result<String, Infallible> {
    Ok(match operation {
      Operation::Install => format!("{name} could not be installed."),
      Operation::Remove => format!("{name} could not be removed."),
    })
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
        let Ok(query) = self.package_size(package);

        match query {
          Some(request) => Some(request),
          None => return Ok(()),
        }
      }
      Some(DetailPage::Remove(_)) => return Ok(()),
      Some(DetailPage::Error { .. }) | None => None,
    };
    self.footprint_event(footprint::Request::Select(selection))
  }

  fn package_size(&self, package: &Package) -> Result<Option<footprint::Query>, Infallible> {
    let Ok(local) = self.local(package);
    let Ok(reading) = self.maintenance.reading();

    match (local, &package.source, self.profile_available, reading) {
      (Some(installed), _, _, _) => installed.footprint().map(Some),
      (None, Source::Nix(_), ProfileAvailability::Unavailable, InventoryRead::Pending) => {
        Ok(None)
      }
      (None, _, _, _) => Ok(Some(footprint::Query::Estimate(package.source.clone()))),
    }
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
    match ActionGroup::from(action) {
      ActionGroup::TabAction(tab) => self.tab_action(tab),
      ActionGroup::SearchAction(search) => self.search_action(search),
      ActionGroup::DetailAction(detail) => self.detail_action(detail),
      ActionGroup::PackageAction(command) => self.package_action(command),
      ActionGroup::WindowAction(window) => self.window_action(window),
    }
  }

  fn tab_action(&mut self, tab: TabAction) -> Result<WindowFlow, Infallible> {
    let Ok(()) = match tab {
      TabAction::SelectTab(position) => self.select_tab(position),
      TabAction::PreviousTab => return self.step_tab(-1),
      TabAction::NextTab => return self.step_tab(1),
      TabAction::Page(page) => self.show_page(page),
    };
    Ok(WindowFlow::Stay)
  }

  fn search_action(&mut self, search: SearchAction) -> Result<WindowFlow, Infallible> {
    match search {
      SearchAction::Search => {}
      SearchAction::ClearSearch => {
        let Ok(()) = self.clear_query();
      }
    }

    self.focus = Some(Action::Search);
    Ok(WindowFlow::Stay)
  }

  fn detail_action(&mut self, detail: DetailAction) -> Result<WindowFlow, Infallible> {
    let Ok(()) = match detail {
      DetailAction::Details(index) => return self.row_details(index),
      DetailAction::Back => match self.detail.take() {
        Some(DetailPage::Remove(local)) => self.show(DetailPage::Package(local.package)),
        None | Some(DetailPage::Package(_) | DetailPage::Error { .. }) => self.dismiss_details(),
      },
      DetailAction::DismissDetails => self.dismiss_details(),
    };
    Ok(WindowFlow::Stay)
  }

  fn row_details(&mut self, index: u32) -> Result<WindowFlow, Infallible> {
    let Ok(rows) = self.rows();
    let Ok(position) = console_core_number_conversion::index(index);

    match rows.into_iter().nth(position) {
      Some(package) => {
        self.focus = Some(Action::Details(index));
        let Ok(()) = self.show(DetailPage::Package(package));
        Ok(WindowFlow::ShowDetails)
      }
      None => Ok(WindowFlow::Stay),
    }
  }

  fn package_action(&mut self, command: PackageAction) -> Result<WindowFlow, Infallible> {
    let Ok(()) = match command {
      PackageAction::Install => self.install_selected(),
      PackageAction::Open => self.launch(),
      PackageAction::Remove => self.confirm_removal(),
      PackageAction::ConfirmRemove => self.remove_selected(),
    };
    Ok(WindowFlow::Stay)
  }

  fn window_action(&mut self, command: WindowAction) -> Result<WindowFlow, Infallible> {
    match command {
      WindowAction::SearchDetails => return self.search_details(),
      WindowAction::RetrySearch => {
        let Ok(()) = self.edit_query();
        let Ok(now) = self.clock.now();
        let Ok(_) = self.search_event(search::Request::Expedite(now));
      }
      WindowAction::Refresh => {
        let Ok(()) = self.maintain(maintenance::Request::Refresh);
      }
      WindowAction::Close => {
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

  fn search_details(&mut self) -> Result<WindowFlow, Infallible> {
    let details = self.search_problem.as_ref().and_then(|entry| {
      let text = entry.error.as_ref()?;
      Some(DetailPage::Error {
        summary: entry.title.clone(),
        text: text.clone(),
      })
    });

    match details {
      Some(detail) => {
        let Ok(()) = self.show(detail);
        Ok(WindowFlow::ShowDetails)
      }
      None => Ok(WindowFlow::Stay),
    }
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
    let Ok(close) = Identity::SCHEMA.equivalent(&self.focus, &Some(Action::Close));
    Ok(match close {
      Equivalence::Equal => Stop::Outside,
      Equivalence::Different => Stop::Tab(current),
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
        let Ok(same) = Identity::SCHEMA.equivalent(&next, &from);

        match same {
          Equivalence::Different => {
            let Ok(()) = self.select_tab(tab);
          }
          Equivalence::Equal => {}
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
    let Ok(command) = self
      .controls
      .catalogue_key(frame, press, self.focus, Action::Search);

    match command {
      Some(input) => self.catalogue_command(input, frame),
      None => Ok(WindowFlow::Stay),
    }
  }

  fn catalogue_command(
    &mut self,
    command: CatalogueKey<Action>,
    frame: &Frame,
  ) -> Result<WindowFlow, Infallible> {
    match command {
      CatalogueKey::Choose => self.choose(frame),
      CatalogueKey::Back => self.backspace(),
      CatalogueKey::Focus(focus) => {
        let Ok(()) = self.focus_target(focus, frame);
        Ok(WindowFlow::Stay)
      }
      CatalogueKey::Tabs(tabs) => self.change_tab(tabs),
      CatalogueKey::Search(key) => self.search_key(key),
    }
  }

  fn change_tab(&mut self, tabs: Tabs) -> Result<WindowFlow, Infallible> {
    match tabs {
      Tabs::Step(step) => self.step_tab(step),
      Tabs::Switch(motion) => self.switch_tab(motion),
    }
  }

  fn search_key(&mut self, key: SearchKey) -> Result<WindowFlow, Infallible> {
    match key {
      SearchKey::Focus => self.action(Action::Search),
      SearchKey::Clear => self.action(Action::ClearSearch),
      SearchKey::Leave => {
        self.focus = None;
        self.preedit = None;
        Ok(WindowFlow::Stay)
      }
      SearchKey::Type(press) => {
        self.focus = Some(Action::Search);
        let Ok(typed) = self.query.typed_press(press);
        let Ok(()) = self.query_edited(typed);
        Ok(WindowFlow::Stay)
      }
    }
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

  fn step_row(&mut self, step: i32, frame: &Frame) -> Result<(), Infallible> {
    let Ok(focus) = frame.step(self.focus, step);
    self.focus_target(focus, frame)
  }

  fn focus_target(&mut self, focus: Focus<Action>, frame: &Frame) -> Result<(), Infallible> {
    match focus {
      Focus::Control(target) => {
        self.focus = target;
        Ok(())
      }
      Focus::Row { action, scroll_by } => {
        self.preedit = None;
        self.focus = Some(action);
        self.scroll_by(scroll_by, frame)
      }
    }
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

  fn query_edited(&mut self, typed: Typed) -> Result<(), Infallible> {
    match typed {
      Typed::Edited => self.edit_query(),
      Typed::Moved | Typed::None => Ok(()),
    }
  }

  fn input(
    &mut self,
    change: TextInputChange,
  ) -> core::result::Result<(), core::convert::Infallible> {
    let Ok(focused) = Identity::SCHEMA.equivalent(&self.focus, &Some(Action::Search));

    match focused {
      Equivalence::Different => Ok(()),
      Equivalence::Equal => self.search_input(change),
    }
  }

  fn search_input(&mut self, change: TextInputChange) -> Result<(), Infallible> {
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

    self.query_edited(typed)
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
    let Ok(focused) = Identity::SCHEMA.equivalent(&self.focus, &Some(Action::Search));

    match focused {
      Equivalence::Different => {
        return Ok(None);
      }
      Equivalence::Equal => {}
    }

    let Ok(parts) = TextParts::from_field(&self.query);
    let Ok(input) = parts.plain_input(frame.caret, 1);
    Ok(Some(input))
  }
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
  let Ok(controls) = Input::for_application(APP_ID);
  let shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, controls))?;
  let theme = Theme::new()?;
  surface.perform(Surface::configured())?;
  let initial = StoreWindow {
    edit_menu: FieldMenu::default(),
    shop,
    theme,
    surface,
    frame: Frame::default(),
    drawing: Drawing::Pending,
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
  content: WindowContent,
}

impl StoreWindow {
  fn turn(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    let Ok(advance) = self.shop.advance();
    let Ok(()) = self.update_catalogue(advance);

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

    self.wait_for_input()
  }

  fn update_catalogue(&mut self, advance: Editing) -> Result<(), Infallible> {
    match advance {
      Editing::Updated => {
        let Ok(()) = self.shop.controls.catalogue_changed();
        self.drawing = Drawing::Pending;
      }
      Editing::Unchanged => {}
    }

    Ok(())
  }

  fn wait_for_input(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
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

    self.dispatch_input()
  }

  fn dispatch_input(&mut self) -> Result<WindowFlow, Box<dyn std::error::Error>> {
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
        let Ok(()) = self.shop.controls.reset_keys();
        let Ok(()) = self.shop.controls.cancel_pointer();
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
      let Ok(()) = self.layout_for_key(position);
      let Ok(result) = self.catalogue_key(key);

      match result {
        WindowFlow::Close | WindowFlow::ShowDetails => return Ok(result),
        WindowFlow::Stay => self.drawing = Drawing::Pending,
      }
    }

    self.catalogue_events_keyboard_focus()
  }

  fn layout_for_key(&mut self, position: u32) -> Result<(), Infallible> {
    match position {
      0 => Ok(()),
      1.. => {
        let Ok(logical) = self.surface.logical();

        match logical {
          Some(room) => self.layout(room),
          None => Ok(()),
        }
      }
    }
  }

  fn catalogue_key(&mut self, key: PhysicalKeyPress) -> Result<WindowFlow, Infallible> {
    let Ok(search) = self.frame.canvas.targets.area_of(Action::Search);
    let Ok(logical) = self.surface.logical();
    let handled = match (self.shop.focus, search, logical) {
      (Some(Action::Search), Some(area), Some(room)) => {
        let Ok(typed) =
          self
            .edit_menu
            .key(&mut self.shop.query, key.translated, (area.origin, room));
        typed
      }
      _ => None,
    };

    match handled {
      Some(typed) => {
        let Ok(()) = self.menu_edited(typed);
        Ok(WindowFlow::Stay)
      }
      None => self.shop.keyboard(key, &self.frame),
    }
  }

  fn catalogue_events_keyboard_focus(
    &mut self,
  ) -> Result<WindowFlow, Box<dyn std::error::Error>> {
    let Ok(focus) = self.surface.keyboard_focus();

    let pointers = self.catalogue_events_pointers(focus)?;

    for event in pointers {
      let Ok(result) = self.pointer(event);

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
      KeyboardFocus::Elsewhere => {
        let Ok(()) = self.shop.controls.reset_keys();
      }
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
    let Ok(()) = self.shop.controls.reset();
    let Ok(details) = DetailView::new();
    self.content = WindowContent::Details(Box::new(details));
    Ok(())
  }

  fn return_to_catalogue(&mut self) -> Result<(), Infallible> {
    let Ok(()) = self.shop.controls.reset();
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

    let Ok(frame) = Identity::SCHEMA.equivalent(&self.drawing, &drawing);

    match frame {
      Equivalence::Equal => return Ok(()),
      Equivalence::Different => {}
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

  fn pointer(&mut self, event: PointerEvent) -> Result<WindowFlow, Infallible> {
    let Ok(action) = self.shop.controls.catalogue_pointer(
      &self.frame,
      event,
      &mut self.edit_menu,
      &mut self.shop.query,
    );

    match action {
      Some(PointerAction::Activate(target)) => {
        let Ok(flow) = self.shop.action(target);
        self.drawing = Drawing::Pending;
        return Ok(flow);
      }
      Some(PointerAction::MoveWindow) => {
        let Ok(()) = self.surface.move_window();
      }
      Some(PointerAction::Edited(typed)) => {
        let Ok(()) = self.menu_edited(typed);
      }
      Some(PointerAction::Scroll(scroll)) => {
        let Ok(()) = self.scroll(scroll);
      }
      None => {}
    }

    Ok(WindowFlow::Stay)
  }

  fn scroll(&mut self, scroll: Scroll) -> Result<(), Infallible> {
    let updated = match scroll {
      Scroll::By(pixels) => {
        let Ok(()) = self.shop.scroll_by(pixels, &self.frame);
        Editing::Updated
      }
      Scroll::To(next) => {
        let Ok(()) = self.shop.scroll_to(next, &self.frame);
        Editing::Updated
      }
      Scroll::Wheel(by) => {
        let Ok(changed) = self.shop.wheel(by, self.frame.canvas.max_scroll);
        changed
      }
    };

    match updated {
      Editing::Updated => self.drawing = Drawing::Pending,
      Editing::Unchanged => {}
    }

    Ok(())
  }
}

fn install_job(key: &str) -> Result<ExitCode, Infallible> {
  Ok(match installation::perform(key) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("installing package: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn main() -> ExitCode {
  let args: Vec<_> = std::env::args().skip(1).collect();

  match (args.first().map(String::as_str), args.as_slice()) {
    (
      Some(console_operating_system::program_runtime::background_job::queue::WORKER),
      [_, key],
    ) => {
      let Ok(exit) = install_job(key);
      return exit;
    }
    _ => {}
  }

  let help = args.iter().find_map(|arg| match arg.as_str() {
    "--help" | "-h" => Some(()),
    _ => None,
  });

  match help {
    Some(()) => {
      println!(
        "console-application-software-store\n\nOpen the Console package store with console-application-software-store."
      );
      ExitCode::SUCCESS
    }
    None => {
      let Ok(exit) = launch_store();
      exit
    }
  }
}

fn launch_store() -> Result<ExitCode, Infallible> {
  Ok(match open() {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("console-application-software-store: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimits, WithinLimitsAdd};
  use console_core_geometry::Point;
  use console_panel_user_interface::canvas::FocusDirection;
  use console_panel_user_interface::ui::surface::{KeyPress, KeyPressKind, Keysym};
  use std::path::{Component, Path, PathBuf};

  use console_device_locations::{Base, LocalPlaces};
  use console_core_schema::Effect;
  use console_panel_user_interface::ui::shapes::{Shape, text_runs};
  use console_operating_system_waiting::{Outcome, Ready, Schedule, until_handed};

  fn label(frame: &Frame, message: &str) -> Result<Option<Point<i32>>, Infallible> {
    let Ok(mut runs) = text_runs(&frame.canvas.shapes);
    Ok(runs.find_map(|run| {
      let Ok(point) = Identity::SCHEMA.when_equivalent(&run.said.as_str(), &message, || run.at);
      point
    }))
  }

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
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);

    for mark in [
      console_panel_user_interface::marks::BEFORE,
      console_panel_user_interface::marks::AFTER,
      console_panel_user_interface::marks::SHUT,
    ] {
      assert!(matches!(label(&frame, mark), Ok(Some(_))));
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
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    let zen = Package {
      source: Source::Pacman("zen-browser-bin".to_owned()),
      title: "Zen Browser".to_owned(),
      description: "Browse the web".to_owned(),
      version: String::new(),
    };
    let Ok(local) = Local::packaged(zen.clone(), None);
    shop.installed = vec![local];
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
    assert!(matches!(
      label(&frame, "No installed packages match"),
      Ok(Some(_))
    ));

    let Ok(_) = shop.action(Action::Page(Page::Browse));
    assert_eq!(shop.query(), Ok(""));
    let Ok(browse_query) = TextField::holding("obs");
    shop.query = browse_query;
    let Ok(()) = shop.edit_query();
    let Ok(rows) = shop.rows();
    let Ok(studio) =
      console_core_schema::first_by_key(&rows, "OBS Studio", |package| package.title.as_str())
        .run(&mut ());
    assert!(studio.is_some());
    Ok(())
  }

  #[test]
  fn suggestions_and_installed_rows_match_the_same_words() -> io::Result<()> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    let Ok(all) = catalogue::featured();
    shop.installed = all
      .iter()
      .map(|package| {
        let Ok(local) = Local::packaged(package.clone(), None);
        local
      })
      .collect();
    let Ok(()) = shop.show_page(Page::Installed);

    for text in ["  MIX  obs-STU  ", "obs-studio missing", "   "] {
      let Ok(field) = TextField::holding(text);
      shop.query = field;
      let Ok(()) = shop.edit_query();
      let Ok(suggestions) = catalogue::suggested(text);
      assert_eq!(shop.rows(), Ok(suggestions), "{text}");
    }

    assert_eq!(shop.rows(), Ok(all));
    let Ok(matched) = catalogue::suggested("  MIX  obs-STU  ");
    assert_eq!(matched.len(), 1);
    assert_eq!(
      matched.first().map(|row| row.title.as_str()),
      Some("OBS Studio")
    );
    let Ok(missing) = catalogue::suggested("obs-studio missing");
    assert!(missing.is_empty());
    Ok(())
  }

  #[test]
  fn browse_results_start_directly_below_search() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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

    for mark in ["▶", "✦", "▦", "›_"] {
      assert_eq!(label(&frame, mark), Ok(None));
    }

    Ok(())
  }

  fn schedule_aur(shop: &mut Shop, now: Instant) -> Result<(), Infallible> {
    let Ok(_) = shop.search_event(search::Request::Edit {
      query: "zen".to_owned(),
      managers: BTreeSet::from([Manager::Aur]),
      now,
    });
    let Ok(_) = shop.search_event(search::Request::Expedite(now));
    Ok(())
  }

  #[test]
  fn removing_a_source_keeps_its_late_replies_out_of_the_store() -> io::Result<()> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    let Ok(now) = shop.clock.now();
    let Ok(()) = schedule_aur(&mut shop, now);
    let Ok(effects) = shop.search_effects(search::Request::Poll(now));
    let id = match effects.as_slice() {
      [
        search::Effect::Query {
          manager: Manager::Aur,
          id,
          ..
        },
      ] => *id,
      _ => return Err(io::Error::other("Expected an AUR worker request")),
    };
    let Ok(()) = shop.update_profile(sources::Inventory {
      nix: Installed::No,
      profile: Ok(Vec::new()),
      catalogue: Catalogue::default(),
      pacman_changes: Installed::No,
      terminal: Installed::No,
    });
    shop.focus = Some(Action::Details(0));
    let Ok(()) = shop.receive(Reply::Search(
      Manager::Aur,
      id,
      Err(io::Error::other("old")),
    ));
    let Ok(()) = shop.receive(Reply::Search(Manager::Aur, id, Ok(Matches::default())));
    assert!(shop.results.is_empty());
    assert!(shop.search_problem.is_none());
    assert!(shop.notifications.posted.is_empty());
    assert_eq!(shop.focus, Some(Action::Details(0)));
    assert!(shop.searching() == Ok(SearchStatus::Ready));
    Ok(())
  }

  #[test]
  fn a_rejected_search_releases_the_manager_and_reports_one_failure() -> io::Result<()> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    let Ok(now) = shop.clock.now();
    let Ok(()) = schedule_aur(&mut shop, now);
    let workers = shop.workers.take();
    let Ok(_) = shop.search_event(search::Request::Poll(now));
    let Ok(_) = shop.search_event(search::Request::Poll(now));
    shop.workers = workers;
    assert!(shop.searching() == Ok(SearchStatus::Ready));
    assert_eq!(shop.notifications.posted.len(), 1);
    let problem = shop
      .search_problem
      .as_ref()
      .map(|notice| notice.title.as_str());
    assert_eq!(problem, Some("AUR search could not start."));
    let Ok(()) = schedule_aur(&mut shop, now);
    let Ok(retry) = shop.search_effects(search::Request::Poll(now));
    assert!(matches!(
      retry.as_slice(),
      [search::Effect::Query {
        manager: Manager::Aur,
        ..
      }]
    ));
    Ok(())
  }

  #[test]
  fn failed_search_shows_an_error_and_keeps_the_original_diagnostic()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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

    check_search_retry(&shop)?;
    let Ok(_) = shop.action(Action::SearchDetails);
    assert!(matches!(&shop.detail, Some(DetailPage::Error { text, .. }) if text == diagnostic));

    Ok(())
  }

  fn check_search_retry(shop: &Shop) -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(shop, WINDOW, &theme);
    assert!(matches!(
      label(&frame, "Nixpkgs search failed."),
      Ok(Some(_))
    ));
    let Ok(position) = label(&frame, console_panel_user_interface::marks::RELOAD);
    let icon = position.ok_or("Missing retry icon")?;
    let Ok(retry) = frame.canvas.targets.action(Point {
      x: f64::from(icon.x),
      y: f64::from(icon.y),
    });
    assert_eq!(retry, Some(Action::RetrySearch));
    assert_eq!(label(&frame, "No featured matches"), Ok(None));

    Ok(())
  }

  #[test]
  fn zen_uses_its_pacman_actions_without_a_nix_profile() -> Result<(), Box<dyn std::error::Error>>
  {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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
    assert!(matches!(label(&installed, "Remove"), Ok(Some(_))));
    let Ok(_) = shop.action(Action::Remove);
    assert!(
      matches!(&shop.detail, Some(DetailPage::Remove(selected)) if selected.package.source == source)
    );

    shop.installed.clear();
    let Ok(_) = shop.action(Action::Back);
    let available = details(&shop, &theme)?;
    assert!(matches!(label(&available, "Install"), Ok(Some(_))));

    Ok(())
  }

  fn check_tab_order(frame: &Frame) -> Result<(), Box<dyn std::error::Error>> {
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

    check_painting(frame)?;
    Ok(())
  }

  #[test]
  fn browse_lists_obs_as_a_regular_package_row() -> Result<(), Box<dyn std::error::Error>> {
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
    shop.nix_available = Installed::Yes;
    let theme = Theme::new()?;
    let Ok(frame) = view::draw(&shop, WINDOW, &theme);

    for shape in &frame.canvas.shapes {
      assert!(!matches!(shape, Shape::Picture(_) | Shape::Cropped(_)));
    }

    let entry = frame.entries.first().ok_or("Missing OBS row")?;
    let (featured, area) = *entry;
    assert_eq!(featured, Action::Details(0));
    let point = Point {
      x: f64::from(area.origin.x.within_limits_add(20)),
      y: f64::from(area.origin.y.within_limits_add(20)),
    };
    let Ok(hit) = frame.canvas.targets.action(point);
    assert_eq!(hit, Some(featured));
    check_tab_order(&frame)?;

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
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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
    let Ok(mut runs) = text_runs(&frame.canvas.shapes);
    let clear_label = runs.find_map(|run| match (run.said.as_str(), run.at.y) {
      (console_panel_user_interface::marks::SHUT, 64..) => Some(run.at),
      _ => None,
    });
    assert!(clear_label.is_some());
    assert!(matches!(label(&frame, "/"), Ok(Some(_))));
    let Ok(slash) = key(Keysym::slash);
    let Ok(_) = shop.keyboard(slash, &frame);
    assert_eq!(shop.query(), Ok("obs/"));
    Ok(())
  }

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

    for [_, _, _, alpha] in rgba {
      assert_eq!(*alpha, 255);
    }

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
        console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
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

      for part in self.root.components() {
        assert_ne!(part, Component::ParentDir);
      }

      for path in [&self.store, &self.nix_state, &self.xdg_state] {
        let remainder = path.strip_prefix(&self.root);
        assert!(matches!(remainder, Ok(relative) if relative != Path::new("")));

        for part in path.components() {
          assert_ne!(part, Component::ParentDir);
        }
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
    assert!(matches!(shop.local(&studio), Ok(None)));

    let Ok(query) = TextField::holding("obs");
    shop.query = query;
    let Ok(()) = shop.edit_query();
    wait_for(&mut shop, FixtureWait::Search)?;
    assert_eq!(
      shop.results.get(&Manager::Nix).map(|matches| matches.total),
      Some(1)
    );

    let Ok(results) = shop.rows();
    let Ok(found) = Identity::SCHEMA
      .first_by_key(&results, &studio.source, |package| &package.source)
      .run(&mut ());
    let search_result = found.ok_or("Missing OBS Studio search result")?;
    let Ok(()) = shop.show(DetailPage::Package(search_result.clone()));
    let Ok(_install) = shop.action(Action::Install);
    check_search_result(&mut shop, studio, search_result)
  }

  #[cfg(test)]
  fn prepare_shop() -> Result<Shop, Box<dyn std::error::Error>> {
    let fixture = NixFixture::configured()?;
    let Ok(()) = fixture.ensure_isolation();
    let mut shop = HostWorkers::run(Shop::new(&SystemMonotonicClock, Input::default()))?;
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
    assert!(matches!(shop.local(&studio), Ok(None)));
    Ok(())
  }

  #[derive(Debug)]
  enum FixtureWait {
    Profile,
    Search,
    Change,
    Launch,
  }

  impl FixtureWait {
    fn ready(&self, fixture: &Shop) -> Result<Ready, console_core_state_machine::Never> {
      Ok(match self {
        FixtureWait::Profile => {
          let Ok(reading) = fixture.maintenance.reading();

          match reading {
            InventoryRead::Idle => Ready::Yes,
            InventoryRead::Pending => Ready::NotYet,
          }
        }
        FixtureWait::Search => {
          let Ok(status) = fixture.searching();

          match status {
            SearchStatus::Ready => Ready::Yes,
            SearchStatus::Searching => Ready::NotYet,
          }
        }
        FixtureWait::Change => {
          let Ok(change) = fixture.maintenance.package_change();
          let Ok(reading) = fixture.maintenance.reading();

          match (change, reading) {
            (PackageChange::Idle, InventoryRead::Idle) => Ready::Yes,
            (PackageChange::Pending, _) | (_, InventoryRead::Pending) => Ready::NotYet,
          }
        }
        FixtureWait::Launch => match fixture.launching {
          LaunchStatus::Idle => Ready::Yes,
          LaunchStatus::Opening => Ready::NotYet,
        },
      })
    }
  }

  fn wait_for(shop: &mut Shop, event: FixtureWait) -> io::Result<()> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(20), Duration::from_millis(20));
    let Ok(outcome) =
      console_operating_system_waiting::clock::LiveClock::run(until_handed(patience, shop, |fixture| {
        let Ok(_advance) = fixture.advance();
        event.ready(fixture)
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
