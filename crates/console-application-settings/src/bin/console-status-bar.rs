//! Where the bar sits, and which of its pieces are shown.
//!
//!     console-status-bar get
//!     console-status-bar place top|bottom|left|right
//!     console-status-bar thickness compact|standard|large
//!     console-status-bar battery automatic|percentage|icon
//!     console-status-bar item NAME [on|off]
//!     console-status-bar settings NAME [on|off]
//!     console-status-bar resource cpu|memory|graphics|swap [on|off]
//!     console-status-bar applet ID [on|off]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_settings_controls::Linux;
use console_application_settings_status_bar::StatusBar;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError};
use console_core_never::Never;
use console_core_words::Words;
use console_panel_user_interface::settings::SettingsTab;
use console_status_bar::arrangement::Widget;
use console_status_bar::preferences::{
  BatteryDisplay, Item, Placement, Preferences, Resource, Thickness, Visibility,
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-status-bar",
  about: "where the bar sits, and which of its pieces are shown",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "get", about = "the bar as it is")]
  Get,
  #[words(word = "place", about = "put the bar at EDGE")]
  Place,
  #[words(word = "thickness", about = "how tall the bar is")]
  Thickness,
  #[words(word = "battery", about = "how the battery is drawn")]
  Battery,
  #[words(word = "item", about = "a built-in item, or turn it on or off")]
  Item,
  #[words(word = "settings", about = "a settings shortcut, or turn it on or off")]
  Settings,
  #[words(word = "resource", about = "a live meter, or turn it on or off")]
  Resource,
  #[words(word = "applet", about = "an installed applet, or turn it on or off")]
  Applet,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

enum Request {
  Get,
  Place(Placement),
  Thickness(Thickness),
  Battery(BatteryDisplay),
  Widget(Widget, Option<Visibility>),
}

enum BarFault {
  Homeless,
  Io(std::io::Error),
}

impl std::fmt::Display for BarFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Homeless => write!(to, "there is no home to keep the bar in"),
      Self::Io(fault) => write!(to, "{fault}"),
    }
  }
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS)
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::Get, |line| line.exactly([]).map(|[]| Request::Get)),
  (Asked::Place, |line| {
    let [value] = line.exactly(["EDGE"])?;

      line
        .validate(word(Operand("EDGE"), value, Placement::from_word))
        .map(Request::Place)
    }),
  (Asked::Thickness, |line| {
    let [value] = line.exactly(["SIZE"])?;

      line
        .validate(word(Operand("SIZE"), value, Thickness::from_word))
        .map(Request::Thickness)
    }),
  (Asked::Battery, |line| {
    let [value] = line.exactly(["STYLE"])?;

      line
        .validate(word(Operand("STYLE"), value, BatteryDisplay::from_word))
        .map(Request::Battery)
    }),
  (Asked::Item, |line| {
    let Ok(operands) = line.operands();
    line.validate(widget_request(operands, "ITEM", |operand, name| {
      word(operand, name, Item::from_word).map(Widget::BuiltIn)
    }))
  }),
  (Asked::Settings, |line| {
    let Ok(operands) = line.operands();
    line.validate(widget_request(operands, "NAME", |operand, name| {
      word(operand, name, SettingsTab::from_word).map(Widget::Settings)
    }))
  }),
  (Asked::Resource, |line| {
    let Ok(operands) = line.operands();
    line.validate(widget_request(operands, "METER", |operand, name| {
      word(operand, name, Resource::from_word).map(Widget::Resource)
    }))
  }),
  (Asked::Applet, |line| {
    let Ok(operands) = line.operands();
    line.validate(widget_request(operands, "ID", |_, id| {
      Ok(Widget::Applet(id.to_string()))
    }))
  }),
];

#[test]
fn each_command_has_one_parser() {
  assert_eq!(REQUESTS.len(), Asked::VARIANTS.len());

  for asked in Asked::VARIANTS.iter() {
    assert!(
      REQUESTS
        .iter()
        .any(|(candidate, _parse)| candidate == asked)
    );
  }
}

fn widget_request(
  operands: &[String],
  named: &'static str,
  read: impl FnOnce(Operand, &str) -> Result<Widget, Reason>,
) -> Result<Request, Reason> {
  let (name, shown) = widget_operands(operands, named)?;
  let widget = read(Operand(named), name)?;
  let visibility = shown
    .map(|value| word(Operand("on or off"), value, Visibility::from_word))
    .transpose()?;

  Ok(Request::Widget(widget, visibility))
}

fn widget_operands<'a>(
  operands: &'a [String],
  named: &'static str,
) -> Result<(&'a String, Option<&'a String>), Reason> {
  let (name, shown) = match operands {
    [name] => (name, None),
    [name, shown] => (name, Some(shown)),
    [] => return Err(Reason::MissingOperands(vec![named])),
    [_, _, extra, ..] => return Err(Reason::ExtraArgument(extra.clone())),
  };
  Ok((name, shown))
}

fn carry(request: Request) -> Result<Vec<String>, BarFault> {
  let Ok(at) = Linux::location();
  let path = home_path(at)?;

  carried(&path, request)
}

fn home_path(at: Option<PathBuf>) -> Result<PathBuf, BarFault> {
  match at {
    Some(path) => Ok(path),
    None => Err(BarFault::Homeless),
  }
}

fn carried(path: &Path, request: Request) -> Result<Vec<String>, BarFault> {
  match request {
    Request::Get => describe(path),
    Request::Place(placement) => place_bar(path, placement),
    Request::Thickness(thickness) => thicken(path, thickness),
    Request::Battery(display) => battery_bar(path, display),
    Request::Widget(widget, shown) => {
      change(path, |preferences| {
        let Ok(()) = set_widget(preferences, &widget, shown);
      }).and_then(|()| describe(path))
    }
  }
}

fn place_bar(path: &Path, placement: Placement) -> Result<Vec<String>, BarFault> {
  change(path, |preferences| {
    preferences.placement = placement;
  })?;

  describe(path)
}

fn thicken(path: &Path, thickness: Thickness) -> Result<Vec<String>, BarFault> {
  change(path, |preferences| {
    preferences.thickness = thickness;
  })?;

  describe(path)
}

fn battery_bar(path: &Path, display: BatteryDisplay) -> Result<Vec<String>, BarFault> {
  change(path, |preferences| {
    preferences.battery_display = display;
  })?;

  describe(path)
}

fn describe(path: &Path) -> Result<Vec<String>, BarFault> {
  let preferences = Linux::preferences(path).map_err(BarFault::Io)?;
  let Ok(place) = preferences.placement.word();
  let Ok(thickness) = preferences.thickness.word();
  let Ok(battery) = preferences.battery_display.word();
  let mut lines = vec![
    format!("place\t{place}"),
    format!("thickness\t{thickness}"),
    format!("battery\t{battery}"),
  ];

  for &item in Item::VARIANTS {
    let Ok(shown) = preferences.visibility(item);
    let Ok(name) = item.word();
    let Ok(label) = shown.word();
    lines.push(format!("item\t{name}\t{label}"));
  }

  for &tab in SettingsTab::VARIANTS {
    let Ok(shown) = preferences.settings_visibility(tab);
    let Ok(name) = tab.word();
    let Ok(label) = shown.word();
    lines.push(format!("settings\t{name}\t{label}"));
  }

  for &resource in Resource::VARIANTS {
    let Ok(shown) = preferences.widget_visibility(&Widget::Resource(resource));
    let Ok(name) = resource.word();
    let Ok(label) = shown.word();
    lines.push(format!("resource\t{name}\t{label}"));
  }

  let Ok(applets) = Linux::catalog();

  for applet in applets {
    let Ok(shown) = preferences.applet_visibility(&applet.id);
    let Ok(label) = shown.word();
    lines.push(format!("applet\t{}\t{label}", applet.id));
  }

  Ok(lines)
}

fn change(path: &Path, edit: impl FnOnce(&mut Preferences)) -> Result<(), BarFault> {
  Linux::update(path, edit).map_err(BarFault::Io)
}

fn set_widget(
  preferences: &mut Preferences,
  widget: &Widget,
  shown: Option<Visibility>,
) -> Result<(), Never> {
  let Ok(now) = preferences.widget_visibility(widget);

  match (now, shown) {
    (Visibility::Shown, Some(Visibility::Shown))
    | (Visibility::Hidden, Some(Visibility::Hidden)) => return Ok(()),
    (Visibility::Shown, Some(Visibility::Hidden))
    | (Visibility::Hidden, Some(Visibility::Shown))
    | (_, None) => {}
  }

  toggle_widget(preferences, widget)
}

fn toggle_widget(preferences: &mut Preferences, widget: &Widget) -> Result<(), Never> {
  match widget {
    Widget::BuiltIn(item) => preferences.toggle(*item),
    Widget::Settings(tab) => preferences.toggle_settings(*tab),
    Widget::Resource(resource) => preferences.toggle_resource(*resource),
    Widget::Applet(id) => preferences.toggle_applet(id),
  }
}

fn word<T>(
  operand: Operand,
  said: &str,
  read: fn(&str) -> Result<Option<T>, Never>,
) -> Result<T, Reason> {
  let Ok(parsed) = read(said);

  match parsed {
    Some(value) => Ok(value),
    None => operand.invalid(said),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn setting_each_widget_twice_is_stable_and_omitting_visibility_toggles_it() {
    for widget in [
      Widget::BuiltIn(Item::Clock),
      Widget::Settings(SettingsTab::Display),
      Widget::Settings(SettingsTab::Sound),
      Widget::Resource(Resource::Processor),
      Widget::Applet("example".to_string()),
    ] {
      let mut preferences = Preferences::default();

      for wanted in [Visibility::Hidden, Visibility::Shown] {
        let Ok(()) = set_widget(&mut preferences, &widget, Some(wanted));
        let Ok(()) = set_widget(&mut preferences, &widget, Some(wanted));
        assert_eq!(preferences.widget_visibility(&widget), Ok(wanted));
      }

      let Ok(()) = set_widget(&mut preferences, &widget, None);
      assert_eq!(
        preferences.widget_visibility(&widget),
        Ok(Visibility::Hidden)
      );
    }
  }

  #[test]
  fn every_listed_widget_name_round_trips() -> Result<(), ValidationError> {
    for &item in Item::VARIANTS {
      let Ok(name) = item.word();
      let asked = request(&["item".to_owned(), name.to_owned()])?;
      assert!(matches!(asked, Request::Widget(Widget::BuiltIn(read), None) if read == item));
    }

    for &tab in SettingsTab::VARIANTS {
      let Ok(name) = tab.word();
      let asked = request(&["settings".to_owned(), name.to_owned()])?;
      assert!(matches!(asked, Request::Widget(Widget::Settings(read), None) if read == tab));
    }

    resource_names_round_trip()
  }

  fn resource_names_round_trip() -> Result<(), ValidationError> {
    for &resource in Resource::VARIANTS {
      let Ok(name) = resource.word();
      let asked = request(&["resource".to_owned(), name.to_owned()])?;
      assert!(matches!(asked, Request::Widget(Widget::Resource(read), None) if read == resource));
    }

    Ok(())
  }

  #[test]
  fn command_words_keep_their_spelling_and_operand_errors() {
    assert_eq!(SettingsTab::Wifi.word(), Ok("wi-fi"));
    assert_eq!(SettingsTab::Battery.word(), Ok("power"));
    assert_eq!(SettingsTab::StatusBar.word(), Ok("status-bar"));
    assert_eq!(Item::UpdateProgress.word(), Ok("update-progress"));
    assert_eq!(Resource::Processor.word(), Ok("cpu"));

    for (command, value, label) in [
      ("item", "unknown", "ITEM"),
      ("settings", "wifi", "NAME"),
      ("settings", "battery", "NAME"),
      ("resource", "processor", "METER"),
    ] {
      let result = request(&[command.to_owned(), value.to_owned()]);
      assert!(matches!(result, Err(ValidationError {
        reason: Reason::InvalidValue { of, .. }, ..
      }) if of == label));
    }
  }

  #[test]
  fn place_and_item_read_their_words() -> Result<(), ValidationError> {
    let place = request(&["place".to_string(), "top".to_string()])?;

    assert!(matches!(place, Request::Place(Placement::Top)));

    let item = request(&["item".to_string(), "clock".to_string(), "off".to_string()])?;

    assert!(matches!(
      item,
      Request::Widget(Widget::BuiltIn(Item::Clock), Some(Visibility::Hidden))
    ));

    Ok(())
  }
}
