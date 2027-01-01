//! The checklist, its layered INI defaults and the boolean object in choices.json.
//! Saved answers record a review. They never authorize a setup operation.

use console_core_computer_concepts::Membership;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_schema::{Codec, Schema};
use console_core_words::Words;
use console_device_locations::Base;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const SHIPPED: &str =
  include_str!("../../../files/usr/local/share/console/setup/defaults.ini");
pub const FILE: &str = "choices.json";

pub fn state(home: &Path) -> Result<PathBuf, Never> {
  let Ok(root) = Base::State.under(home);
  Ok(root.join("console-setup"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(key)]
pub enum Category {
  #[words(key = "desktop")]
  Desktop,
  #[words(key = "host")]
  Host,
  #[words(key = "browser")]
  Browser,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
  Desktop,
  Handheld,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Support {
  Both,
  Desktop,
  DesktopWithSddm,
}

// Declaration order is the order of the review and the final confirmation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Words)]
#[schema(key)]
pub enum Item {
  #[words(
    key = "login",
    label = "Use Console's pattern login instead of SDDM after reboot"
  )]
  Login,
  #[words(key = "gtk", label = "Use Console colors and dark styling in GTK apps")]
  Gtk,
  #[words(
    key = "qt",
    label = "Use Console colors, icons and widget style in Qt apps"
  )]
  Qt,
  #[words(
    key = "terminal",
    label = "Use Console's Alacritty configuration and set the XDG terminal"
  )]
  Terminal,
  #[words(
    key = "handlers",
    label = "Use Console file defaults and LibreWolf for links"
  )]
  Handlers,
  #[words(
    key = "services",
    label = "Connect desktop services to Console and move Syncthing startup"
  )]
  Services,
  #[words(
    key = "launchers",
    label = "Refresh launchers and add a separate LibreWolf profile allowing unsigned extensions"
  )]
  Launchers,
  #[words(
    key = "delay",
    label = "Allow time to lock before sleep"
  )]
  Delay,
  #[words(
    key = "zram",
    label = "Enable compressed swap at the next boot"
  )]
  Zram,
  #[words(
    key = "watches",
    label = "Raise the inotify watch limit if lower"
  )]
  Watches,
  #[words(
    key = "plumber",
    label = "Enable InputPlumber at boot for external controllers"
  )]
  InputPlumber,
  #[words(key = "freetube", label = "Install FreeTube from Flathub")]
  FreeTube,
  #[words(key = "pamac", label = "Install Pamac from the AUR using yay")]
  Pamac,
  #[words(key = "webkit", label = "Install WPE WebKit for Console Browser")]
  WebKit,
  #[words(
    key = "servo",
    label = "Install experimental Servo for Console Browser"
  )]
  Servo,
  #[words(key = "chromium", label = "Install Chromium for Console Browser")]
  Chromium,
}

impl Item {
  pub fn category(self) -> Result<Category, Never> {
    Ok(match self {
      Self::Gtk
      | Self::Qt
      | Self::Terminal
      | Self::Handlers
      | Self::Services
      | Self::Launchers => Category::Desktop,
      Self::WebKit | Self::Servo | Self::Chromium => Category::Browser,
      Self::Login
      | Self::Delay
      | Self::Zram
      | Self::Watches
      | Self::InputPlumber
      | Self::FreeTube
      | Self::Pamac => Category::Host,
    })
  }

  pub fn support(self) -> Result<Support, Never> {
    Ok(match self {
      Self::Login => Support::DesktopWithSddm,
      Self::Gtk | Self::Qt | Self::Terminal | Self::Handlers => Support::Desktop,
      Self::Services
      | Self::Launchers
      | Self::Delay
      | Self::Zram
      | Self::Watches
      | Self::InputPlumber
      | Self::FreeTube
      | Self::Pamac
      | Self::WebKit
      | Self::Servo
      | Self::Chromium => Support::Both,
    })
  }

  pub fn offered(self, platform: Platform, manager: &str) -> Result<Membership, Never> {
    let Ok(support) = self.support();
    Ok(Membership::from(match support {
      Support::Both => true,
      Support::Desktop => platform == Platform::Desktop,
      Support::DesktopWithSddm => matches!((platform, manager), (Platform::Desktop, "sddm")),
    }))
  }

  pub fn in_category(category: Category) -> Result<impl Iterator<Item = Self>, Never> {
    Ok(
      Self::VARIANTS
        .iter()
        .copied()
        .reject(move |item| item.category() != Ok(category)),
    )
  }

  fn parse(key: &str) -> io::Result<Self> {
    Self::SCHEMA
      .decode(key)
      .map_err(|_| invalid(format!("Unknown setup preference {key}")))
  }
}

fn invalid(message: impl Into<String>) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub type Answers = BTreeMap<Item, bool>;
pub type SavedAnswers = BTreeMap<String, bool>;

pub struct Saved;

impl Schema for Saved {
  type Value = Answers;
  type Encoded = SavedAnswers;
  type Requirements = ();
  type Error = io::Error;
  type Description = &'static [Item];

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Item::VARIANTS)
  }

  fn check(&self, _: &Answers) -> io::Result<()> {
    // The map's key and value types already constrain every entry.
    Ok(())
  }

  fn read(&self, encoded: &SavedAnswers, _: &mut ()) -> io::Result<Answers> {
    encoded
      .iter()
      .map(|(key, value)| {
        let item = Item::parse(key)?;
        Ok((item, *value))
      })
      .collect()
  }

  fn write(&self, answers: &Answers, _: &mut ()) -> io::Result<SavedAnswers> {
    Ok(
      answers
        .iter()
        .map(|(item, value)| {
          let Ok(key) = item.key();
          (key.to_owned(), *value)
        })
        .collect(),
    )
  }
}

pub struct Defaults;

impl Schema for Defaults {
  type Value = Answers;
  type Encoded = str;
  type Requirements = ();
  type Error = io::Error;
  type Description = &'static [Item];

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Item::VARIANTS)
  }

  fn check(&self, value: &Answers) -> io::Result<()> {
    Saved.check(value)
  }

  fn read(&self, body: &str, _: &mut ()) -> io::Result<Answers> {
    let mut answers = Answers::new();
    let mut section = None;
    for row in body
      .lines()
      .map(str::trim)
      .reject(|row| matches!(row.as_bytes(), [] | [b'#' | b';', ..]))
    {
      let Ok(group) = console_core_initialization_files::heading(row);
      match group {
        Some(name) => {
          let category = Category::SCHEMA
            .decode(name)
            .map_err(|_| invalid(format!("Unknown setup section {name}")))?;
          section = Some(category);
        }
        None => {
          let (item, enabled) = preference(section, row)?;
          answers.insert(item, enabled);
        }
      }
    }
    Ok(answers)
  }

  fn write(&self, answers: &Answers, _: &mut ()) -> io::Result<String> {
    let mut body = String::new();
    for category in Category::VARIANTS {
      let Ok(name) = category.key();
      body.push_str(&format!("[{name}]\n"));
      let Ok(items) = Item::in_category(*category);
      for item in items {
        let value = match answers.get(&item) {
          Some(true) => "yes",
          Some(false) => "no",
          None => continue,
        };
        let Ok(key) = item.key();
        body.push_str(&format!("{key} = {value}\n"));
      }
    }
    Ok(body)
  }
}

fn preference(section: Option<Category>, row: &str) -> io::Result<(Item, bool)> {
  let (name, value) = row
    .split_once('=')
    .ok_or_else(|| invalid("Malformed setup preference"))?;
  let key = name.trim();
  let item = Item::parse(key)?;
  let Ok(category) = item.category();
  let Ok(expected) = category.key();
  match section {
    Some(found) if found == category => {}
    _ => return Err(invalid(format!("Expected {key} under [{expected}]"))),
  }
  let enabled = match value.trim().to_ascii_lowercase().as_str() {
    "1" | "yes" | "true" | "on" => true,
    "0" | "no" | "false" | "off" => false,
    _ => return Err(invalid(format!("Expected yes or no, got {value}"))),
  };
  Ok((item, enabled))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::laws;

  #[test]
  fn every_shipped_answer_has_a_label_and_round_trips() -> io::Result<()> {
    let defaults = Defaults.decode(SHIPPED)?;
    let Ok(items) = Saved.describe();
    assert_eq!(items.len(), 16);
    assert_eq!(defaults.len(), items.len());
    for item in items {
      let Ok(label) = item.label();
      assert!(!label.is_empty());
      let Ok(category) = item.category();
      let selected = category == Category::Desktop || *item == Item::Delay;
      assert_eq!(defaults.get(item), Some(&selected));
      assert_eq!(laws::round_trip(&Item::SCHEMA, item), Ok(()));
    }
    assert!(laws::round_trip(&Defaults, &defaults).is_ok());
    assert!(laws::round_trip(&Saved, &defaults).is_ok());
    Ok(())
  }

  #[test]
  fn sparse_layers_preserve_explicit_no_and_reject_invalid_entries() -> io::Result<()> {
    let layer = Defaults.decode("# test\n[host]\nzram=1\nzram=OFF\n[browser]\nservo=True")?;
    assert_eq!(
      layer,
      Answers::from([(Item::Zram, false), (Item::Servo, true)])
    );
    assert!(laws::round_trip(&Defaults, &layer).is_ok());
    for bad in [
      "gtk=yes",
      "[desktop]\nlogin=yes",
      "[host]\nx=yes",
      "[unknown]",
      "[browser]\nwebkit=maybe",
      "[host]\nzram",
    ] {
      assert!(Defaults.decode(bad).is_err(), "{bad}");
    }
    let unknown = SavedAnswers::from([(String::from("command"), true)]);
    assert!(Saved.decode(&unknown).is_err());
    Ok(())
  }
}
