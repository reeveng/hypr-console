//! Where the panel is standing, and how the home grid steps.
//!
//! Most of these tabs hold nothing between one drawing and the next: they ask
//! the machine what the sound, the radios and the battery are doing and draw
//! the answer. Three of them go deeper -- Language into which words the machine
//! is in, which alphabets the keyboard types and which one the paddle listens
//! for, Setup into which browser search, where the hour is kept and what opens
//! each kind of file, and Bluetooth into one device at a time -- and the rule
//! worth writing down is where B lands.
//!
//! One state for the whole card, and three pages reading it. `under` is what
//! keeps that honest: a page asked to draw while the standing place belongs to
//! another tab draws its own top rows rather than someone else\'s list. The
//! alternative was a state per page, which is three things to keep in step
//! where the panel only ever stands in one place at a time.
//! Backing out of a page puts the thumb on the row that opened it rather than
//! at the top, because the row that opened it is what someone was looking at.
//! The same actor holds the active Wi-Fi QR selection independently of the
//! current tab destination.
//!
//! A device is carried here by address rather than by the row it was on. The
//! Bluetooth list is the one list on this panel that changes underneath the
//! thumb: a scan adds strangers and bluez drops the ones it stops hearing, so
//! the fourth row is not the same device it was a second ago and a page opened
//! by number would be a page about whoever moved into that place. The row is
//! carried too, but only to stand on when the page closes, which is a guess
//! that costs nothing when it is wrong.
//!
//! A device can also leave while its own page is up -- forgotten from that
//! page, or dropped by bluez when a scan ends -- and the tab draws the list
//! again when the address it is standing on names nothing. Forgetting says so
//! here as it goes; the other way leaves the page standing on a device that is
//! gone, which costs the one B press that puts it right.
//!
//! The home grid is here for a different reason. Stepping it is arithmetic on
//! someone's screen -- one column fewer or one row more -- and it was
//! written twice inside two closures with no test on either. The file it ends
//! up in is written by the binary, because where someone's home is is not
//! something this may look up.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_media_access_control_addresses::Address;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_application_home_screen::shape::Shape;

pub const SEARCH: u32 = 0;

pub const WHERE: u32 = 1;

pub const CLOCK: u32 = 2;

pub const CALLED: u32 = 3;

const QUICK_WORKSPACE: u32 = 7;

pub const FIRST_KIND: u32 = 8;

pub const SAYS: u32 = 0;

pub const TYPES: u32 = 1;

pub const DICTATION: u32 = 2;

pub const DEEPER: u32 = 2;

pub const MEETING: u32 = 1;

const WALLPAPER_SETS: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
  pub address: Address,
  pub at: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deeper {
  pub name: String,
  pub at: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardMenu {
  Closed,
  Open,
  Install,
  Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperView {
  Pictures,
  Picture(Deeper),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
  Settings,
  Search,
  Kind(u32),
  QuickWorkspace,
  QuickWorkspaceApps(Deeper),
  Meeting(Meeting),
  Dictation,
  Languages,
  Language(Deeper),
  Alphabets(KeyboardMenu),
  Zones,
  Zone(Deeper),
  Clock,
  Wallpaper(WallpaperView),
}

pub enum Section<'a> {
  Setup(Setup<'a>),
  LanguagePage(LanguagePage<'a>),
  TimePage(TimePage<'a>),
  Background(Background<'a>),
}

pub enum Setup<'a> {
  Settings,
  Search,
  Kind(&'a u32),
  QuickWorkspace,
  QuickWorkspaceApps(&'a Deeper),
  Meeting(&'a Meeting),
}

pub enum LanguagePage<'a> {
  Dictation,
  Languages,
  Language(&'a Deeper),
  Alphabets(&'a KeyboardMenu),
}

pub enum TimePage<'a> {
  Zones,
  Zone(&'a Deeper),
  Clock,
}

pub enum Background<'a> {
  Wallpaper(&'a WallpaperView),
}

impl<'a> From<&'a Destination> for Section<'a> {
  fn from(message: &'a Destination) -> Self {
    match message {
      Destination::Settings => Self::Setup(Setup::Settings),
      Destination::Search => Self::Setup(Setup::Search),
      Destination::Kind(at) => Self::Setup(Setup::Kind(at)),
      Destination::QuickWorkspace => Self::Setup(Setup::QuickWorkspace),
      Destination::QuickWorkspaceApps(workspace) => {
        Self::Setup(Setup::QuickWorkspaceApps(workspace))
      }
      Destination::Meeting(device) => Self::Setup(Setup::Meeting(device)),
      Destination::Dictation => Self::LanguagePage(LanguagePage::Dictation),
      Destination::Languages => Self::LanguagePage(LanguagePage::Languages),
      Destination::Language(language) => Self::LanguagePage(LanguagePage::Language(language)),
      Destination::Alphabets(menu) => Self::LanguagePage(LanguagePage::Alphabets(menu)),
      Destination::Zones => Self::TimePage(TimePage::Zones),
      Destination::Zone(zone) => Self::TimePage(TimePage::Zone(zone)),
      Destination::Clock => Self::TimePage(TimePage::Clock),
      Destination::Wallpaper(view) => Self::Background(Background::Wallpaper(view)),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsEvent {
  Opened(Destination),
  SetWorkspaceApp(console_compositor::quick_workspace::Assignment),
  Back,
  SelectDisplay(String),
  ShowNetwork(crate::wifi::Network),
  HideNetwork,
  Across { shape: Shape, step: i32 },
  Down { shape: Shape, step: i32 },
}

enum Change {
  Page(Page),
  Selection(Selection),
  Grid(Grid),
}

enum Page {
  Opened(Destination),
  SetWorkspaceApp(console_compositor::quick_workspace::Assignment),
  Back,
}

enum Selection {
  SelectDisplay(String),
  ShowNetwork(crate::wifi::Network),
  HideNetwork,
}

enum Grid {
  Across { shape: Shape, step: i32 },
  Down { shape: Shape, step: i32 },
}

impl From<SettingsEvent> for Change {
  fn from(message: SettingsEvent) -> Self {
    match message {
      SettingsEvent::Opened(destination) => Self::Page(Page::Opened(destination)),
      SettingsEvent::SetWorkspaceApp(assignment) => Self::Page(Page::SetWorkspaceApp(assignment)),
      SettingsEvent::Back => Self::Page(Page::Back),
      SettingsEvent::SelectDisplay(connector) => {
        Self::Selection(Selection::SelectDisplay(connector))
      }
      SettingsEvent::ShowNetwork(network) => Self::Selection(Selection::ShowNetwork(network)),
      SettingsEvent::HideNetwork => Self::Selection(Selection::HideNetwork),
      SettingsEvent::Across { shape, step } => Self::Grid(Grid::Across { shape, step }),
      SettingsEvent::Down { shape, step } => Self::Grid(Grid::Down { shape, step }),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsEffect {
  Replace(u32),
  SaveWorkspaceApp(console_compositor::quick_workspace::Assignment),
  HomeScreen(Shape),
  DisplaySelected,
  NetworkShown,
  NetworkHidden,
}

impl EffectDependencies for SettingsEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Replace(_) => &[Service::Panels],
      Self::HomeScreen(_) => &[Service::Panels],
      Self::SaveWorkspaceApp(_) => &[Service::Panels],
      Self::DisplaySelected | Self::NetworkShown | Self::NetworkHidden => &[],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
  Language,
  Configuration,
  Wallpaper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
  Yes,
  No,
}

pub struct Settings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsState {
  pub destination: Destination,
  pub display: Option<String>,
  pub shared_network: Option<crate::wifi::Network>,
}

#[doc = "Owner = Settings navigation actor"]
#[doc = "Lifetime = 1 open settings window"]
#[doc = "Cost = 1 effect per navigation request"]
#[doc = "Failure = Hiding a network after the selection has cleared has no effect."]
#[doc = "Recovery = Opening a section or going back restores its selected row."]
#[doc = "Late events = The panel serializes selection changes and ignores repeated network dismissals."]
#[doc = "Authorize Initialize by settings host -> none"]
#[doc = "Authorize Opened by settings panel -> Replace"]
#[doc = "Authorize Back by settings panel -> Replace"]
#[doc = "Authorize SetWorkspaceApp by workspace picker -> SaveWorkspaceApp"]
#[doc = "Authorize SelectDisplay by display picker -> DisplaySelected"]
#[doc = "Authorize ShowNetwork by network list -> NetworkShown"]
#[doc = "Authorize HideNetwork by network details -> NetworkHidden"]
#[doc = "Authorize Across by home screen controls -> HomeScreen"]
#[doc = "Authorize Down by home screen controls -> HomeScreen"]
impl SingleEffectMachine for Settings {
  type Input = ();
  type State = SettingsState;
  type Request = SettingsEvent;
  type Effect = SettingsEffect;

  fn initialize(
    _input: &(),
    _previous: Option<SettingsState>,
  ) -> Result<SingleTransition<SettingsState, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: SettingsState {
        destination: Destination::Settings,
        display: None,
        shared_network: None,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: SettingsState,
    event: SettingsEvent,
  ) -> Result<SingleTransition<SettingsState, Self::Effect>, Never> {
    let Ok(effect) = match Change::from(event) {
      Change::Page(page) => state.navigate(page).map(Some),
      Change::Selection(selection) => state.select(selection),
      Change::Grid(grid) => grid.resize().map(Some),
    };

    Ok(SingleTransition { state, effect })
  }
}

impl SettingsState {
  fn navigate(&mut self, page: Page) -> Result<SettingsEffect, Never> {
    Ok(match page {
      Page::Opened(onto) => {
        let Ok(at) = standing_on(&onto);
        self.destination = onto;
        SettingsEffect::Replace(at)
      }
      Page::SetWorkspaceApp(assignment) => SettingsEffect::SaveWorkspaceApp(assignment),
      Page::Back => {
        let Ok((destination, row)) = self.back();
        self.destination = destination;
        SettingsEffect::Replace(row)
      }
    })
  }

  fn back(&self) -> Result<(Destination, u32), Never> {
    Ok(match Section::from(&self.destination) {
      Section::LanguagePage(LanguagePage::Alphabets(KeyboardMenu::Open)) => {
        (Destination::Alphabets(KeyboardMenu::Closed), DEEPER)
      }
      Section::LanguagePage(LanguagePage::Alphabets(
        KeyboardMenu::Install | KeyboardMenu::Remove,
      )) => (Destination::Alphabets(KeyboardMenu::Open), DEEPER),
      Section::Background(Background::Wallpaper(WallpaperView::Picture(picture))) => {
        (Destination::Wallpaper(WallpaperView::Pictures), picture.at)
      }
      Section::Setup(Setup::QuickWorkspaceApps(workspace)) => {
        (Destination::QuickWorkspace, workspace.at)
      }
      Section::Setup(_)
      | Section::LanguagePage(_)
      | Section::TimePage(_)
      | Section::Background(_) => {
        let Ok(row) = row_of(&self.destination);
        (Destination::Settings, row)
      }
    })
  }

  fn select(&mut self, selection: Selection) -> Result<Option<SettingsEffect>, Never> {
    Ok(match selection {
      Selection::ShowNetwork(network) => {
        self.shared_network = Some(network);
        Some(SettingsEffect::NetworkShown)
      }
      Selection::SelectDisplay(connector) => {
        self.display = Some(connector);
        Some(SettingsEffect::DisplaySelected)
      }
      Selection::HideNetwork => self
        .shared_network
        .take()
        .map(|_| SettingsEffect::NetworkHidden),
    })
  }
}

impl Grid {
  fn resize(self) -> Result<SettingsEffect, Never> {
    let Ok(resized) = match self {
      Self::Across { shape, step } => {
        let Ok(columns) = step_index(shape.columns, step);
        shape.with_columns(columns)
      }
      Self::Down { shape, step } => {
        let Ok(rows) = step_index(shape.rows, step);
        shape.with_rows(rows)
      }
    };

    Ok(SettingsEffect::HomeScreen(resized))
  }
}

pub fn row_of(onto: &Destination) -> Result<u32, Never> {
  match Section::from(onto) {
    Section::Setup(page) => page.row(),
    Section::LanguagePage(page) => page.row(),
    Section::TimePage(page) => page.row(),
    Section::Background(Background::Wallpaper(WallpaperView::Pictures)) => Ok(WALLPAPER_SETS),
    Section::Background(Background::Wallpaper(WallpaperView::Picture(picture))) => Ok(picture.at),
  }
}

impl Setup<'_> {
  fn row(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Settings | Self::Search => SEARCH,
      Self::Kind(at) => FIRST_KIND.within_limits_add(*at),
      Self::QuickWorkspace => QUICK_WORKSPACE,
      Self::QuickWorkspaceApps(workspace) => workspace.at,
      Self::Meeting(device) => device.at,
    })
  }
}

impl LanguagePage<'_> {
  fn row(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Dictation => DICTATION,
      Self::Languages => SAYS,
      Self::Language(language) => language.at,
      Self::Alphabets(_) => TYPES,
    })
  }
}

impl TimePage<'_> {
  fn row(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Zones => WHERE,
      Self::Zone(zone) => zone.at,
      Self::Clock => CLOCK,
    })
  }
}

fn standing_on(onto: &Destination) -> Result<u32, Never> {
  match Section::from(onto) {
    Section::Setup(Setup::Meeting(_)) => Ok(MEETING),
    Section::Setup(_)
    | Section::LanguagePage(_)
    | Section::TimePage(_)
    | Section::Background(_) => Ok(DEEPER),
  }
}

pub fn closes(onto: &Destination) -> Result<Closes, Never> {
  match Section::from(onto) {
    Section::Setup(Setup::Settings) => Ok(Closes::Yes),
    Section::Setup(_)
    | Section::LanguagePage(_)
    | Section::TimePage(_)
    | Section::Background(_) => Ok(Closes::No),
  }
}

pub fn under(onto: &Destination) -> Result<Under, Never> {
  match Section::from(onto) {
    Section::LanguagePage(_) => Ok(Under::Language),
    Section::Background(_) => Ok(Under::Wallpaper),
    Section::Setup(_) | Section::TimePage(_) => Ok(Under::Configuration),
  }
}

fn step_index(now: u32, step: i32) -> Result<u32, Never> {
  match step {
    1.. => Ok(now.within_limits_add(1)),
    ..=0 => Ok(now.within_limits_subtract(1)),
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use console_core_state_machine::{Queued, run};

  use super::*;

  type Ran = (Destination, Vec<SettingsEffect>);

  fn ran(heard: &[SettingsEvent]) -> Result<Ran, Never> {
    let Ok(told) = run::<Queued<Settings>>(&(), heard);
    let Ok(effects) = told.effects();

    Ok((told.state.destination, effects))
  }

  const A_DEVICE: Address = Address([0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);

  #[test]
  fn hiding_a_shared_network_keeps_the_current_tab_destination() {
    let network = crate::wifi::Network {
      name: "Home".to_string(),
      association: crate::wifi::Association::Connected,
      signal: 80,
      band: crate::wifi::Band::FiveGigahertz,
      security: crate::wifi::Security::Secured,
    };
    let events = [
      SettingsEvent::ShowNetwork(network.clone()),
      SettingsEvent::Opened(Destination::Search),
    ];
    let Ok(open) = run::<Queued<Settings>>(&(), &events);
    assert_eq!(open.state.destination, Destination::Search);
    assert_eq!(open.state.shared_network, Some(network));

    let Ok(closed) = Settings::handle(open.state, SettingsEvent::HideNetwork);
    assert_eq!(closed.state.destination, Destination::Search);
    assert_eq!(closed.state.shared_network, None);
    assert_eq!(closed.effect, Some(SettingsEffect::NetworkHidden));

    let Ok(repeated) = Settings::handle(closed.state, SettingsEvent::HideNetwork);
    assert_eq!(repeated.state.destination, Destination::Search);
    assert_eq!(repeated.effect, None);
  }

  #[test]
  fn keyboard_actions_back_out_one_level_at_a_time() {
    for action in [KeyboardMenu::Install, KeyboardMenu::Remove] {
      let Ok(initial) = Settings::initialize(&(), None);
      let open = SettingsEvent::Opened(Destination::Alphabets(action));
      let Ok(active) = Settings::handle(initial.state, open);
      let mut state = active.state;

      for (destination, row) in [
        (Destination::Alphabets(KeyboardMenu::Open), DEEPER),
        (Destination::Alphabets(KeyboardMenu::Closed), DEEPER),
        (Destination::Settings, TYPES),
      ] {
        let Ok(back) = Settings::handle(state, SettingsEvent::Back);
        assert_eq!(back.state.destination, destination);
        assert_eq!(back.effect, Some(SettingsEffect::Replace(row)));
        state = back.state;
      }
    }
  }

  #[test]
  fn backing_out_lands_on_the_row_that_opened_it() {
    let Ok((state, effects)) = ran(&[
      SettingsEvent::Opened(Destination::Kind(3)),
      SettingsEvent::Back,
    ]);

    assert_eq!(state, Destination::Settings);
    assert_eq!(
      effects.last(),
      Some(&SettingsEffect::Replace(FIRST_KIND.within_limits_add(3)))
    );

    let Ok((_state, dictation)) = ran(&[
      SettingsEvent::Opened(Destination::Dictation),
      SettingsEvent::Back,
    ]);

    assert_eq!(dictation.last(), Some(&SettingsEffect::Replace(DICTATION)));
  }

  #[test]
  fn workspace_apps_emit_a_save_and_return_to_the_workspace_row() {
    let assignment = console_compositor::quick_workspace::Assignment {
      workspace: "Notes".to_owned(),
      id: "notes.desktop".to_owned(),
      classes: vec!["notes".to_owned()],
      selection: console_compositor::quick_workspace::AppSelection::Include,
    };
    let Ok((state, effects)) = ran(&[
      SettingsEvent::Opened(Destination::QuickWorkspace),
      SettingsEvent::Opened(Destination::QuickWorkspaceApps(Deeper {
        name: assignment.workspace.clone(),
        at: 4,
      })),
      SettingsEvent::SetWorkspaceApp(assignment.clone()),
      SettingsEvent::Back,
    ]);

    assert_eq!(state, Destination::QuickWorkspace);
    assert!(effects.contains(&SettingsEffect::SaveWorkspaceApp(assignment)));
    assert_eq!(effects.last(), Some(&SettingsEffect::Replace(4)));
  }

  #[test]
  fn wallpaper_rules_return_to_the_picture_that_was_edited() {
    let Ok((state, effects)) = ran(&[
      SettingsEvent::Opened(Destination::Wallpaper(WallpaperView::Picture(Deeper {
        name: "star-ride".to_string(),
        at: 4,
      }))),
      SettingsEvent::Back,
    ]);

    assert_eq!(state, Destination::Wallpaper(WallpaperView::Pictures));
    assert_eq!(effects.last(), Some(&SettingsEffect::Replace(4)));
    let Ok((state_2, effects_2)) = ran(&[SettingsEvent::Opened(state), SettingsEvent::Back]);
    assert_eq!(state_2, Destination::Settings);
    assert_eq!(
      effects_2.last(),
      Some(&SettingsEffect::Replace(WALLPAPER_SETS))
    );
  }

  #[test]
  fn opening_one_stands_the_thumb_where_the_choices_start() {
    let Ok((_state, effects)) = ran(&[SettingsEvent::Opened(Destination::Search)]);

    assert_eq!(effects, vec![SettingsEffect::Replace(DEEPER)]);
  }

  #[test]
  fn b_leaves_the_panel_only_from_the_top() {
    let meeting = Meeting {
      address: A_DEVICE,
      at: 4,
    };

    assert_eq!(closes(&Destination::Settings), Ok(Closes::Yes));
    assert_eq!(closes(&Destination::Search), Ok(Closes::No));
    assert_eq!(closes(&Destination::Kind(0)), Ok(Closes::No));
    assert_eq!(closes(&Destination::Meeting(meeting)), Ok(Closes::No));
  }

  #[test]
  fn a_device_is_still_the_same_device_when_the_list_has_moved_under_it() {
    let meeting = Meeting {
      address: A_DEVICE,
      at: 4,
    };
    let Ok((state, effects)) =
      ran(&[SettingsEvent::Opened(Destination::Meeting(meeting.clone()))]);

    assert_eq!(state, Destination::Meeting(meeting));
    assert_eq!(effects, vec![SettingsEffect::Replace(MEETING)]);
  }

  #[test]
  fn closing_a_device_stands_the_thumb_back_on_its_row() {
    let meeting = Meeting {
      address: A_DEVICE,
      at: 4,
    };
    let Ok((state, effects)) = ran(&[
      SettingsEvent::Opened(Destination::Meeting(meeting)),
      SettingsEvent::Back,
    ]);

    assert_eq!(state, Destination::Settings);
    assert_eq!(effects.last(), Some(&SettingsEffect::Replace(4)));
  }

  #[test]
  fn the_grid_stops_at_the_narrowest_and_the_shallowest_it_is_allowed() {
    let Ok(narrow) = Shape::USUAL.with_columns(*Shape::COLUMNS.start());

    let Ok(least) = narrow.with_rows(*Shape::ROWS.start());
    let Ok((_state, across)) = ran(&[SettingsEvent::Across {
      shape: least,
      step: -1,
    }]);
    let Ok((_state, down)) = ran(&[SettingsEvent::Down {
      shape: least,
      step: -1,
    }]);

    assert_eq!(across, vec![SettingsEffect::HomeScreen(least)]);
    assert_eq!(down, vec![SettingsEffect::HomeScreen(least)]);
  }

  #[test]
  fn the_grid_steps_one_at_a_time_whichever_way_it_is_pushed() {
    let usual = Shape::USUAL;

    let Ok(wider) = usual.with_columns(usual.columns.within_limits_add(1));

    let Ok(shallower) = usual.with_rows(usual.rows.within_limits_subtract(1));
    let Ok((_state, across)) = ran(&[SettingsEvent::Across {
      shape: usual,
      step: 1,
    }]);
    let Ok((_state, down)) = ran(&[SettingsEvent::Down {
      shape: usual,
      step: -1,
    }]);

    assert_eq!(across, vec![SettingsEffect::HomeScreen(wider)]);
    assert_eq!(down, vec![SettingsEffect::HomeScreen(shallower)]);
  }
}
