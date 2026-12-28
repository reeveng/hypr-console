//! Per-user placement and visibility for the desktop bar.

use console_core_atomic_writes::LocalFiles;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_core_words::Words;
use console_panel_user_interface::icons::Icon;
use serde::{Deserialize, Serialize};

use crate::arrangement::{Arrangement, Movement, Widget};
use crate::settings::Indicator;
use console_panel_user_interface::settings::SettingsTab;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
  #[default]
  #[words(word = "top")]
  Top,
  #[words(word = "bottom")]
  Bottom,
  #[words(word = "left")]
  Left,
  #[words(word = "right")]
  Right,
}

impl Placement {
  pub const EVERY: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Top => "Top",
      Self::Bottom => "Bottom",
      Self::Left => "Left",
      Self::Right => "Right",
    })
  }

  pub const fn icon(self) -> Result<Icon, Never> {
    Ok(match self {
      Self::Top => Icon::PanelTop,
      Self::Bottom => Icon::PanelBottom,
      Self::Left => Icon::PanelLeft,
      Self::Right => Icon::PanelRight,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum Item {
  #[words(word = "launcher")]
  Launcher,
  #[words(word = "keyboard")]
  Keyboard,
  #[words(word = "clipboard")]
  Clipboard,
  #[words(word = "workspaces")]
  Workspaces,
  #[words(word = "clock")]
  Clock,
  #[words(word = "music")]
  Music,
  #[words(word = "sound")]
  Sound,
  #[words(word = "bluetooth")]
  Bluetooth,
  #[words(word = "network")]
  Network,
  #[words(word = "battery")]
  Battery,
  #[words(word = "notifications")]
  Notifications,
  #[words(word = "update-progress")]
  UpdateProgress,
}

impl Item {
  pub const STANDALONE: [Self; 8] = [
    Self::Launcher,
    Self::Keyboard,
    Self::Clipboard,
    Self::Workspaces,
    Self::Clock,
    Self::Music,
    Self::Notifications,
    Self::UpdateProgress,
  ];

  pub const EVERY: [Self; 12] = [
    Self::Launcher,
    Self::Keyboard,
    Self::Clipboard,
    Self::Workspaces,
    Self::Clock,
    Self::Music,
    Self::Sound,
    Self::Bluetooth,
    Self::Network,
    Self::Battery,
    Self::Notifications,
    Self::UpdateProgress,
  ];

  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Launcher => "Launcher",
      Self::Keyboard => "On-screen Keyboard",
      Self::Clipboard => "Clipboard History",
      Self::Workspaces => "Workspaces",
      Self::Clock => "Clock",
      Self::Music => "Music",
      Self::Sound => "Sound",
      Self::Bluetooth => "Bluetooth",
      Self::Network => "Wi-Fi",
      Self::Battery => "Battery",
      Self::Notifications => "Notification Center",
      Self::UpdateProgress => "Update Progress",
    })
  }

  pub const fn icon(self) -> Result<Icon, Never> {
    Ok(match self {
      Self::Launcher => Icon::Launcher,
      Self::Keyboard => Icon::Keyboard,
      Self::Clipboard => Icon::Clipboard,
      Self::Workspaces => Icon::Workspaces,
      Self::Clock => Icon::Clock,
      Self::Music => Icon::Music,
      Self::Sound => Icon::Sound,
      Self::Bluetooth => Icon::Bluetooth,
      Self::Network => Icon::Wifi,
      Self::Battery => Icon::Battery,
      Self::Notifications => Icon::NotificationCenter,
      Self::UpdateProgress => Icon::Updates,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Visibility {
  #[words(word = "on")]
  Shown,
  #[words(word = "off")]
  Hidden,
}

impl From<bool> for Visibility {
  fn from(shown: bool) -> Self {
    match shown {
      true => Self::Shown,
      false => Self::Hidden,
    }
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum Thickness {
  #[words(word = "compact")]
  Compact,
  #[default]
  #[words(word = "standard")]
  Standard,
  #[words(word = "large")]
  Large,
}

impl Thickness {
  pub const EVERY: [Self; 3] = [Self::Compact, Self::Standard, Self::Large];

  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Compact => "Compact",
      Self::Standard => "Standard",
      Self::Large => "Large",
    })
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryDisplay {
  #[default]
  #[words(word = "automatic")]
  Automatic,
  #[words(word = "percentage")]
  Percentage,
  #[words(word = "icon")]
  Icon,
}

impl BatteryDisplay {
  pub const EVERY: [Self; 3] = [Self::Automatic, Self::Percentage, Self::Icon];

  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Automatic => "Automatic",
      Self::Percentage => "Percentage",
      Self::Icon => "Icon",
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum Resource {
  #[words(word = "cpu")]
  Processor,
  #[words(word = "memory")]
  Memory,
  #[words(word = "graphics")]
  Graphics,
  #[words(word = "swap")]
  Swap,
}

impl Resource {
  pub const EVERY: [Self; 4] = [Self::Processor, Self::Memory, Self::Graphics, Self::Swap];

  pub const fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Processor => "CPU",
      Self::Memory => "RAM",
      Self::Graphics => "GPU",
      Self::Swap => "Swap",
    })
  }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
  pub placement: Placement,
  pub thickness: Thickness,
  pub battery_display: BatteryDisplay,
  hidden: BTreeSet<Item>,
  enabled_settings: BTreeSet<SettingsTab>,
  enabled_applets: BTreeSet<String>,
  enabled_resources: BTreeSet<Resource>,
  arrangement: Arrangement,
}

pub fn path() -> Result<Option<PathBuf>, Never> {
  let Ok(configuration) = LocalPlaces::run(Base::Configuration.ours());

  Ok(configuration.map(|folder| folder.join("status-bar.json")))
}

pub(crate) const MAX_PREFERENCE_BYTES: u32 = 65_536;

impl Preferences {
  pub fn load(at: &Path) -> io::Result<Self> {
    let read = crate::read_optional(at, MAX_PREFERENCE_BYTES)?;

    match read {
      Some(text) => serde_json::from_str(&text).map_err(io::Error::from),
      None => Ok(Self::default()),
    }
  }

  pub fn update(at: &Path, change: impl FnOnce(&mut Self)) -> io::Result<()> {
    let folder = Self::update_folder(at)?;
    let directory = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::open_read_only(folder),
    )?;
    console_core_atomic_writes::run_shared(
      console_core_atomic_writes::filesystem::lock(),
      &directory,
    )?;

    let mut preferences = Self::load(at)?;
    change(&mut preferences);
    let text = serde_json::to_string_pretty(&preferences)?;

    LocalFiles::run(console_core_atomic_writes::whole(at, text.as_bytes()))
      .map_err(io::Error::other)
  }

  fn update_folder(at: &Path) -> io::Result<&Path> {
    let folder = at.parent().ok_or(io::ErrorKind::InvalidInput)?;
    LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      folder,
    ))?;
    Ok(folder)
  }

  pub fn visibility(&self, item: Item) -> Result<Visibility, Never> {
    Ok(Visibility::from(!self.hidden.contains(&item)))
  }

  pub fn toggle(&mut self, item: Item) -> Result<(), Never> {
    match Visibility::from(self.hidden.remove(&item)) {
      Visibility::Hidden => {
        self.hidden.insert(item);
      }
      Visibility::Shown => {}
    }

    Ok(())
  }

  pub fn settings_visibility(&self, tab: SettingsTab) -> Result<Visibility, Never> {
    let Ok(indicator) = tab.indicator();

    match indicator {
      Some(item) => self.visibility(item),
      None => Ok(Visibility::from(self.enabled_settings.contains(&tab))),
    }
  }

  pub fn toggle_settings(&mut self, tab: SettingsTab) -> Result<(), Never> {
    let Ok(indicator) = tab.indicator();

    match indicator {
      Some(item) => return self.toggle(item),
      None => match Visibility::from(!self.enabled_settings.remove(&tab)) {
        Visibility::Shown => {
          self.enabled_settings.insert(tab);
        }
        Visibility::Hidden => {}
      },
    }

    Ok(())
  }

  pub fn applet_visibility(&self, id: &str) -> Result<Visibility, Never> {
    Ok(Visibility::from(self.enabled_applets.contains(id)))
  }

  pub(crate) fn enabled_applets(&self) -> Result<impl Iterator<Item = &str>, Never> {
    Ok(self.enabled_applets.iter().map(String::as_str))
  }

  pub fn toggle_applet(&mut self, id: &str) -> Result<(), Never> {
    match Visibility::from(!self.enabled_applets.remove(id)) {
      Visibility::Shown => {
        self.enabled_applets.insert(id.to_owned());
      }
      Visibility::Hidden => {}
    }

    Ok(())
  }

  pub fn resources_visibility(&self) -> Result<Visibility, Never> {
    Ok(Visibility::from(!self.enabled_resources.is_empty()))
  }

  pub fn toggle_resource(&mut self, resource: Resource) -> Result<(), Never> {
    match Visibility::from(self.enabled_resources.remove(&resource)) {
      Visibility::Shown => {}
      Visibility::Hidden => {
        self.enabled_resources.insert(resource);
      }
    }

    Ok(())
  }

  pub fn widget_visibility(&self, widget: &Widget) -> Result<Visibility, Never> {
    match widget {
      Widget::BuiltIn(item) => self.visibility(*item),
      Widget::Settings(tab) => self.settings_visibility(*tab),
      Widget::Applet(id) => self.applet_visibility(id),
      Widget::Resource(resource) => {
        Ok(Visibility::from(self.enabled_resources.contains(resource)))
      }
    }
  }

  pub(crate) fn positioned_applets(&self) -> Result<BTreeSet<String>, Never> {
    let Ok(sections) = self.arrangement.sections();
    Ok(
      sections
        .into_iter()
        .flatten()
        .flat_map(|widget| match widget {
          Widget::Applet(id) => Some(id.clone()),
          Widget::BuiltIn(_) | Widget::Settings(_) | Widget::Resource(_) => None,
        })
        .collect(),
    )
  }

  pub fn arrange<T>(
    &self,
    widgets: impl IntoIterator<Item = (Widget, T)>,
  ) -> Result<[Vec<T>; 3], Never> {
    self.arrangement.arrange(widgets)
  }

  pub fn move_widget(
    &mut self,
    widget: &Widget,
    movement: Movement,
    available: &BTreeSet<Widget>,
  ) -> Result<(), Never> {
    let Ok(layout) = self
      .arrangement
      .with_changes(widget, movement, available, self);
    self.arrangement = layout;

    Ok(())
  }
}
