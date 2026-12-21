use crate::sound;
use crate::sound::StreamVolume;
use crate::{MicrophoneSettings, Sound, microphone::Edit};
use console_application_settings_controls::level::{Muted, Step, slider};
use console_application_settings_controls::rows::{choices, turned};
use console_core_audio_stream_contract::microphone::{Input, Inputs, Mute};
use console_core_controls::Switch;
use console_core_never::Never;
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Level, Row, Subject};
use console_sound_effects::SoundEffects;
use std::collections::BTreeSet;

pub struct SoundControls {
  pub select: fn(&str),
  pub mute: fn(sound::VolumeTarget) -> Result<Handler, Never>,
  pub volume: fn(sound::VolumeTarget) -> Result<Level, Never>,
  pub reset: fn(Option<&sound::App>),
  pub bypassed: Option<BTreeSet<String>>,
  pub leveling: fn(&str, Switch) -> Result<(), Never>,
}

pub(crate) fn sound_rows(
  sinks: &[sound::Thing],
  playing: &[sound::Thing],
  default: &str,
  microphones: Vec<Row>,
  controls: SoundControls,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let Ok(available) = sound::outputs(sinks);
  let outputs: Vec<_> = available.collect();
  let Ok(selected) = sound::selected(&outputs, default);
  let Ok(position) = console_core_number_conversion::index(selected);

  match outputs.get(position) {
    Some(output) => {
      let label = match outputs.as_slice() {
        [_only] => {
          let Ok(name) = output.output_name();
          name
        }
        _several => {
          let Ok(picker) = device_picker(
            "Output",
            outputs.iter().map(|candidate| {
              let Ok(name) = candidate.output_name();
              (name, candidate.name.clone())
            }),
            Some(selected),
            controls.select,
          );
          rows.push(picker);
          "Volume".to_string()
        }
      };

      let Ok(row) = volume_row(
        &label,
        &[*output],
        sound::VolumeTarget::Output(output.index),
        &controls,
      );
      rows.push(row);
    }
    None => {
      let Ok(row) = Row::placeholder("No audio output connected");
      rows.push(row);
    }
  }

  rows.extend(microphones);

  let Ok(apps) = sound::applications(playing);
  let mut mix = StreamVolume::Default;

  for (app, streams) in &apps {
    let first = {
      let optional_first = streams.first();

      match optional_first {
        Some(matched_first) => matched_first,
        ::core::option::Option::None => continue,
      }
    };

    let Ok(said) = first.display_name();
    let target = sound::VolumeTarget::App(app.clone());
    let Ok(mut row) = volume_row(&said, streams, target, &controls);
    let adjusted = StreamVolume::from(
      streams
        .iter()
        .any(|stream| sound::adjusted(stream) == Ok(StreamVolume::Adjusted)),
    );

    match adjusted {
      StreamVolume::Adjusted => mix = StreamVolume::Adjusted,
      StreamVolume::Default => {}
    }

    let leveling = controls.bypassed.as_ref().and_then(|bypassed| {
      let key = ({
        let Ok(explicit_value) = app.leveling_key();
        explicit_value
      })?;
      let enabled = match Membership::from(bypassed.contains(&key)) {
        Membership::Included => Switch::Off,
        Membership::Excluded => Switch::On,
      };
      Some((key, enabled))
    });

    match (adjusted, &leveling) {
      (StreamVolume::Adjusted, _) | (StreamVolume::Default, Some(_)) => {
        let app_2 = app.clone();
        let reset = controls.reset;
        let change = controls.leveling;
        let Ok(menu) = row.offering(move |showing| {
          let app_3 = app_2.clone();
          let leveling_2 = leveling.clone();
          let mut actions = Vec::new();

          match adjusted {
            StreamVolume::Adjusted => actions.push("Reset to 100%"),
            StreamVolume::Default => {}
          }

          match &leveling_2 {
            Some((_, enabled)) => {
              actions.push(match enabled {
                Switch::On => "Bypass Leveling",
                Switch::Off => "Use Global Leveling",
              });
            }
            ::core::option::Option::None => {}
          }

          showing.sure(
            &said,
            Subject(""),
            &actions,
            Box::new(move |showing_2, selected_2| {
              match (adjusted, selected_2) {
                (StreamVolume::Adjusted, 0) => reset(Some(&app_3)),
                (StreamVolume::Default, _) | (StreamVolume::Adjusted, 1..) => match &leveling_2 {
                  Some((key, enabled)) => {
                    let next = match enabled {
                      Switch::On => Switch::Off,
                      Switch::Off => Switch::On,
                    };
                    let Ok(()) = change(key, next);
                  }
                  None => {}
                },
              }

              showing_2.refresh();
            }),
          );
          ActionOutcome::Stay
        });
        row = menu;
      }
      (StreamVolume::Default, None) => {}
    }

    rows.push(row);
  }

  match mix {
    StreamVolume::Adjusted => {
      let reset = controls.reset;
      let Ok(choose) = Handler::and_stay(move |showing| {
        reset(None);
        showing.refresh();
      });
      let Ok(row) = Row::new("Reset App Volumes", Aside("100%"), choose);
      rows.push(row);
    }
    StreamVolume::Default => match (apps.first_key_value(), outputs.as_slice()) {
      (None, [_, ..]) => {
        let Ok(row) = Row::placeholder("Nothing else is playing");
        rows.push(row);
      }
      (None, []) | (Some(_), _) => {}
    },
  }

  Ok(rows)
}

fn device_picker(
  label: &str,
  devices: impl Iterator<Item = (String, String)>,
  selected: Option<u32>,
  select: fn(&str),
) -> Result<Row, Never> {
  let mut labels = Vec::new();
  let mut names = Vec::new();
  let chosen = match selected {
    Some(position) => position,
    None => {
      labels.push("Select…".to_string());
      names.push(None);
      0
    }
  };

  for (device, id) in devices {
    labels.push(device);
    names.push(Some(id));
  }

  let Ok(control) = choices(labels, chosen, move |showing, which| {
    let Ok(at) = console_core_number_conversion::index(which);

    match names.get(at) {
      Some(Some(name)) => {
        select(name);
        showing.refresh();
      }
      Some(None) | None => {}
    }
  });

  Row::picking(label, control)
}

pub(crate) fn microphone_rows<P: MicrophoneSettings>(inputs: Inputs) -> Result<Vec<Row>, Never> {
  let Inputs { devices, selected } = inputs;
  let active = (0_u32..)
    .zip(&devices)
    .find(|(_, source)| Some(&source.id) == selected.as_ref());
  let mut rows = Vec::new();

  match (devices.as_slice(), active) {
    ([], _) => {
      let Ok(row) = Row::placeholder("No microphone connected");
      return Ok(vec![row]);
    }
    ([_], Some(_)) => {}
    ([_], None) | ([_, _, ..], _) => {
      let chosen = active.map(|(position, _)| position);
      let options = devices
        .iter()
        .map(|device| (device.label.clone(), device.id.clone()));
      let Ok(picker) = device_picker("Input", options, chosen, |name| {
        let Ok(()) = Edit::Select.apply::<P>(name);
      });
      rows.push(picker);
    }
  }

  match active {
    Some((_, source)) => {
      let Ok(volume) = microphone_volume::<P>(source);
      let Ok(mute) = microphone_mute::<P>(source);
      rows.extend([volume, mute]);
    }
    None => {}
  }

  Ok(rows)
}

fn microphone_volume<P: MicrophoneSettings>(source: &Input) -> Result<Row, Never> {
  let name = source.id.clone();
  let level = source.percent;
  let Ok(standing) = slider(level);
  let Ok(row) = Row::text("Microphone Volume", Aside(&format!("{level}%")));
  let Ok(adjustable) = row.adjusting(move |step| {
    let Ok(()) = Edit::Adjust(Step(step)).apply::<P>(&name);
  });

  adjustable.sliding(standing)
}

fn microphone_mute<P: MicrophoneSettings>(source: &Input) -> Result<Row, Never> {
  let name = source.id.clone();
  let (now, next) = match source.mute {
    Mute::Muted => (Switch::On, Mute::Live),
    Mute::Live => (Switch::Off, Mute::Muted),
  };
  let Ok(change) = Handler::and_stay(move |showing| {
    let Ok(()) = Edit::Mute(next).apply::<P>(&name);
    showing.refresh();
  });

  turned("Mute Microphone", now, change)
}

fn volume_row(
  label: &str,
  streams: &[&sound::Thing],
  target: sound::VolumeTarget,
  controls: &SoundControls,
) -> Result<Row, Never> {
  let muted = Muted::from(streams.iter().all(|stream| stream.mute == Muted::Yes));
  let Ok(at) = sound::loudest(streams);
  let Ok(level) = console_application_settings_controls::level::said(at, muted);
  let Ok(standing) = slider(at);
  let Ok(silence) = (controls.mute)(target.clone());
  let Ok(turning) = (controls.volume)(target);
  let Ok(row) = Row::new(label, Aside(&level), silence);
  let Ok(leveled) = row.with_level(turning);

  leveled.sliding(standing)
}

pub(crate) fn playback_switch(
  label: &str,
  now: Switch,
  change: fn(Switch) -> Result<(), Never>,
) -> Result<Row, Never> {
  let next = match now {
    Switch::On => Switch::Off,
    Switch::Off => Switch::On,
  };
  let Ok(choose) = Handler::and_stay(move |showing| {
    let Ok(()) = change(next);
    showing.refresh();
  });
  turned(label, now, choose)
}

pub fn sound_effects(effects: SoundEffects) -> Result<Row, Never> {
  sound_effects_with::<console_application_settings_controls::Linux>(effects)
}

pub(crate) fn sound_effects_with<P: Sound>(effects: SoundEffects) -> Result<Row, Never> {
  let state = match effects {
    SoundEffects::On => Switch::On,
    SoundEffects::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = effects.flipped();
    let Ok(()) = P::set_effects(turned);

    showing.refresh();
  });

  turned("Sound Effects", state, turning)
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_application_settings_controls::rows::adjustment;
  use console_panel_user_interface::page::Control;

  type Failure = Box<dyn std::error::Error>;

  fn nothing() -> Result<Level, Never> {
    adjustment(|_| ())
  }

  fn silence(_: i64, _: &'static str) -> Result<Handler, Never> {
    Handler::and_stay(|_| ())
  }

  fn says(rows: &[Row]) -> Result<Vec<&str>, Never> {
    Ok(rows.iter().map(|row| row.says.as_str()).collect())
  }

  use console_application_settings_controls::rows::testing::{at, offered, row};

  fn sound(sinks: &[sound::Thing], default: &str) -> Result<Vec<Row>, Never> {
    sound_rows(sinks, &[], default, Vec::new(), {
      let Ok(explicit_value) = test_sound_controls();
      explicit_value
    })
  }

  #[must_use]
  fn test_sound_controls() -> core::result::Result<SoundControls, Never> {
    Ok(SoundControls {
      select: |_| {},
      mute: |_| silence(0, ""),
      volume: |_| nothing(),
      reset: |_| {},
      bypassed: None,
      leveling: |_, _| Ok(()),
    })
  }

  #[test]
  fn sound_effects_say_whether_they_are_on() {
    let Ok(off) = sound_effects(SoundEffects::Off);
    let Ok(on) = sound_effects(SoundEffects::On);

    assert_eq!(
      (off.says.as_str(), off.control),
      ("Sound Effects", Some(Control::Switch(Switch::Off)))
    );
    assert_eq!(on.control, Some(Control::Switch(Switch::On)));
    assert!(off.does.is_some(), "the row is a switch someone can press");
  }

  #[test]
  fn only_the_default_microphone_has_controls() -> Result<(), Failure> {
    use console_application_settings_controls::Linux;
    let report = r#"[
      {"name":"output.monitor"},
      {"name":"monitor","properties":{"device.class":"monitor"}},
      {"name":"playback","monitor_source":"sink"},
      {"name":"loopback","monitor_of_sink":0},
      {"name":"fallback","properties":{"wireplumber.is-fallback":"true"}},
      {"name":"mic","description":"Built-in","monitor_source":"","mute":false},
      {"name":"usb","description":"USB","monitor_of_sink":4294967295,"mute":true,"volume":{"mono":{"value_percent":"65%"}}}
    ]"#;
    let devices = sound::decode(report)?;
    let Ok(inputs) = crate::linux::input_devices(&devices, "usb\n");
    let Ok(rows) = microphone_rows::<Linux>(inputs);
    let (labels, selected) = offered(&rows, "Input")?;
    assert_eq!(labels, ["Built-in", "USB"]);
    assert_eq!(selected, Some("USB"));
    let volume = row(&rows, "Microphone Volume")?;
    assert_eq!(volume.aside, "65%");
    assert!(volume.level.is_some());
    let mute = row(&rows, "Mute Microphone")?;
    assert_eq!(mute.control, Some(Control::Switch(Switch::On)));
    assert!(mute.does.is_some());
    let Ok(missing) = crate::linux::input_devices(&devices, "gone");
    let Ok(unselected) = microphone_rows::<Linux>(missing);
    assert_eq!(says(&unselected), Ok(vec!["Input"]));
    let Ok(empty) = microphone_rows::<Linux>(Inputs::default());
    assert_eq!(says(&empty), Ok(vec!["No microphone connected"]));
    Ok(())
  }

  #[test]
  fn the_speaker_volume_is_a_level() -> Result<(), Failure> {
    let Ok(sinks) = sound::read(r#"[{"index": 1, "name": "a", "volume": {}}]"#);
    let Ok(speakers) = sound(&sinks, "a");

    let speakers_first = at(&speakers, 0)?;
    assert!(
      speakers_first.level.is_some(),
      "the speakers are not a level"
    );

    Ok(())
  }

  #[test]
  fn choosing_an_output_shows_its_own_volume() -> Result<(), Failure> {
    let Ok(sinks) = sound::read(
      r#"[
      {"name":"speakers","description":"Speakers","volume":{"mono":{"value_percent":"60%"}}},
      {"name":"headphones","description":"Headphones","volume":{"mono":{"value_percent":"25%"}}}
    ]"#,
    );
    let Ok(speakers) = sound(&sinks, "speakers");
    let Ok(headphones) = sound(&sinks, "headphones");

    let (_, speaker_output) = offered(&speakers, "Output")?;
    let (_, headphone_output) = offered(&headphones, "Output")?;
    let speaker_volume = row(&speakers, "Volume")?;
    let headphone_volume = row(&headphones, "Volume")?;
    assert_eq!(speaker_output, Some("Speakers"));
    assert_eq!(headphone_output, Some("Headphones"));
    assert_eq!(speaker_volume.aside, "60%");
    assert_eq!(headphone_volume.aside, "25%");
    Ok(())
  }

  #[test]
  fn an_app_has_one_slider_and_its_changed_volumes_can_be_reset() -> Result<(), Failure> {
    let Ok(playing) = sound::read(
      r#"[
        {"index":1,"properties":{"application.id":"browser","application.name":"Browser","media.name":"Video"},"volume":{"mono":{"value_percent":"40%"}}},
        {"index":2,"properties":{"application.id":"browser","application.name":"Browser","media.name":"Music"},"volume":{"mono":{"value_percent":"55%"}}},
        {"index":3,"properties":{"application.id":"game","application.name":"Game"},"volume":{"mono":{"value_percent":"100%"}}},
        {"index":4,"properties":{"console.balance.output":"9","application.name":"Filter"}}
      ]"#,
    );
    let Ok(rows) = sound_rows(&[], &playing, "", Vec::new(), {
      let Ok(explicit_value) = test_sound_controls();
      explicit_value
    });
    let browser = row(&rows, "Browser")?;
    assert_eq!(browser.aside, "55%");
    assert!(browser.more.is_some());
    let game = row(&rows, "Game")?;
    assert!(game.more.is_none());
    let labels = says(&rows)?;
    assert_eq!(
      labels,
      [
        "No audio output connected",
        "Browser",
        "Game",
        "Reset App Volumes"
      ]
    );
    Ok(())
  }

  #[test]
  fn an_unavailable_output_is_shown_without_a_volume_control() {
    let Ok(rows) = sound(&[], "");

    assert_eq!(says(&rows), Ok(vec!["No audio output connected"]));
  }
}
