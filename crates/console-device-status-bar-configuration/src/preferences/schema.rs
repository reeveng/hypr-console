//! The local file includes installed applet selections. A portable layout
//! contains only desktop widgets and cannot enable an applet on another host.

use super::{
  BatteryDisplay, Item, MAX_PREFERENCE_BYTES, Placement, Preferences, Resource, Thickness,
};
use crate::applets::{IdValidity, id_validity};
use crate::arrangement::{Section, Widget};
use crate::settings::Indicator;
use console_core_never::Never;
use console_core_schema::{Schema, Variant};
use console_panel_user_interface::settings::SettingsTab;
use serde::{Deserialize, Deserializer, de};
use std::collections::BTreeSet;
use std::io;

pub struct BarChoices {
  pub placements: &'static [Variant<Placement>],
  pub thicknesses: &'static [Variant<Thickness>],
  pub battery_displays: &'static [Variant<BatteryDisplay>],
  pub resources: &'static [Variant<Resource>],
  pub items: &'static [Item],
  pub settings: &'static [SettingsTab],
  pub sections: &'static [Section],
}

pub enum PreferencesSchema {
  Local,
  Portable,
}

pub(super) fn unique_selections<'de, T: Deserialize<'de> + Ord, D: Deserializer<'de>>(
  decoder: D,
) -> Result<BTreeSet<T>, D::Error> {
  let entries = Vec::<T>::deserialize(decoder)?;
  let mut selected = BTreeSet::new();

  for entry in entries {
    match selected.replace(entry) {
      Some(_duplicate) => return Err(de::Error::custom("duplicate status bar selection")),
      None => {}
    }
  }

  Ok(selected)
}

impl Preferences {
  pub const SCHEMA: PreferencesSchema = PreferencesSchema::Local;
  pub const PORTABLE: PreferencesSchema = PreferencesSchema::Portable;

  pub fn portable(&self) -> Result<Self, Never> {
    let mut exported = self.clone();
    exported.enabled_applets.clear();
    let Ok(()) = exported.arrangement.remove_applets();
    Ok(exported)
  }

  pub fn merge_portable(&self, incoming: &Self) -> io::Result<Self> {
    Self::PORTABLE.check(incoming)?;
    let mut merged = incoming.clone();
    merged.enabled_applets.clone_from(&self.enabled_applets);
    let Ok(()) = merged.arrangement.restore_applets(&self.arrangement);
    Self::SCHEMA.check(&merged)?;
    Ok(merged)
  }
}

impl PreferencesSchema {
  fn check_applet(&self, id: &str) -> io::Result<()> {
    let Ok(validity) = id_validity(id);

    match (self, validity) {
      (Self::Local, IdValidity::Valid) => Ok(()),
      (Self::Local, IdValidity::Invalid) => invalid("invalid status bar applet ID"),
      (Self::Portable, IdValidity::Valid | IdValidity::Invalid) => {
        invalid("applet selections belong to the local status bar")
      }
    }
  }

  fn check_widget(&self, widget: &Widget) -> io::Result<()> {
    match widget {
      Widget::Applet(id) => self.check_applet(id),
      Widget::Settings(tab) => check_shortcut(*tab),
      Widget::BuiltIn(_) | Widget::Resource(_) => Ok(()),
    }
  }

  fn check_layout(&self, preferences: &Preferences) -> io::Result<()> {
    let Ok(sections) = preferences.arrangement.sections();
    let mut placed = BTreeSet::new();

    for widget in sections.into_iter().flatten() {
      self.check_widget(widget)?;

      match placed.replace(widget) {
        Some(_duplicate) => return invalid("a status bar widget has more than one position"),
        None => {}
      }
    }

    Ok(())
  }
}

fn check_shortcut(tab: SettingsTab) -> io::Result<()> {
  let Ok(indicator) = tab.indicator();

  match indicator {
    Some(_built_in) => invalid("a status bar indicator must use its built-in item"),
    None => Ok(()),
  }
}

fn invalid<T>(message: &'static str) -> io::Result<T> {
  Err(io::Error::new(io::ErrorKind::InvalidData, message))
}

fn check_size(text: &str) -> io::Result<()> {
  match u32::try_from(text.len()) {
    Ok(0..=MAX_PREFERENCE_BYTES) => Ok(()),
    Ok(_) => invalid("status bar preferences exceed the file limit"),
    Err(_too_large) => invalid("status bar preferences exceed the file limit"),
  }
}

impl Schema for PreferencesSchema {
  type Value = Preferences;
  type Encoded = str;
  type Requirements = ();
  type Error = io::Error;
  type Description = BarChoices;

  fn describe(&self) -> Result<BarChoices, Never> {
    Ok(BarChoices {
      placements: Placement::NAME_SCHEMA_VARIANTS,
      thicknesses: Thickness::NAME_SCHEMA_VARIANTS,
      battery_displays: BatteryDisplay::NAME_SCHEMA_VARIANTS,
      resources: Resource::NAME_SCHEMA_VARIANTS,
      items: Item::VARIANTS,
      settings: SettingsTab::VARIANTS,
      sections: Section::VARIANTS,
    })
  }

  fn check(&self, value: &Preferences) -> io::Result<()> {
    for &tab in &value.enabled_settings {
      check_shortcut(tab)?;
    }

    for id in &value.enabled_applets {
      self.check_applet(id)?;
    }

    self.check_layout(value)
  }

  fn read(&self, text: &str, _: &mut ()) -> io::Result<Preferences> {
    check_size(text)?;
    serde_json::from_str(text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
  }

  fn write(&self, value: &Preferences, _: &mut ()) -> io::Result<String> {
    let text = serde_json::to_string_pretty(value)?;
    check_size(&text)?;
    Ok(text)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::preferences::{FILE_NAME, Visibility};
  use console_core_schema::Codec;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};

  #[test]
  fn older_files_keep_defaults_and_json_resource_names() -> io::Result<()> {
    let schema = Preferences::SCHEMA;
    let empty = schema.decode("{}")?;
    assert_eq!(empty, Preferences::default());
    let saved = schema.decode(r#"{"hidden":["battery"],"enabled_resources":["processor"]}"#)?;
    assert_eq!(
      saved.settings_visibility(SettingsTab::Battery),
      Ok(Visibility::Hidden)
    );
    assert_eq!(
      saved.widget_visibility(&Widget::Resource(Resource::Processor)),
      Ok(Visibility::Shown)
    );
    assert_eq!(saved.thickness, Thickness::Standard);
    assert_eq!(saved.placement, Placement::Top);
    assert_eq!(saved.battery_display, BatteryDisplay::Automatic);
    let encoded = schema.encode(&saved)?;
    let decoded = schema.decode(&encoded)?;
    assert_eq!(decoded, saved);
    Ok(())
  }

  #[test]
  fn invalid_values_do_not_fall_back_to_defaults() {
    for text in [
      "",
      r#"{"placement":"middle"}"#,
      r#"{"thickness":"tiny"}"#,
      r#"{"battery_display":"raw"}"#,
      r#"{"enabled_resources":["cpu"]}"#,
      r#"{"enabled_resources":["memory","memory"]}"#,
      r#"{"hidden":["clock","clock"]}"#,
      r#"{"hidden":["unknown"]}"#,
      r#"{"enabled_applets":["../outside"]}"#,
      r#"{"arrangement":{"start":[{"applet":"a/b"}]}}"#,
      r#"{"arrangement":{"start":[{"built-in":"clock"}],"end":[{"built-in":"clock"}]}}"#,
      r#"{"arrangement":{"end":[{"settings":"battery"}]}}"#,
      r#"{"command":"anything"}"#,
    ] {
      let result = Preferences::SCHEMA.decode_or(Some(text), Preferences::default());
      assert_eq!(
        result.map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidData),
        "{text}"
      );
    }
  }

  fn transferred_layout() -> io::Result<Preferences> {
    let sender = Preferences::SCHEMA.decode(
      r#"{
      "placement":"left","thickness":"large","battery_display":"percentage",
      "hidden":["clock"],"enabled_settings":["display"],"enabled_resources":["processor"],
      "enabled_applets":["sender"],
      "arrangement":{"end":[{"resource":"processor"},{"applet":"sender"},{"settings":"display"}]}
    }"#,
    )?;
    let Ok(portable) = sender.portable();
    let text = Preferences::PORTABLE.encode(&portable)?;
    assert_eq!(text.find("applet"), None);
    Preferences::PORTABLE.decode(&text)
  }

  #[test]
  fn portable_layout_keeps_applet_selection_and_positions_local() -> io::Result<()> {
    let imported = transferred_layout()?;
    let receiver = Preferences::SCHEMA.decode(r#"{
      "enabled_applets":["local"],
      "arrangement":{"start":[{"applet":"disabled"}],"end":[{"built-in":"music"},{"applet":"local"}]}
    }"#)?;
    let merged = receiver.merge_portable(&imported)?;
    let expected = Preferences::SCHEMA.decode(r#"{
      "placement":"left","thickness":"large","battery_display":"percentage",
      "hidden":["clock"],"enabled_settings":["display"],"enabled_resources":["processor"],
      "enabled_applets":["local"],
      "arrangement":{"start":[{"applet":"disabled"}],"end":[{"resource":"processor"},{"applet":"local"},{"settings":"display"}]}
    }"#)?;
    assert_eq!(merged, expected);
    let repeated = merged.merge_portable(&imported)?;
    assert_eq!(repeated, merged);
    Ok(())
  }

  fn refused<T: std::fmt::Debug + PartialEq>(result: io::Result<T>) -> Result<(), Never> {
    assert_eq!(
      result.map_err(|error| error.kind()),
      Err(io::ErrorKind::InvalidData)
    );
    Ok(())
  }

  #[test]
  fn no_import_can_select_or_reposition_an_applet() -> io::Result<()> {
    for text in [
      r#"{"enabled_applets":["example"]}"#,
      r#"{"arrangement":{"center":[{"applet":"example"}]}}"#,
    ] {
      let local = Preferences::SCHEMA.decode(text)?;
      let Ok(()) = refused(Preferences::PORTABLE.decode(text));
      let Ok(()) = refused(Preferences::PORTABLE.encode(&local));
      let Ok(()) = refused(Preferences::default().merge_portable(&local));
    }

    Ok(())
  }

  #[test]
  fn a_failed_update_preserves_the_original_file() -> Result<(), Box<dyn std::error::Error>> {
    let directory =
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::fresh("status-bar-schema"),
      )?;
    let Ok(folder) = filesystem::TemporaryPath::directory(directory, |_, fault| {
      console_core_logging::warn!("cleaning the preferences fixture: {fault}")
    });
    let path = folder.join(FILE_NAME);
    let empty = Preferences::load(&path)?;
    assert_eq!(empty, Preferences::default());
    let original = r#"{"placement":"bottom"}"#;
    LocalFiles::run(whole(&path, original.as_bytes()))?;
    let invalid = Preferences::update(&path, |saved| {
      let Ok(()) = saved.toggle_applet("../bad");
    });
    let Ok(()) = refused(invalid);
    let oversized = Preferences::update(&path, |saved| {
      for number in 0..800 {
        let Ok(()) = saved.toggle_applet(&format!("item{number:0100}"));
      }
    });
    let Ok(()) = refused(oversized);
    let after = LocalFiles::run(filesystem::read_text(&path))?;
    assert_eq!(after, original);
    check_broken_file(&path)
  }

  fn check_broken_file(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let broken = r#"{"enabled_resources":["unknown"]}"#;
    LocalFiles::run(whole(path, broken.as_bytes()))?;
    let refused_edit = Preferences::update(path, |saved| saved.placement = Placement::Right);
    let Ok(()) = refused(refused_edit);
    let after = LocalFiles::run(filesystem::read_text(path))?;
    assert_eq!(after, broken);
    Ok(())
  }
}
