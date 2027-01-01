use console_application_settings_sound::command::{ProcessingRequest, Request, carry, request};
use console_application_settings_sound::preferences::{self, BOOLEAN, Band, GAIN, Leveling};
use console_core_controls::Switch;
use console_core_never::Never;
use console_core_schema::{Codec, Effect, laws};
use console_device_external_programs::Programs;
use std::io;
use std::path::Path;
use std::process::{Command, Output};

const CONFIG: &str = include_str!(
  "../../../files/etc/wireplumber/wireplumber.conf.d/60-console-balanced-playback.conf"
);
const SCRIPT: &str = include_str!(
  "../../../files/usr/local/share/wireplumber/scripts/console-balanced-playback.lua"
);

fn declaration(key: &str) -> Result<&'static str, &'static str> {
  let (_, block) = CONFIG
    .split_once(&format!("{key} = {{"))
    .ok_or("missing WirePlumber key")?;
  let (fields, _) = block
    .split_once('}')
    .ok_or("unterminated WirePlumber setting")?;
  Ok(fields)
}

#[test]
fn the_six_preferences_match_the_installed_policy() -> Result<(), &'static str> {
  let (schema, _) = CONFIG
    .split_once("wireplumber.profiles")
    .ok_or("missing profiles")?;
  assert_eq!(schema.matches("console.balanced-playback.").count(), 6);
  assert!(CONFIG.contains("device.restore-routes = true"));
  assert!(CONFIG.contains("device.routes.default-sink-volume = 0.015625"));

  for &mode in Leveling::VARIANTS {
    let Ok(preference) = mode.preference();
    let Ok(key) = preference.key();
    let fields = declaration(key)?;
    let Ok(codec) = preference.schema();
    let default = codec
      .encode(&preference.default)
      .map_err(|_| "invalid switch")?;
    assert!(fields.contains("type = \"bool\""));
    assert!(
      fields
        .lines()
        .any(|line| line.trim() == format!("default = {default}"))
    );
    assert!(SCRIPT.contains(&format!("\"{key}\"")));
    assert_eq!(Leveling::KEY_SCHEMA.decode(key), Ok(mode));
    assert_eq!(laws::round_trip(codec, &preference.default), Ok(()));
  }

  for &band in Band::VARIANTS {
    let Ok(preference) = band.preference();
    let Ok(key) = preference.key();
    let Ok(label) = band.label();
    let fields = declaration(key)?;
    let Ok(codec) = preference.schema();
    let default = codec
      .encode(&preference.default)
      .map_err(|_| "invalid gain")?;
    let (min, max) = codec.0.clone().into_inner();
    assert!(fields.contains(&format!("name = \"{label}\"")));
    assert!(fields.contains("type = \"int\""));
    for expected in [
      format!("default = {default}"),
      format!("min = {min}"),
      format!("max = {max}"),
    ] {
      assert!(fields.lines().any(|line| line.trim() == expected));
    }
    assert_eq!(Band::KEY_SCHEMA.decode(key), Ok(band));
    let name = key
      .strip_prefix("console.balanced-playback.")
      .ok_or("unexpected prefix")?;
    assert!(SCRIPT.contains(&format!("\"{name}\"")));
  }
  Ok(())
}

#[test]
fn cli_and_live_reports_agree_on_the_band_and_gain() -> Result<(), &'static str> {
  assert_eq!(Band::WORD_SCHEMA.decode("midrange"), Ok(Band::Midrange));
  assert_eq!(Band::Midrange.key(), Ok("console.balanced-playback.mid"));
  for &band in Band::VARIANTS {
    let Ok(preference) = band.preference();
    let Ok(word) = band.word();
    for gain in -6..=6 {
      let words = ["equalizer".to_owned(), word.to_owned(), gain.to_string()];
      let result = request(&words).map_err(|_| "valid equalizer request rejected")?;
      assert_eq!(
        result,
        Request::Processing(ProcessingRequest::EqualizerSet { band, gain })
      );
      assert_eq!(laws::round_trip(&GAIN, &gain), Ok(()));
      let report = format!("Value: {gain} (Saved: 1)\n");
      let actual = preference.reported(&report).map_err(|_| "invalid report")?;
      assert_eq!(actual, gain);
    }
    for bad in ["7", "-7", "6.5", "false", "", "2147483648"] {
      let words = ["equalizer".to_owned(), word.to_owned(), bad.to_owned()];
      assert!(request(&words).is_err());
      assert!(preference.reported(&format!("Value: {bad}")).is_err());
    }
  }
  assert!(request(&["equalizer".into(), "mid".into(), "0".into()]).is_err());
  assert!(request(&["equalizer".into(), "bass".into(), " 1".into()]).is_err());
  let invalid = ProcessingRequest::EqualizerSet {
    band: Band::Bass,
    gain: 7,
  };
  let result = carry(&Request::Processing(invalid));
  assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
  Ok(())
}

#[derive(Default)]
struct WirePlumber {
  requests: Vec<Vec<String>>,
  invalid: Option<Band>,
}

impl Programs for WirePlumber {
  fn path_setting(&mut self) -> Result<Option<std::ffi::OsString>, Never> {
    Ok(None)
  }

  fn metadata(&mut self, _: &Path) -> io::Result<std::fs::Metadata> {
    Err(io::ErrorKind::Unsupported.into())
  }

  fn absolute(&mut self, _: &Path) -> io::Result<std::path::PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    let args: Vec<_> = command
      .get_args()
      .map(|arg| arg.to_string_lossy().into_owned())
      .collect();
    let value = match args.as_slice() {
      [_, key] if Leveling::KEY_SCHEMA.decode(key).is_ok() => "false",
      [_, key] if matches!(self.invalid, Some(band) if band.key() == Ok(key.as_str())) => "7",
      [_, key] if Band::KEY_SCHEMA.decode(key).is_ok() => "-4",
      [_, _, _, _] => "",
      _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    self.requests.push(args);
    Ok(Output {
      status: std::process::ExitStatus::default(),
      stdout: format!("Value: {value}\n").into_bytes(),
      stderr: Vec::new(),
    })
  }
}

#[test]
fn corrupt_live_values_stop_the_export_without_writing_defaults() {
  let mut provider = WirePlumber {
    invalid: Some(Band::Bass),
    ..WirePlumber::default()
  };
  let export = preferences::export().run(&mut provider);
  assert!(matches!(export, Err(error) if error.kind() == io::ErrorKind::InvalidData));
  assert_eq!(provider.requests.len(), 4);
  assert!(provider.requests.iter().all(|args| args.len() == 2));
}

#[test]
fn writes_validate_before_capture_and_exports_only_read_effective_values() -> io::Result<()> {
  let mut provider = WirePlumber::default();
  let Ok(mid) = Band::Midrange.preference();
  assert!(mid.save(-7).run(&mut provider).is_err());
  assert!(provider.requests.is_empty());
  mid.save(-6).run(&mut provider)?;
  let Ok(key) = mid.key();
  assert_eq!(provider.requests, [["settings", "--save", key, " -6"]]);

  for mode in Leveling::VARIANTS {
    let Ok(setting) = mode.preference();
    let Ok(key) = setting.key();
    for switch in [Switch::On, Switch::Off] {
      provider.requests.clear();
      setting.save(switch).run(&mut provider)?;
      let token = BOOLEAN
        .spelling(&switch)
        .map_err(|_| io::ErrorKind::InvalidData)?;
      assert_eq!(provider.requests, [["settings", "--save", key, token]]);
    }
  }

  provider.requests.clear();
  let values = preferences::export().run(&mut provider)?;
  assert_eq!(values.len(), 6);
  assert_eq!(provider.requests.len(), 6);
  for request in &provider.requests {
    let [action, key] = request.as_slice() else {
      return Err(io::ErrorKind::InvalidInput.into());
    };
    assert_eq!(action, "settings");
    let expected = match Leveling::KEY_SCHEMA.decode(key) {
      Ok(_) => "false",
      Err(_) => "-4",
    };
    assert_eq!(values.get(key).map(String::as_str), Some(expected));
  }
  Ok(())
}
