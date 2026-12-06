use crate::rocker::{preview, sound_server};
use crate::rows::{SoundControls, playback_switch, sound_effects, sound_rows};
use crate::sound;
use console_application_settings_controls::level::{Muted, Step, apply_step};
use console_application_settings_controls::rows::{adjustment, computed};
use console_core_controls::Switch;
use console_core_external_programs::{Effect, LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Handler, Level, Page};
use console_panel_user_interface::running::run_output;
use console_sound_effects::SoundEffects;
use std::io;

fn pactl(arguments: &[&str]) -> Result<String, Never> {
  console_panel_user_interface::running::background(run_output(Program::Pactl, arguments))
}

fn of_kind(kind: &str) -> Result<Vec<sound::Thing>, Never> {
  let Ok(said) = pactl(&["-f", "json", "list", &format!("{kind}s")]);

  sound::read(&said)
}

fn hush(target: sound::VolumeTarget) -> Result<Handler, Never> {
  Handler::and_stay(move |showing| {
    let Ok(kind) = target.kind();
    let Ok(items) = of_kind(kind);
    let items_2: Vec<_> = items
      .iter()
      .filter(|item| target.matches(item) == Ok(sound::TargetMatch::Selected))
      .collect();
    let mute = match {
      ::core::primitive::bool::then_some(items_2.iter().all(|item| item.mute == Muted::Yes), ())
    } {
      ::core::option::Option::Some(()) => "0",
      ::core::option::Option::None => "1",
    };

    for item in items_2 {
      let Ok(_) = pactl(&[&format!("set-{kind}-mute"), &item.index.to_string(), mute]);
    }

    showing.refresh();
  })
}

fn select_sound_output(name: &str) -> core::result::Result<(), console_core_never::Never> {
  {
    match crate::rocker::LocalPrograms::run(sound_server(&["set-default-sink", name])) {
      Ok(_) => {}
      Err(fault) => console_core_logging::warn!("could not select the audio output: {fault}"),
    }
  };

  Ok(())
}

#[derive(PartialEq)]
enum VolumeChange {
  Applied,
  Failed,
}

struct VolumeSetting<'a> {
  kind: &'a str,
  index: i64,
  volume: &'a str,
}

fn set_volume(setting: VolumeSetting<'_>) -> core::result::Result<VolumeChange, Never> {
  let VolumeSetting {
    kind,
    index,
    volume,
  } = setting;
  Ok(
    match crate::rocker::LocalPrograms::run(sound_server(&[
      &format!("set-{kind}-volume"),
      &index.to_string(),
      volume,
    ])) {
      Ok(_) => VolumeChange::Applied,
      Err(fault) => {
        console_core_logging::warn!("could not set the volume: {fault}");
        VolumeChange::Failed
      }
    },
  )
}

fn turn_to(target: sound::VolumeTarget) -> Result<Level, Never> {
  adjustment(move |step| {
    let Ok(kind) = target.kind();
    let Ok(items) = of_kind(kind);
    let items_2: Vec<_> = items
      .iter()
      .filter(|item| target.matches(item) == Ok(sound::TargetMatch::Selected))
      .collect();
    let Ok(level) = sound::loudest(&items_2);
    let Ok(going) = apply_step(level, Step(step));

    match { ::core::primitive::bool::then_some(going == level, ()) } {
      ::core::option::Option::Some(()) => {
        return;
      }
      ::core::option::Option::None => {}
    }

    let Ok(volume) = sound::volume_argument(sound::VolumeStep {
      from: level,
      to: going,
    });

    for item in items_2 {
      match {
        ::core::primitive::bool::then_some(
          ({
            let Ok(explicit_value) = set_volume(VolumeSetting {
              kind,
              index: item.index,
              volume: &volume,
            });
            explicit_value
          }) == VolumeChange::Applied
            && matches!(target, sound::VolumeTarget::Output(_))
            && item.mute == Muted::No,
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          let Ok(()) = crate::rocker::LocalPreview::run(preview(
            &item.name,
            Muted::No,
            Some(i64::from(going)),
          ));
        }
        ::core::option::Option::None => {}
      }
    }
  })
}

fn reset_app_volumes(
  app: Option<&sound::App>,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(playing) = of_kind("sink-input");
    let default = format!("{}%", sound::DEFAULT_APP_VOLUME);

    for stream in playing.iter().filter(|stream| {
      stream.node() == Ok(sound::AudioNode::Application)
        && sound::adjusted(stream) == Ok(sound::StreamVolume::Adjusted)
        && app.is_none_or(|filter| {
          let Ok(identity) = stream.app();
          &identity == filter
        })
    }) {
      match set_volume(VolumeSetting {
        kind: "sink-input",
        index: stream.index,
        volume: &default,
      }) {
        Ok(VolumeChange::Applied | VolumeChange::Failed) => {}
      }
    }
  };

  Ok(())
}

fn set_automatic_leveling(next: Switch) -> Result<(), Never> {
  LocalPrograms::run(set_playback_switch(sound::AUTOMATIC_LEVELING, next))
}

fn set_night_mode(next: Switch) -> Result<(), Never> {
  LocalPrograms::run(set_playback_switch(sound::NIGHT_MODE, next))
}

#[must_use]
pub(super) fn set_playback_switch<Dependency: Programs>(
  setting: &str,
  next: Switch,
) -> impl Effect<(), Never, Dependency> {
  let value = match next {
    Switch::On => "true",
    Switch::Off => "false",
  };
  save_playback_setting(PlaybackSetting { setting, value })
}

pub(super) struct PlaybackSetting<'a> {
  pub setting: &'a str,
  pub value: &'a str,
}

#[must_use]
pub(super) fn save_playback_setting<Dependency: Programs>(
  setting: PlaybackSetting<'_>,
) -> impl Effect<(), Never, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut control) = Program::Wpctl.command();
    let response =
      programs.capture(control.args(["settings", "--save", setting.setting, setting.value]));

    report_leveling(setting.setting, response)
  }
}

#[must_use]
fn set_app_leveling<Dependency: Programs>(
  key: &str,
  next: Switch,
) -> impl Effect<(), Never, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut metadata) = Program::PwMetadata.command();
    let value = match next {
      Switch::On => "true",
      Switch::Off => "false",
    };
    let written = programs.capture(metadata.args([
      "-n",
      sound::APP_LEVELING,
      "0",
      key,
      value,
      "Spa:String:JSON",
    ]));

    report_leveling("app leveling", written)
  }
}

fn report_leveling(
  setting: &str,
  response: io::Result<std::process::Output>,
) -> Result<(), Never> {
  match response {
    Ok(output) => match output.status.success().then_some(()) {
      Some(()) => {}
      None => match std::str::from_utf8(&output.stderr) {
        Ok(text) => console_core_logging::warn!("could not change {setting}: {}", text.trim()),
        Err(fault) => console_core_logging::warn!(
          "could not change {setting}: {} with invalid diagnostic text ({fault})",
          output.status,
        ),
      },
    },
    Err(fault) => console_core_logging::warn!("could not change {setting}: {fault}"),
  }

  Ok(())
}

const SINKS: &str = "sinks";
const SPEAKERS: &str = "default sink";
const LEVELING: &str = "automatic leveling";
const NIGHT_MODE: &str = "night mode";

fn pactl_kept(note: &str, arguments: &[&str]) -> Result<String, Never> {
  LocalObservations::run(run_and_note(note, Program::Pactl, arguments))
}

fn sound_tab() -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(sinks) = pactl_kept(SINKS, &["-f", "json", "list", "sinks"]);
  let Ok(playing) = of_kind("sink-input");
  let Ok(speakers) = pactl_kept(SPEAKERS, &["get-default-sink"]);
  let Ok(leveling) = LocalObservations::run(run_and_note(
    LEVELING,
    Program::Wpctl,
    &["settings", sound::AUTOMATIC_LEVELING],
  ));
  let Ok(night) = LocalObservations::run(run_and_note(
    NIGHT_MODE,
    Program::Wpctl,
    &["settings", sound::NIGHT_MODE],
  ));
  sound_settings(SoundReadings {
    sinks: &sinks,
    playing: &playing,
    speakers: &speakers,
    leveling: &leveling,
    night: &night,
    playback: crate::playback::Reading::Fresh,
  })
}

fn sound_meanwhile() -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(sinks) = LocalObservations::run(last(SINKS));
  let Ok(speakers) = LocalObservations::run(last(SPEAKERS));
  let Ok(leveling) = LocalObservations::run(last(LEVELING));
  let Ok(night) = LocalObservations::run(last(NIGHT_MODE));
  sound_settings(SoundReadings {
    sinks: &sinks,
    playing: &[],
    speakers: &speakers,
    leveling: &leveling,
    night: &night,
    playback: crate::playback::Reading::Cached,
  })
}

struct SoundReadings<'a> {
  sinks: &'a str,
  playing: &'a [sound::Thing],
  speakers: &'a str,
  leveling: &'a str,
  night: &'a str,
  playback: crate::playback::Reading,
}

fn sound_settings(
  readings: SoundReadings<'_>,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let SoundReadings {
    sinks,
    playing,
    speakers,
    leveling,
    night,
    playback,
  } = readings;
  let Ok(sinks_2) = sound::read(sinks);
  let bypassed = match {
    ::core::primitive::bool::then_some(
      playing.is_empty()
        || ({
          let Ok(explicit_value) = sound::automatic_leveling(leveling);
          explicit_value
        })
        .is_none(),
      (),
    )
  } {
    ::core::option::Option::Some(()) => None,
    ::core::option::Option::None => {
      let Ok(metadata) = console_panel_user_interface::running::background(run_output(
        Program::PwMetadata,
        &["-n", sound::APP_LEVELING, "0"],
      ));

      {
        let Ok(explicit_value) = sound::bypassed_apps(&metadata);
        explicit_value
      }
    }
  };
  let controls = SoundControls {
    select: (|explicit_argument_0| {
      let Ok(explicit_value) = select_sound_output(explicit_argument_0);
      explicit_value
    }),
    mute: hush,
    volume: turn_to,
    reset: (|explicit_argument_0| {
      let Ok(explicit_value) = reset_app_volumes(explicit_argument_0);
      explicit_value
    }),
    bypassed,
    leveling: |key, next| LocalPrograms::run(set_app_leveling(key, next)),
  };
  let Ok(mut rows) = sound_rows(&sinks_2, playing, speakers, controls);

  match sound::automatic_leveling(leveling) {
    Ok(Some(now)) => {
      let Ok(row) = playback_switch("Automatic Leveling", now, set_automatic_leveling);
      rows.push(row);

      match (now, sound::automatic_leveling(night)) {
        (Switch::On, Ok(Some(night_switch))) => {
          let Ok(night_row) = playback_switch("Night Mode", night_switch, set_night_mode);
          rows.push(night_row);
        }
        (Switch::Off, _) | (Switch::On, Ok(None)) => {}
      }
    }
    Ok(None) => {}
  }

  let Ok(playback_rows) = crate::playback::rows(playback);
  rows.extend(playback_rows);

  let Ok(effects) = console_sound_effects::LocalDefaults::run(SoundEffects::current());
  let Ok(switch) = sound_effects(effects);

  rows.push(switch);

  Ok(rows)
}

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(asked) = computed(sound_tab);
  let Ok(page) = Page::new(title, asked);
  let Ok(page_2) = page.meanwhile(move || {
    let Ok(rows) = sound_meanwhile();

    rows
  });

  page_2.with_subscription(
    console_program_contract::EventGroup::Sound,
    console_events::again::playback,
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_events::again::Worth;

  #[test]
  fn the_sound_tab_refreshes_when_an_application_starts_playing() -> Result<(), &'static str> {
    let Ok(page) = page("Sound");
    let subscription = page
      .listens
      .get(&console_program_contract::EventGroup::Sound)
      .ok_or("the Sound tab has no subscription")?;
    assert_eq!(
      subscription("Event 'new' on sink-input #74"),
      Ok(Worth::Querying)
    );

    Ok(())
  }
}
