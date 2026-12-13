use crate::sound;
use crate::sound::StreamVolume;
use console_application_settings_controls::level::{Muted, slider};
use console_application_settings_controls::rows::{choices, turned};
use console_core_controls::Switch;
use console_core_never::Never;
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Level, Row, Subject};
use console_sound_effects::SoundEffects;
use std::collections::BTreeSet;

pub(crate) struct SoundControls {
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
          let Ok(picker) = output_picker(&outputs, selected, controls.select);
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

fn output_picker(
  outputs: &[&sound::Thing],
  selected: u32,
  select: fn(&str),
) -> Result<Row, Never> {
  let labels = outputs
    .iter()
    .map(|output| {
      let Ok(label) = output.output_name();
      label
    })
    .collect();
  let names: Vec<_> = outputs.iter().map(|output| output.name.clone()).collect();
  let Ok(control) = choices(labels, selected, move |showing, which| {
    let Ok(at) = console_core_number_conversion::index(which);

    {
      match names.get(at) {
        Some(name) => {
          select(name);
          showing.refresh();
        }
        ::core::option::Option::None => {}
      };
    }
  });

  Row::picking("Output", control)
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
  let state = match effects {
    SoundEffects::On => Switch::On,
    SoundEffects::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = effects.flipped();
    let Ok(()) = console_sound_effects::LocalDefaults::run(turned.choose());

    showing.refresh();
  });

  turned("Sound Effects", state, turning)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_application_settings_controls::rows::adjustment;
  use console_core_number_conversion::index;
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

  fn offered<'a>(
    rows: &'a [Row],
    said: &str,
  ) -> Result<(Vec<&'a str>, Option<&'a str>), Failure> {
    let found = row(rows, said)?;
    let choices = found
      .choices
      .as_ref()
      .ok_or(format!("{said:?} carries no choices"))?;
    let Ok(at) = index(choices.chosen);
    let every: Vec<&str> = choices.said.iter().map(String::as_str).collect();
    let chosen = every.get(at).copied();

    Ok((every, chosen))
  }

  fn row<'a>(rows: &'a [Row], said: &str) -> Result<&'a Row, Failure> {
    let found = rows
      .iter()
      .find(|row| row.says == said)
      .ok_or(format!("no row says {said:?}"))?;

    Ok(found)
  }

  fn at(rows: &[Row], place: u32) -> Result<&Row, Failure> {
    let Ok(place_at) = index(place);
    let found = rows
      .get(place_at)
      .ok_or(format!("no row {place} among {}", rows.len()))?;

    Ok(found)
  }

  fn sound(sinks: &[sound::Thing], default: &str) -> Result<Vec<Row>, Never> {
    sound_rows(sinks, &[], default, {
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
    let Ok(rows) = sound_rows(&[], &playing, "", {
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
