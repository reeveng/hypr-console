use crate::preferences::Leveling;
use crate::rows::{microphone_rows, playback_switch, sound_effects_with, sound_rows};
use crate::{Playback, Sound};
use console_application_settings_controls::{
  Freshness, Reading,
  rows::{previewed, unavailable},
};
use console_core_audio_stream_contract::microphone;
use console_core_controls::Switch;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_panel_user_interface::page::{Page, Row};

fn sound_settings<P: Sound, M: crate::MicrophoneSettings>(
  reading: Reading,
) -> Result<Vec<Row>, Never> {
  let Ok(playback) = P::playback(reading);
  let Ok(microphones) = microphone_section::<M>(reading);

  match playback.freshness {
    Freshness::Unavailable => unavailable_page::<P>(playback, microphones),
    Freshness::Preview | Freshness::Current => current_page::<P>(reading, playback, microphones),
  }
}

fn microphone_section<M: crate::MicrophoneSettings>(reading: Reading) -> Result<Vec<Row>, Never> {
  let Ok(mut provider) = M::microphones(reading);

  Ok(match microphone::inputs().run(&mut provider) {
    Ok(inputs) => {
      let Ok(rows) = microphone_rows::<M>(inputs);
      rows
    }
    Err(fault) => {
      console_core_logging::warn!("could not read microphones: {fault}");
      let Ok(row) = Row::placeholder("Microphone settings unavailable");
      vec![row]
    }
  })
}

fn unavailable_page<P: Sound>(
  playback: Playback,
  microphones: Vec<Row>,
) -> Result<Vec<Row>, Never> {
  let Ok(devices) = crate::sound::outputs(&playback.outputs);
  let Ok(mut previous) = unavailable(
    "Audio outputs",
    devices.map(|device| {
      let Ok(label) = device.output_name();
      label
    }),
  );
  previous.extend(microphones);
  let Ok(effects) = P::effects();
  let Ok(switch) = sound_effects_with::<P>(effects);
  previous.push(switch);

  Ok(previous)
}

fn current_page<P: Sound>(
  reading: Reading,
  playback: Playback,
  microphones: Vec<Row>,
) -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = sound_rows(
    &playback.outputs,
    &playback.playing,
    &playback.selected,
    microphones,
    playback.controls,
  );
  let Ok(()) = add_leveling::<P>(&mut rows, playback.leveling, playback.night);
  let Ok(playback_rows) = crate::playback::rows::<P>(reading);
  rows.extend(playback_rows);
  let Ok(effects) = P::effects();
  let Ok(switch) = sound_effects_with::<P>(effects);
  rows.push(switch);

  Ok(rows)
}

fn add_leveling<P: Sound>(
  rows: &mut Vec<Row>,
  leveling: Option<Switch>,
  night: Option<Switch>,
) -> Result<(), Never> {
  match leveling {
    Some(now) => push_leveling::<P>(rows, now, night),
    None => Ok(()),
  }
}

fn push_leveling<P: Sound>(
  rows: &mut Vec<Row>,
  now: Switch,
  night: Option<Switch>,
) -> Result<(), Never> {
  let Ok(label) = Leveling::Automatic.label();
  let Ok(row) = playback_switch(label, now, P::automatic_leveling);
  rows.push(row);

  match (now, night) {
    (Switch::On, Some(night_switch)) => {
      let Ok(night_label) = Leveling::Night.label();
      let Ok(night_row) = playback_switch(night_label, night_switch, P::night_mode);
      rows.push(night_row);
    }
    (Switch::Off, _) | (Switch::On, None) => {}
  }

  Ok(())
}

pub fn page(title: &str) -> Result<Page, Never> {
  page_with::<
    console_application_settings_controls::Linux,
    console_application_settings_controls::Linux,
  >(title)
}

pub fn page_with<P: Sound, M: crate::MicrophoneSettings>(title: &str) -> Result<Page, Never> {
  let Ok(page) = previewed(title, sound_settings::<P, M>);
  let Ok(playback) =
    page.with_subscription(console_program_contract::EventGroup::Sound, P::changed);
  playback.with_subscription(
    console_program_contract::EventGroup::Default(
      console_media_sound_effects::SoundEffects::SWITCH
        .key
        .to_owned(),
    ),
    console_device_events_client::again::always,
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_events_client::again::Worth;

  #[test]
  fn the_sound_tab_refreshes_for_playback_and_microphone_changes() -> Result<(), &'static str> {
    let Ok(page) = page("Sound");
    let effects = page
      .listens
      .get(&console_program_contract::EventGroup::Default(
        "sound-effects".to_owned(),
      ))
      .ok_or("the Sound tab has no sound-effects subscription")?;
    assert_eq!(effects(""), Ok(Worth::Querying));
    let subscription = page
      .listens
      .get(&console_program_contract::EventGroup::Sound)
      .ok_or("the Sound tab has no subscription")?;

    for event in [
      "Event 'new' on sink-input #74",
      "Event 'new' on source #61",
      "Event 'change' on source #61",
      "Event 'remove' on source #61",
      "Event 'change' on server",
    ] {
      assert_eq!(subscription(event), Ok(Worth::Querying), "{event}");
    }

    assert_eq!(
      subscription("Event 'new' on client #42"),
      Ok(Worth::Ignoring)
    );

    Ok(())
  }
}
