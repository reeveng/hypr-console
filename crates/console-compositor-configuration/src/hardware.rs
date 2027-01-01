//! Validate all cross-output references before installing a configuration.
//! A missing connector is allowed so a dock can be attached after login.

use super::OutputDocument;
use console_core_computer_concepts::Equality;
use console_core_display_modes::HardwareSettings;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

pub(super) fn compile(
  additional_cards: Vec<u8>,
  requested: &BTreeMap<String, OutputDocument>,
) -> io::Result<HardwareSettings> {
  let mut hardware = HardwareSettings::default();
  let mut seen = BTreeSet::new();

  for card in additional_cards {
    match (card, Equality::from(seen.insert(card))) {
      (0..=63, Equality::Equal) => hardware.additional_cards.push(card),
      _ => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "DRM card numbers must be unique and in 0..=63",
        ));
      }
    }
  }

  for (name, output) in requested {
    match output.mirror.as_deref() {
      Some(source) => {
        match (
          source.trim(),
          requested.get(source).and_then(|spec| spec.mirror.as_ref()),
        ) {
          ("", _) | (_, Some(_)) => {
            return Err(io::Error::new(
              io::ErrorKind::InvalidData,
              "a mirror needs a nonempty source that is not itself a mirror",
            ));
          }
          (_, None) => {}
        }

        let _previous = hardware.mirrors.insert(name.clone(), source.to_owned());
      }
      None => {}
    }

    match Equality::from(output.signal == Default::default()) {
      Equality::Equal => {}
      Equality::Unequal => {
        let _previous = hardware.signals.insert(name.clone(), output.signal);
      }
    }
  }

  Ok(hardware)
}

#[cfg(test)]
mod tests {
  use super::super::Settings;
  use console_core_display_modes::{DynamicRange, SyncMode};
  use std::io;

  #[test]
  fn example_from_the_editor_schema_is_accepted_by_the_runtime() -> io::Result<()> {
    let schema: serde_json::Map<String, serde_json::Value> = serde_json::from_str(include_str!(
      "../../console-compositor-wayland-service/compositor.schema.json"
    ))?;
    let examples = schema
      .get("examples")
      .and_then(serde_json::Value::as_array)
      .ok_or_else(|| io::Error::other("missing compositor examples"))?;
    assert!(!examples.is_empty());

    for example in examples {
      let bytes = serde_json::to_vec(example)?;
      let _settings = Settings::decode(&bytes)?;
    }

    Ok(())
  }

  #[test]
  fn reads_an_optional_second_gpu_and_a_mirrored_hdr_output() -> io::Result<()> {
    let settings = Settings::decode(
      br#"{
      "version": 1,
      "additional_drm_cards": [2],
      "outputs": {
        "eDP-1": {"signal": {"adaptive_sync": "on"}},
        "card2:DP-1": {"mirror": "eDP-1", "signal": {"hdr": "hdr10", "adaptive_sync": "off"}}
      }
    }"#,
    )?;
    let config = settings.outputs.hardware;
    assert_eq!(config.additional_cards, [2]);
    assert_eq!(
      config.mirrors.get("card2:DP-1").map(String::as_str),
      Some("eDP-1")
    );
    assert!(matches!(
      config.signals.get("card2:DP-1").map(|mode| mode.hdr),
      Some(DynamicRange::Hdr10)
    ));
    assert!(matches!(
      config.signals.get("eDP-1").map(|mode| mode.adaptive_sync),
      Some(SyncMode::On)
    ));
    Ok(())
  }

  #[test]
  fn rejects_cycles_chains_duplicates_and_misspelled_signals() -> io::Result<()> {
    for document in [
      r#"{"version":1,"additional_drm_cards":[1,1]}"#,
      r#"{"version":1,"additional_drm_cards":[64]}"#,
      r#"{"version":1,"outputs":{"A":{"mirror":"A"}}}"#,
      r#"{"version":1,"outputs":{"A":{"mirror":"B"},"B":{"mirror":"A"}}}"#,
      r#"{"version":1,"outputs":{"A":{"mirror":"B"},"B":{"mirror":"C"}}}"#,
      r#"{"version":1,"outputs":{"A":{"signal":{"hdr":"on"}}}}"#,
      r#"{"version":1,"outputs":{"A":{"signal":{"adapive_sync":"on"}}}}"#,
    ] {
      match Settings::decode(document.as_bytes()) {
        Ok(_) => {
          return Err(io::Error::other(format!(
            "accepted invalid settings {document}"
          )));
        }
        Err(_rejected) => continue,
      }
    }

    Ok(())
  }
}
