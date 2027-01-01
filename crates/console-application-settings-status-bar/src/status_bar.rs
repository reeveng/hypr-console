use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use console_core_schema::{Effect, Equivalence, Identity, Schema, Variant};

use std::collections::BTreeSet;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use console_application_settings_controls::rows::choices;
use console_core_controls::Switch;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_status_bar_configuration::applets;
use console_device_status_bar_configuration::arrangement::{Movement, Section, Widget};
use console_device_status_bar_configuration::preferences::{
  BarChoices, Item, Placement, Preferences, Visibility,
};
#[cfg(test)]
use console_device_status_bar_configuration::preferences::{
  BatteryDisplay, FILE_NAME, Resource, Thickness,
};
#[cfg(test)]
use console_device_status_bar_configuration::settings::Indicator;
use console_panel_user_interface::icons::Icon;
use console_panel_user_interface::page::{Aside, Handler, NOW, Picture, Row, Showing, Subject};
#[cfg(test)]
use console_panel_user_interface::settings::SettingsTab;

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

  let Ok(options) = Preferences::SCHEMA.describe();

  for placement in options.placements {
    let Ok(row) = position_row::<P>(at, preferences.placement, placement);
    rows.push(row);
  }

  let Ok(size) = choice_row::<P, _>(
    at,
    "Thickness",
    preferences.thickness,
    options.thicknesses,
    |saved, thickness| saved.thickness = thickness,
  );
  let Ok(battery) = choice_row::<P, _>(
    at,
    "Battery display",
    preferences.battery_display,
    options.battery_displays,
    |saved, display| saved.battery_display = display,
  );
  rows.extend([size, battery]);

  let Ok(known) = switches::<P>(&mut rows, at, &preferences, &options, applets);

  match applets {
    [] => {
      let Ok(row) = Row::text("No applets installed", Aside(""));
      rows.push(row);
    }
    [_, ..] => {}
  }

  let Ok(arrangement) = arrangement_rows::<P>(at, &preferences, known, options.sections);
  rows.extend(arrangement);

  Ok(rows)
}

fn switches<P: crate::StatusBar>(
  rows: &mut Vec<Row>,
  at: &Path,
  preferences: &Preferences,
  options: &BarChoices,
  applets: &[applets::Applet],
) -> Result<Vec<NamedWidget>, Never> {
  let Ok(groups) = widget_groups(options, applets);
  let mut known = Vec::new();

  for (heading, widgets) in groups {
    let Ok(section) = Row::naming(heading, Aside(""));
    rows.push(section);

    for named in widgets {
      let Ok(row) = visibility::<P>(at, preferences, &named);
      rows.push(row);

      match named.widget {
        Widget::BuiltIn(Item::UpdateProgress) => {}
        Widget::BuiltIn(_) | Widget::Settings(_) | Widget::Resource(_) | Widget::Applet(_) => {
          known.push(named)
        }
      }
    }
  }

  Ok(known)
}

fn choice_row<P: crate::StatusBar, T: Copy + Eq + Send + Sync + 'static>(
  at: &Path,
  title: &str,
  selected: T,
  values: &'static [Variant<T>],
  change: impl Fn(&mut Preferences, T) + Send + Sync + 'static,
) -> Result<Row, Never> {
  let path = at.to_path_buf();
  let labels = values
    .iter()
    .map(|value| value.encoded.to_owned())
    .collect();
  let Ok(current) = Identity::<T>::SCHEMA
    .position_by_key(values, &selected, |entry| entry.value)
    .run(&mut ());
  let Ok(chosen) = match current {
    Some(found) => fitted(found),
    None => return Row::text(title, Aside("Unavailable")),
  };

  let Ok(control) = choices(labels, chosen, move |showing, position| {
    let Ok(offset) = index(position);

    match values.get(offset) {
      Some(value) => {
        let Ok(()) = save::<P>(&path, showing, |preferences| {
          change(preferences, value.value)
        });
      }
      None => {}
    }
  });

  Row::picking(title, control)
}

struct NamedWidget {
  widget: Widget,
  name: String,
  icon: Icon,
}

fn widget_groups(
  options: &BarChoices,
  applets: &[applets::Applet],
) -> Result<[(&'static str, Vec<NamedWidget>); 4], Never> {
  let Ok(standalone) = Item::standalone();
  let items = standalone.map(|item| {
    let Ok(name) = item.name();
    let Ok(icon) = item.icon();
    NamedWidget {
      widget: Widget::BuiltIn(item),
      name: name.to_owned(),
      icon,
    }
  });
  let settings = options.settings.iter().map(|&tab| {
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
  let resources = options.resources.iter().map(|resource| NamedWidget {
    widget: Widget::Resource(resource.value),
    name: resource.encoded.to_owned(),
    icon: Icon::Display,
  });

  Ok([
    ("Live resource usage", resources.collect()),
    ("Built-in items", items.collect()),
    ("Settings applets", settings.collect()),
    ("Installed applets", installed.collect()),
  ])
}

fn arrangement_rows<P: crate::StatusBar>(
  at: &Path,
  preferences: &Preferences,
  known: Vec<NamedWidget>,
  sections: &[Section],
) -> Result<Vec<Row>, Never> {
  let Ok(heading) = Row::naming("Item layout", Aside(""));
  let mut rows = vec![heading];
  let available: BTreeSet<_> = known.iter().map(|named| named.widget.clone()).collect();
  let shown = known.into_iter().flat_map(|named| {
    let Ok(shown) = preferences.widget_visibility(&named.widget);

    match shown {
      Visibility::Shown => Some((named.widget.clone(), named)),
      Visibility::Hidden => None,
    }
  });
  let Ok(groups) = preferences.arrange(shown);

  for (&section, group) in sections.iter().zip(groups) {
    let Ok(location) = section.name(preferences.placement);
    let Ok(last) = fitted::<_, u32>(group.len().within_limits_subtract(1));

    for (position, named) in (0_u32..).zip(group) {
      let targets = sections
        .iter()
        .copied()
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
  option: &Variant<Placement>,
) -> Result<Row, Never> {
  let placement = option.value;
  let at_2 = at.to_path_buf();
  let Ok(relation) = Identity::<Placement>::SCHEMA.equivalent(&current, &placement);
  let aside = match relation {
    Equivalence::Equal => NOW,
    Equivalence::Different => "",
  };
  let name = option.encoded;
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
  preferences: &Preferences,
  named: &NamedWidget,
) -> Result<Row, Never> {
  let path = at.to_path_buf();
  let widget = named.widget.clone();
  let Ok(visible) = preferences.widget_visibility(&widget);
  let Ok(handler) = Handler::and_stay(move |showing| {
    let Ok(()) = save::<P>(&path, showing, |saved| {
      let Ok(()) = saved.set_widget(&widget, None);
    });
  });
  let Ok(row) = Row::new(&named.name, Aside(""), handler);
  let Ok(pictured) = row.picturing(Picture::Named(named.icon));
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
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("settings-status-bar"),
    )?;
    let configuration = folder.join("config");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&configuration),
    )?;
    let at = configuration.join(FILE_NAME);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&at, br#"{"hidden":["battery"]}"#),
    )?;
    let applet_at = folder.join("example.json");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&applet_at, br#"{"name":"Example applet"}"#),
    )?;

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
    let Ok(found) =
      console_core_schema::first_by_key(rows, name, |row| row.says.as_str()).run(&mut ());
    found.ok_or_else(|| Box::from("missing setting"))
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
    let Ok(options) = Preferences::SCHEMA.describe();
    for edge in options.placements {
      let option = setting(rows, edge.encoded)?;
      choose(option)?;
      let load = Preferences::load(at)?;
      assert_eq!(load.placement, edge.value);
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
    let original = Preferences::load(at)?;
    for name in ["Clock", "Example applet", "Display"] {
      let switch = setting(rows, name)?;
      choose(switch)?;
    }

    let saved = Preferences::load(at)?;
    assert_eq!(saved.placement, original.placement);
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
  fn every_resource_switch_also_controls_a_layout_row() -> Result<(), Box<dyn std::error::Error>>
  {
    let (folder, at) = settings_fixture()?;
    let folders = std::slice::from_ref(&folder);
    let Ok(options) = Preferences::SCHEMA.describe();
    let Ok(rows) = rows_at(&at, folders, &[]);

    for resource in options.resources {
      let switch = setting(&rows, resource.encoded)?;
      assert_eq!(switch.control, Some(Control::Switch(Switch::Off)));
      choose(switch)?;
    }

    let Ok(updated) = rows_at(&at, folders, &[]);
    check_resource_layout(&updated, &options)
  }

  fn check_resource_layout(
    rows: &[Row],
    options: &BarChoices,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let layout = rows
      .iter()
      .map(|row| (row.says.as_str(), row.opens))
      .collect::<BTreeSet<_>>();

    for resource in options.resources {
      let switch = setting(rows, resource.encoded)?;
      assert_eq!(switch.control, Some(Control::Switch(Switch::On)));
      let entry = (resource.encoded, true);
      assert_eq!(layout.get(&entry), Some(&entry));
    }

    Ok(())
  }

  #[test]
  fn obs_has_an_off_switch_only_when_its_desktop_entry_exists()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("settings-obs-applet"),
    )?;
    let at = root.join(FILE_NAME);
    let applications = [root.join("applications")];
    let [application_folder] = &applications;
    let folders = std::slice::from_ref(&root);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &root.join("obs.json"),
        include_bytes!("../../../files/usr/local/share/console/bar-applets/obs.json"),
      ),
    )?;
    let Ok(absent) = rows_at(&at, folders, &applications);
    assert!(absent.iter().all(|row| row.says != "OBS stream status"));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(application_folder),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &application_folder.join("com.obsproject.Studio.desktop"),
        b"[Desktop Entry]\nName=OBS Studio\n",
      ),
    )?;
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
