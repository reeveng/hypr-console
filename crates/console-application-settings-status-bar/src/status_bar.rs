use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use console_application_settings_controls::rows::choices;
use console_core_controls::Switch;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{Aside, Handler, NOW, Picture, Row, Showing, Subject};

use console_panel_user_interface::settings::SettingsTab;
use console_status_bar::applets;
use console_status_bar::arrangement::{Movement, Section, Widget};
use console_status_bar::preferences::{
  BatteryDisplay, Item, Placement, Preferences, Resource, Thickness, Visibility,
};
#[cfg(test)]
use console_status_bar::settings::Indicator;

pub fn rows() -> Result<Vec<Row>, Never> {
  rows_with::<console_application_settings_controls::Linux>()
}

pub(crate) fn rows_with<P: crate::StatusBar>() -> Result<Vec<Row>, Never> {
  let Ok(at) = P::location();

  let path = match at {
    Some(path) => path,
    None => {
      let Ok(row) = Row::text("Status bar settings unavailable", Aside(""));
      return Ok(vec![row]);
    }
  };

  let Ok(applets) = P::catalogue();
  controls::<P>(&path, &applets)
}

#[cfg(test)]
fn rows_at(at: &Path, folders: &[PathBuf], applications: &[PathBuf]) -> Result<Vec<Row>, Never> {
  let Ok(applets) = applets::discover(folders, applications);
  controls::<console_application_settings_controls::Linux>(at, &applets)
}

fn controls<P: crate::StatusBar>(
  at: &Path,
  applets: &[applets::Applet],
) -> Result<Vec<Row>, Never> {
  let preferences = match P::preferences(at) {
    Ok(preferences) => preferences,
    Err(error) => {
      let Ok(row) = Row::text(
        "Could not read status bar settings",
        Aside(&error.to_string()),
      );
      return Ok(vec![row]);
    }
  };
  let Ok(position) = Row::naming("Position", Aside(""));
  let mut rows = vec![position];

  for placement in Placement::EVERY {
    let Ok(row) = position_row::<P>(at, preferences.placement, placement);
    rows.push(row);
  }

  let Ok(size) = choice_row::<P, _>(
    at,
    Choice {
      title: "Thickness",
      selected: preferences.thickness,
      values: &Thickness::EVERY,
      name: Thickness::name,
    },
    |saved, thickness| saved.thickness = thickness,
  );
  let Ok(battery) = choice_row::<P, _>(
    at,
    Choice {
      title: "Battery display",
      selected: preferences.battery_display,
      values: &BatteryDisplay::EVERY,
      name: BatteryDisplay::name,
    },
    |saved, display| saved.battery_display = display,
  );
  rows.extend([size, battery]);

  let Ok(resources) = resource_rows::<P>(at, &preferences);
  rows.extend(resources);
  let Ok(visibility) = visibility_rows::<P>(at, &preferences, applets);
  rows.extend(visibility);
  let Ok(arrangement) = arrangement_rows::<P>(at, &preferences, applets);
  rows.extend(arrangement);

  Ok(rows)
}

struct Choice<T: 'static> {
  title: &'static str,
  selected: T,
  values: &'static [T],
  name: fn(T) -> Result<&'static str, Never>,
}

fn choice_row<P: crate::StatusBar, T: Copy + Eq + Send + Sync + 'static>(
  at: &Path,
  Choice {
    title,
    selected,
    values,
    name,
  }: Choice<T>,
  change: impl Fn(&mut Preferences, T) + Send + Sync + 'static,
) -> Result<Row, Never> {
  let path = at.to_path_buf();
  let mut chosen = 0;
  let mut labels = Vec::new();

  for (value, position) in values.iter().copied().zip(0_u32..) {
    let Ok(label) = name(value);
    labels.push(label.to_owned());

    match Equality::from(value == selected) {
      Equality::Equal => chosen = position,
      Equality::Unequal => {}
    }
  }

  let Ok(control) = choices(labels, chosen, move |showing, position| {
    let Ok(offset) = index(position);

    match values.get(offset) {
      Some(value) => {
        let Ok(()) = save::<P>(&path, showing, |preferences| change(preferences, *value));
      }
      None => {}
    }
  });

  Row::picking(title, control)
}

fn resource_rows<P: crate::StatusBar>(
  at: &Path,
  preferences: &Preferences,
) -> Result<Vec<Row>, Never> {
  let Ok(heading) = Row::naming("Live resource usage", Aside(""));
  let mut rows = vec![heading];

  for resource in Resource::EVERY {
    let Ok(title) = resource.name();
    let Ok(shown) = preferences.widget_visibility(&Widget::Resource(resource));
    let Ok(row) = visibility::<P>(at, title, Icon::Display, shown, move |saved| {
      let Ok(()) = saved.toggle_resource(resource);
    });
    rows.push(row);
  }

  Ok(rows)
}

fn visibility_rows<P: crate::StatusBar>(
  at: &Path,
  preferences: &Preferences,
  applets: &[applets::Applet],
) -> Result<Vec<Row>, Never> {
  let Ok(items) = Row::naming("Built-in items", Aside(""));
  let mut rows = vec![items];

  for item in Item::STANDALONE {
    let Ok(title) = item.name();
    let Ok(icon) = item.icon();
    let Ok(shown) = preferences.visibility(item);
    let Ok(row) = visibility::<P>(at, title, icon, shown, move |preferences_2| {
      let Ok(()) = preferences_2.toggle(item);
    });
    rows.push(row);
  }

  let Ok(settings) = Row::naming("Settings applets", Aside(""));
  rows.push(settings);

  for tab in SettingsTab::EVERY {
    let Ok(title) = tab.title();
    let Ok(icon) = tab.icon();
    let Ok(shown) = preferences.settings_visibility(tab);
    let Ok(row) = visibility::<P>(at, &title, icon, shown, move |preferences_3| {
      let Ok(()) = preferences_3.toggle_settings(tab);
    });
    rows.push(row);
  }

  let Ok(heading) = Row::naming("Installed applets", Aside(""));
  rows.push(heading);

  match applets {
    [] => {
      let Ok(row) = Row::text("No applets installed", Aside(""));
      rows.push(row);
    }
    [_, ..] => {}
  }

  for applet in applets {
    let Ok(enabled) = preferences.applet_visibility(&applet.id);
    let id = applet.id.clone();
    let Ok(row) = visibility::<P>(
      at,
      &applet.name,
      applet.settings_icon,
      enabled,
      move |preferences_4| {
        let Ok(()) = preferences_4.toggle_applet(&id);
      },
    );
    rows.push(row);
  }

  Ok(rows)
}

struct NamedWidget {
  widget: Widget,
  name: String,
  icon: Icon,
}

fn known_widgets(applets: &[applets::Applet]) -> Result<Vec<NamedWidget>, Never> {
  let items = Item::STANDALONE
    .into_iter()
    .reject(|item| *item == Item::UpdateProgress)
    .map(|item| {
      let Ok(name) = item.name();
      let Ok(icon) = item.icon();
      NamedWidget {
        widget: Widget::BuiltIn(item),
        name: name.to_owned(),
        icon,
      }
    });
  let settings = SettingsTab::EVERY.into_iter().map(|tab| {
    let Ok(widget) = Widget::settings(tab);
    let Ok(name) = tab.title();
    let Ok(icon) = tab.icon();
    NamedWidget { widget, name, icon }
  });
  let installed = applets.iter().map(|applet| NamedWidget {
    widget: Widget::Applet(applet.id.clone()),
    name: applet.name.clone(),
    icon: applet.settings_icon,
  });
  let resources = Resource::EVERY.into_iter().map(|resource| {
    let Ok(name) = resource.name();
    NamedWidget {
      widget: Widget::Resource(resource),
      name: name.to_owned(),
      icon: Icon::Display,
    }
  });

  Ok(
    items
      .chain(settings)
      .chain(installed)
      .chain(resources)
      .collect(),
  )
}

fn arrangement_rows<P: crate::StatusBar>(
  at: &Path,
  preferences: &Preferences,
  applets: &[applets::Applet],
) -> Result<Vec<Row>, Never> {
  let Ok(heading) = Row::naming("Item layout", Aside(""));
  let mut rows = vec![heading];
  let Ok(known) = known_widgets(applets);
  let available: BTreeSet<_> = known.iter().map(|named| named.widget.clone()).collect();
  let shown = known.into_iter().flat_map(|named| {
    let Ok(shown) = preferences.widget_visibility(&named.widget);

    match shown {
      Visibility::Shown => Some((named.widget.clone(), named)),
      Visibility::Hidden => None,
    }
  });
  let Ok(groups) = preferences.arrange(shown);

  for (section, group) in Section::EVERY.into_iter().zip(groups) {
    let Ok(location) = section.name(preferences.placement);
    let Ok(last) = fitted::<_, u32>(group.len().within_limits_subtract(1));

    for (position, named) in (0_u32..).zip(group) {
      let targets = Section::EVERY
        .into_iter()
        .reject(|target| *target == section)
        .map(|target| {
          let Ok(label) = target.name(preferences.placement);
          (label, Movement::To(target))
        });
      let earlier = (position > 0).then_some(("Earlier", Movement::Earlier));
      let later = (position < last).then_some(("Later", Movement::Later));
      let moves = targets.chain(earlier).chain(later).collect();
      let Ok(row) = arrangement_row::<P>(at, location, named, moves, available.clone());
      rows.push(row);
    }
  }

  Ok(rows)
}

fn arrangement_row<P: crate::StatusBar>(
  at: &Path,
  location: &str,
  named: NamedWidget,
  moves: Vec<(&'static str, Movement)>,
  available: BTreeSet<Widget>,
) -> Result<Row, Never> {
  let path = at.to_path_buf();
  let NamedWidget { widget, name, icon } = named;
  let subject = name.clone();
  let (labels, movements): (Vec<_>, Vec<_>) = moves.into_iter().unzip();
  let Ok(handler) = Handler::and_stay(move |showing| {
    let requested_path = path.clone();
    let requested_widget = widget.clone();
    let catalogue = available.clone();
    let offered = movements.clone();
    showing.sure(
      "Move status bar item",
      Subject(&subject),
      &labels,
      Box::new(move |confirmed, which| {
        let Ok(offset) = index(which);

        match offered.get(offset) {
          Some(movement) => {
            let Ok(()) = save::<P>(&requested_path, confirmed, |preferences| {
              let Ok(()) = preferences.move_widget(&requested_widget, *movement, &catalogue);
            });
          }
          None => {}
        }
      }),
    );
  });
  let Ok(row) = Row::new(&name, Aside(location), handler);
  let Ok(pictured) = row.picturing(Picture::Named(icon));

  pictured.opening()
}

fn position_row<P: crate::StatusBar>(
  at: &Path,
  current: Placement,
  placement: Placement,
) -> Result<Row, Never> {
  let at_2 = at.to_path_buf();
  let aside = match Equality::from(current == placement) {
    Equality::Equal => NOW,
    Equality::Unequal => "",
  };
  let Ok(name) = placement.name();
  let Ok(icon) = placement.icon();
  let Ok(choose) = Handler::and_stay(move |showing| {
    let Ok(()) = save::<P>(&at_2, showing, |preferences| {
      preferences.placement = placement
    });
  });

  let Ok(row) = Row::new(name, Aside(aside), choose);

  row.picturing(Picture::Named(icon))
}

fn visibility<P: crate::StatusBar>(
  at: &Path,
  name: &str,
  icon: Icon,
  visible: Visibility,
  change: impl Fn(&mut Preferences) + Send + Sync + 'static,
) -> Result<Row, Never> {
  let at_2 = PathBuf::from(at);
  let Ok(handler) = Handler::and_stay(move |showing| {
    let Ok(()) = save::<P>(&at_2, showing, &change);
  });
  let Ok(row) = Row::new(name, Aside(""), handler);
  let Ok(pictured) = row.picturing(Picture::Named(icon));
  let state = match visible {
    Visibility::Shown => Switch::On,
    Visibility::Hidden => Switch::Off,
  };

  pictured.switched(state)
}

fn save<P: crate::StatusBar>(
  at: &Path,
  showing: &dyn Showing,
  change: impl FnOnce(&mut Preferences),
) -> Result<(), Never> {
  match P::update(at, change) {
    Ok(()) => showing.refresh(),
    Err(error) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          "Could not save status bar settings",
          Some(&error.to_string()),
        ),
      );
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_panel_user_interface::page::{ActionOutcome, Control, Nowhere};

  use super::*;

  fn choose(row: &Row) -> Result<(), Box<dyn std::error::Error>> {
    match &row.does {
      Some(Handler::Call(action)) => assert_eq!(action(&Nowhere), ActionOutcome::Stay),
      Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
        let fault = std::io::Error::other(format!("missing action for {}", row.says));
        return Err(Box::new(fault));
      }
    }

    Ok(())
  }

  fn settings_fixture() -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("settings-status-bar"),
    )?;
    let configuration = folder.join("config");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&configuration),
    )?;
    let at = configuration.join("status-bar.json");
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &at,
      br#"{"hidden":["battery"]}"#,
    ))?;
    let applet_at = folder.join("example.json");
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &applet_at,
      br#"{"name":"Example applet"}"#,
    ))?;

    Ok((folder, at))
  }

  #[test]
  fn bar_settings_save_the_position_and_both_kinds_of_switch()
  -> Result<(), Box<dyn std::error::Error>> {
    let (folder, at) = settings_fixture()?;
    let Ok(rows) = rows_at(&at, std::slice::from_ref(&folder), &[]);
    check_switches(&rows)?;
    check_placements(&rows, &at)?;
    check_display(&at, &rows)
  }

  fn setting<'a>(rows: &'a [Row], name: &str) -> Result<&'a Row, Box<dyn std::error::Error>> {
    rows
      .iter()
      .find(|row| row.says == name)
      .ok_or_else(|| Box::from("missing setting"))
  }

  fn check_switches(rows: &[Row]) -> Result<(), Box<dyn std::error::Error>> {
    let top = setting(rows, "Top")?;
    let bottom = setting(rows, "Bottom")?;
    assert_eq!(top.aside, NOW);
    assert_eq!(bottom.aside, "");
    let clock = setting(rows, "Clock")?;
    let applet = setting(rows, "Example applet")?;
    assert_eq!(clock.control, Some(Control::Switch(Switch::On)));
    assert_eq!(applet.control, Some(Control::Switch(Switch::Off)));
    assert_eq!(applet.picture, Picture::Named(Icon::Applet));

    assert!(rows.iter().all(|entry| matches!(
      (&entry.does, &entry.picture),
      (None, _) | (_, Picture::Named(_))
    )));

    check_tabs(rows)
  }

  fn check_tabs(rows: &[Row]) -> Result<(), Box<dyn std::error::Error>> {
    for tab in SettingsTab::EVERY {
      let Ok(title) = tab.title();
      let Ok(expected) = check_tab(tab);
      let control = setting(rows, &title)?;
      assert_eq!(control.control, Some(Control::Switch(expected)), "{tab:?}");
    }

    Ok(())
  }

  fn check_placements(rows: &[Row], at: &Path) -> Result<(), Box<dyn std::error::Error>> {
    for edge in [
      Placement::Left,
      Placement::Right,
      Placement::Top,
      Placement::Bottom,
    ] {
      let Ok(name) = edge.name();
      let option = setting(rows, name)?;
      choose(option)?;
      let load = Preferences::load(at)?;
      assert_eq!(load.placement, edge);
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_tab(tab: SettingsTab) -> core::result::Result<Switch, Never> {
    let Ok(indicator) = tab.indicator();
    Ok(match (tab, indicator) {
      (SettingsTab::Battery, _) | (_, None) => Switch::Off,
      (_, Some(_indicator)) => Switch::On,
    })
  }

  #[cfg(test)]
  fn check_display(at: &Path, rows: &[Row]) -> Result<(), Box<dyn std::error::Error>> {
    for name in ["Clock", "Example applet", "Display"] {
      let switch = setting(rows, name)?;
      choose(switch)?;
    }

    let saved = Preferences::load(at)?;
    assert_eq!(saved.placement, Placement::Bottom);
    assert_eq!(saved.visibility(Item::Clock), Ok(Visibility::Hidden));
    assert_eq!(saved.applet_visibility("example"), Ok(Visibility::Shown));
    assert_eq!(
      saved.settings_visibility(SettingsTab::Display),
      Ok(Visibility::Shown)
    );
    assert_eq!(
      saved.settings_visibility(SettingsTab::Battery),
      Ok(Visibility::Hidden)
    );

    Ok(())
  }

  #[test]
  fn obs_has_an_off_switch_only_when_its_desktop_entry_exists()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("settings-obs-applet"),
    )?;
    let at = root.join("status-bar.json");
    let applications = [root.join("applications")];
    let [application_folder] = &applications;
    let folders = std::slice::from_ref(&root);
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &root.join("obs.json"),
      include_bytes!("../../../files/usr/local/share/console/bar-applets/obs.json"),
    ))?;
    let Ok(absent) = rows_at(&at, folders, &applications);
    assert!(absent.iter().all(|row| row.says != "OBS stream status"));

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(application_folder),
    )?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &application_folder.join("com.obsproject.Studio.desktop"),
      b"[Desktop Entry]\nName=OBS Studio\n",
    ))?;
    let Ok(installed) = rows_at(&at, folders, &applications);
    let setting = installed
      .iter()
      .find(|row| row.says == "OBS stream status")
      .ok_or("missing OBS switch")?;
    assert_eq!(setting.control, Some(Control::Switch(Switch::Off)));
    assert_eq!(setting.picture, Picture::Named(Icon::Film));

    Ok(())
  }

  #[test]
  fn thickness_battery_and_resource_controls_extend_a_saved_configuration()
  -> Result<(), Box<dyn std::error::Error>> {
    let (folder, at) = prepare_folder()?;
    let preferences = Preferences::load(&at)?;
    assert_eq!(preferences.thickness, Thickness::Large);
    assert_eq!(preferences.battery_display, BatteryDisplay::Percentage);
    assert_eq!(
      preferences.widget_visibility(&Widget::Resource(Resource::Processor)),
      Ok(Visibility::Shown)
    );
    assert_eq!(
      preferences.visibility(Item::Battery),
      Ok(Visibility::Hidden)
    );

    let cpu_widget = Widget::Resource(Resource::Processor);
    let clock = Widget::BuiltIn(Item::Clock);
    let known = BTreeSet::from([cpu_widget.clone(), clock.clone()]);
    Preferences::update(&at, |current| {
      let Ok(()) = current.move_widget(&cpu_widget, Movement::To(Section::Center), &known);
      let Ok(()) = current.move_widget(&cpu_widget, Movement::Earlier, &known);
    })?;
    let saved = Preferences::load(&at)?;
    let Ok([start, center, end]) = saved.arrange([(clock, "Clock"), (cpu_widget, "CPU")]);
    assert!(matches!((start.len(), end.len()), (0, 0)));
    assert_eq!(center, ["CPU", "Clock"]);

    let Ok(updated) = rows_at(&at, std::slice::from_ref(&folder), &[]);
    assert!(
      updated
        .iter()
        .any(|row| (row.says.as_str(), row.opens, row.aside.as_str()) == ("CPU", true, "Center"))
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_folder() -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let (folder, at) = settings_fixture()?;
    let Ok(rows) = rows_at(&at, std::slice::from_ref(&folder), &[]);
    let picker = |title: &str| {
      rows
        .iter()
        .find(|row| row.says == title)
        .and_then(|row| row.choices.as_ref())
        .ok_or("missing status bar picker")
    };
    let thickness = picker("Thickness")?;
    let battery = picker("Battery display")?;
    assert_eq!(thickness.chosen, 1);
    assert_eq!(battery.chosen, 0);
    (thickness.choose)(&Nowhere, 2);
    (battery.choose)(&Nowhere, 1);

    let cpu = rows
      .iter()
      .find(|row| row.says == "CPU")
      .ok_or("missing CPU switch")?;
    assert_eq!(cpu.control, Some(Control::Switch(Switch::Off)));
    choose(cpu)?;
    Ok((folder, at))
  }
}
