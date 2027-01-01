use crate::sound;
use crate::sound::StreamVolume;
use crate::{MicrophoneSettings, Sound, microphone::Edit};
use console_application_settings_controls::level::{Muted, Step, slider};
use console_application_settings_controls::rows::{choices, turned};
use console_core_audio_stream_contract::microphone::{Input, Inputs, Mute};
use console_core_controls::Switch;
use console_core_never::Never;
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Level, Row, Showing, Subject,
};
use console_media_sound_effects::SoundEffects;
use std::collections::{BTreeMap, BTreeSet};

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
  let Ok(()) = push_selected(&mut rows, &outputs, default, &controls);
  rows.extend(microphones);
  let Ok(()) = push_playing(&mut rows, &outputs, playing, &controls);

  Ok(rows)
}

fn push_selected(
  rows: &mut Vec<Row>,
  outputs: &[&sound::Thing],
  default: &str,
  controls: &SoundControls,
) -> Result<(), Never> {
  let Ok(selected) = sound::selected(outputs, default);
  let Ok(position) = console_core_number_conversion::index(selected);

  match outputs.get(position) {
    Some(output) => place_output(rows, outputs, output, selected, controls),
    None => {
      let Ok(row) = Row::placeholder("No audio output connected");
      rows.push(row);

      Ok(())
    }
  }
}

fn place_output(
  rows: &mut Vec<Row>,
  outputs: &[&sound::Thing],
  output: &sound::Thing,
  selected: u32,
  controls: &SoundControls,
) -> Result<(), Never> {
  let label = output_label(rows, outputs, output, selected, controls.select)?;
  let Ok(row) = volume_row(
    &label,
    &[output],
    sound::VolumeTarget::Output(output.index),
    controls,
  );
  rows.push(row);

  Ok(())
}

fn output_label(
  rows: &mut Vec<Row>,
  outputs: &[&sound::Thing],
  output: &sound::Thing,
  selected: u32,
  select: fn(&str),
) -> Result<String, Never> {
  match outputs {
    [_only] => {
      let Ok(name) = output.output_name();

      Ok(name)
    }
    _several => {
      let Ok(picker) = device_picker(
        "Output",
        outputs.iter().map(|candidate| {
          let Ok(name) = candidate.output_name();

          (name, candidate.name.clone())
        }),
        Some(selected),
        select,
      );
      rows.push(picker);

      Ok("Volume".to_string())
    }
  }
}

fn push_playing(
  rows: &mut Vec<Row>,
  outputs: &[&sound::Thing],
  playing: &[sound::Thing],
  controls: &SoundControls,
) -> Result<(), Never> {
  let Ok(apps) = sound::applications(playing);
  let mut mix = StreamVolume::Default;

  for (app, streams) in &apps {
    let Ok(next) = place_app(rows, app, streams, controls, mix);
    mix = next;
  }

  finish_mix(rows, mix, &apps, outputs, controls.reset)
}

fn place_app<'a>(
  rows: &mut Vec<Row>,
  app: &'a sound::App,
  streams: &'a [&sound::Thing],
  controls: &SoundControls,
  mix: StreamVolume,
) -> Result<StreamVolume, Never> {
  let first = match streams.first() {
    Some(matched_first) => matched_first,
    None => return Ok(mix),
  };
  let Ok(said) = first.display_name();
  let target = sound::VolumeTarget::App(app.clone());
  let Ok(row) = volume_row(&said, streams, target, controls);
  let Ok(adjusted) = app_volume(streams);
  let Ok(mix_2) = combined(mix, adjusted);
  let leveling = app_leveling(app, controls.bypassed.as_ref())?;
  let offer = Offer {
    said,
    app: app.clone(),
    adjusted,
    leveling,
    reset: controls.reset,
    change: controls.leveling,
  };
  let Ok(row_2) = with_menu(row, offer);
  rows.push(row_2);

  Ok(mix_2)
}

fn app_volume(streams: &[&sound::Thing]) -> Result<StreamVolume, Never> {
  Ok(StreamVolume::from(streams.iter().any(|stream| {
    sound::adjusted(stream) == Ok(StreamVolume::Adjusted)
  })))
}

fn combined(mix: StreamVolume, adjusted: StreamVolume) -> Result<StreamVolume, Never> {
  Ok(match adjusted {
    StreamVolume::Adjusted => StreamVolume::Adjusted,
    StreamVolume::Default => mix,
  })
}

fn app_leveling(
  app: &sound::App,
  bypassed: Option<&BTreeSet<String>>,
) -> Result<Option<(String, Switch)>, Never> {
  match bypassed {
    Some(bypassed_2) => keyed_leveling(app, bypassed_2),
    None => Ok(None),
  }
}

fn keyed_leveling(
  app: &sound::App,
  bypassed: &BTreeSet<String>,
) -> Result<Option<(String, Switch)>, Never> {
  let Ok(key) = app.leveling_key();
  Ok(key.map(|name| {
    let enabled = bypassed.get(&name).map_or(Switch::On, |_| Switch::Off);
    (name, enabled)
  }))
}

#[derive(Clone)]
struct Offer {
  said: String,
  app: sound::App,
  adjusted: StreamVolume,
  leveling: Option<(String, Switch)>,
  reset: fn(Option<&sound::App>),
  change: fn(&str, Switch) -> Result<(), Never>,
}

enum ShownLevel {
  Shown,
  Hidden,
}

impl From<bool> for ShownLevel {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Shown,
      false => Self::Hidden,
    }
  }
}

fn with_menu(row: Row, offer: Offer) -> Result<Row, Never> {
  let adjusted = offer.adjusted;
  let present = ShownLevel::from(offer.leveling.is_some());

  match (adjusted, present) {
    (StreamVolume::Adjusted, _) | (StreamVolume::Default, ShownLevel::Shown) => {
      offer_menu(row, offer)
    }
    (StreamVolume::Default, ShownLevel::Hidden) => Ok(row),
  }
}

fn offer_menu(row: Row, offer: Offer) -> Result<Row, Never> {
  let Ok(menu) = row.offering(move |showing| {
    let Ok(outcome) = present_actions(showing, offer.clone());

    outcome
  });

  Ok(menu)
}

fn present_actions(showing: &dyn Showing, offer: Offer) -> Result<ActionOutcome, Never> {
  let mut actions = Vec::new();

  match offer.adjusted {
    StreamVolume::Adjusted => actions.push("Reset to 100%"),
    StreamVolume::Default => {}
  }

  match &offer.leveling {
    Some((_, enabled)) => {
      let Ok(action) = leveling_action(*enabled);
      actions.push(action);
    }
    None => {}
  }

  let said = offer.said;
  let choice = Choice {
    adjusted: offer.adjusted,
    app: offer.app,
    leveling: offer.leveling,
    reset: offer.reset,
    change: offer.change,
  };
  showing.sure(
    &said,
    Subject(""),
    &actions,
    Box::new(move |showing_2, selected_2| {
      let Ok(()) = chosen(showing_2, selected_2, choice);
    }),
  );

  Ok(ActionOutcome::Stay)
}

fn leveling_action(enabled: Switch) -> Result<&'static str, Never> {
  Ok(match enabled {
    Switch::On => "Bypass Leveling",
    Switch::Off => "Use Global Leveling",
  })
}

struct Choice {
  adjusted: StreamVolume,
  app: sound::App,
  leveling: Option<(String, Switch)>,
  reset: fn(Option<&sound::App>),
  change: fn(&str, Switch) -> Result<(), Never>,
}

fn chosen(showing: &dyn Showing, selected: u32, choice: Choice) -> Result<(), Never> {
  match (choice.adjusted, selected) {
    (StreamVolume::Adjusted, 0) => (choice.reset)(Some(&choice.app)),
    (StreamVolume::Default, _) | (StreamVolume::Adjusted, 1..) => {
      let Ok(()) = apply_leveling(&choice.leveling, choice.change);
    }
  }

  showing.refresh();

  Ok(())
}

fn apply_leveling(
  leveling: &Option<(String, Switch)>,
  change: fn(&str, Switch) -> Result<(), Never>,
) -> Result<(), Never> {
  match leveling {
    Some((key, enabled)) => {
      let Ok(next) = flipped(*enabled);
      let Ok(()) = change(key, next);
    }
    None => {}
  }

  Ok(())
}

fn flipped(enabled: Switch) -> Result<Switch, Never> {
  Ok(match enabled {
    Switch::On => Switch::Off,
    Switch::Off => Switch::On,
  })
}

enum Occupied {
  Yes,
  No,
}

impl From<bool> for Occupied {
  fn from(occupied: bool) -> Self {
    match occupied {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn finish_mix(
  rows: &mut Vec<Row>,
  mix: StreamVolume,
  apps: &BTreeMap<sound::App, Vec<&sound::Thing>>,
  outputs: &[&sound::Thing],
  reset: fn(Option<&sound::App>),
) -> Result<(), Never> {
  match mix {
    StreamVolume::Adjusted => {
      let Ok(choose) = Handler::and_stay(move |showing| {
        reset(None);
        showing.refresh();
      });
      let Ok(row) = Row::new("Reset App Volumes", Aside("100%"), choose);
      rows.push(row);
    }
    StreamVolume::Default => {
      let Ok(()) = quiet_mix(
        rows,
        Occupied::from(apps.first_key_value().is_some()),
        outputs,
      );
    }
  }

  Ok(())
}

fn quiet_mix(
  rows: &mut Vec<Row>,
  occupied: Occupied,
  outputs: &[&sound::Thing],
) -> Result<(), Never> {
  match (occupied, outputs) {
    (Occupied::No, [_, ..]) => {
      let Ok(row) = Row::placeholder("Nothing else is playing");
      rows.push(row);
    }
    (Occupied::No, []) | (Occupied::Yes, _) => {}
  }

  Ok(())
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

  turned(SoundEffects::SWITCH.label, state, turning)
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
