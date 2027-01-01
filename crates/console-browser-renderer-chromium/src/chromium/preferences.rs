//! Preserve Chromium's existing profile settings when applying the browser policy.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use console_operating_system_atomic_writes::{LocalFiles, whole};
use serde_json::value::{RawValue, to_raw_value};

type Preferences = BTreeMap<String, Box<RawValue>>;

pub(super) fn write(profile: &Path) -> io::Result<()> {
  let defaults = profile.join("Default");
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    &defaults,
  ))?;
  let path = defaults.join("Preferences");
  let mut preferences = read(&path)?;
  set_private_preferences(&mut preferences)?;
  let bytes = serde_json::to_vec(&preferences)?;

  LocalFiles::run(whole(&path, &bytes)).map_err(io::Error::other)
}

fn read(path: &Path) -> io::Result<Preferences> {
  match LocalFiles::run(console_operating_system_atomic_writes::read_bytes(path)) {
    Ok(bytes) => {
      let previous: &RawValue = serde_json::from_slice(&bytes)?;
      preference_object(previous)
    }
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(Preferences::new()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn preference_object(raw: &RawValue) -> io::Result<Preferences> {
  match raw.get().trim_start().as_bytes().first() {
    Some(b'{') => serde_json::from_str(raw.get()).map_err(io::Error::from),
    Some(_) | None => Ok(Preferences::new()),
  }
}

fn preference_group(
  preferences: &mut Preferences,
  name: &str,
  update: impl FnOnce(&mut Preferences) -> io::Result<()>,
) -> io::Result<()> {
  let mut group = match preferences.get(name) {
    Some(previous) => preference_object(previous)?,
    None => Preferences::new(),
  };
  update(&mut group)?;
  let encoded = to_raw_value(&group)?;
  preferences.insert(name.to_owned(), encoded);
  Ok(())
}

fn set_private_preferences(preferences: &mut Preferences) -> io::Result<()> {
  preference_group(preferences, "intl", |intl| {
    let languages = to_raw_value("en-US")?;
    intl.insert("selected_languages".to_owned(), languages);
    Ok(())
  })?;
  preference_group(preferences, "profile", profile_policy)?;
  preference_group(preferences, "webrtc", |webrtc| {
    let policy = to_raw_value("disable_non_proxied_udp")?;
    webrtc.insert("ip_handling_policy".to_owned(), policy);
    Ok(())
  })
}

fn profile_policy(profile: &mut Preferences) -> io::Result<()> {
  let cookie_mode = to_raw_value(&1_u8)?;
  profile.insert("cookie_controls_mode".to_owned(), cookie_mode);
  preference_group(profile, "default_content_setting_values", deny_permissions)
}

fn deny_permissions(contents: &mut Preferences) -> io::Result<()> {
  let blocked = to_raw_value(&2_u8)?;

  for permission in [
    "media_stream_camera",
    "media_stream_mic",
    "geolocation",
    "sensors",
    "hid_guard",
    "serial_guard",
    "usb_guard",
    "bluetooth_guard",
    "bluetooth_scanning",
    "clipboard",
    "local_fonts",
  ] {
    contents.insert(permission.to_owned(), blocked.clone());
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_browser_renderer::invalid;

  fn group(preferences: &Preferences, key: &str) -> io::Result<Preferences> {
    let stored = preferences
      .get(key)
      .ok_or_else(|| invalid("preference group lost"))?;
    preference_object(stored)
  }

  #[test]
  fn privacy_updates_leave_other_chromium_preferences_intact() -> io::Result<()> {
    let mut preferences: Preferences = serde_json::from_str(
      r#"{"browser":[true,42],"profile":{"default_content_setting_values":{"font_size":14,"media_stream_camera":1}}}"#,
    )?;
    set_private_preferences(&mut preferences)?;
    assert_eq!(
      preferences.get("browser").map(|value| value.get()),
      Some("[true,42]")
    );
    let profile = group(&preferences, "profile")?;
    assert_eq!(
      profile.get("cookie_controls_mode").map(|value| value.get()),
      Some("1")
    );
    let settings = group(&profile, "default_content_setting_values")?;
    assert_eq!(
      settings.get("font_size").map(|value| value.get()),
      Some("14")
    );
    assert_eq!(
      settings.get("media_stream_camera").map(|value| value.get()),
      Some("2")
    );
    assert_eq!(
      settings.get("geolocation").map(|value| value.get()),
      Some("2")
    );

    Ok(())
  }
}
