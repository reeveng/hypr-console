use crate::playback::{MAX_GAIN, MIN_GAIN};
use crate::preview::{Preview, VolumeChange};
use crate::rocker;
use crate::rocker::sound_server;
use crate::sound;
use crate::sound::{VolumeStep, volume_argument};
use crate::{Band, Playback, Sound, rows::SoundControls};
use console_application_settings_controls::level::{Muted, Step};
use console_application_settings_controls::rows::adjustment;
use console_application_settings_controls::{Freshness, Linux, Reading};
use console_core_audio_stream_contract::microphone::{Change, Input, Inputs, Microphones, Mute};
use console_core_controls::Switch;
use console_core_effect::portable::Effect;
use console_core_external_programs::{LocalPrograms, Program, Programs};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_panel_user_interface::before::{LocalObservations, keep, last, query};
use console_panel_user_interface::page::{Handler, Level};
use console_panel_user_interface::running::run_output;
use console_sound_effects::SoundEffects;
use std::io;

fn pactl(arguments: &[&str]) -> Result<String, Never> {
  console_panel_user_interface::running::background(run_output(Program::Pactl, arguments))
}

fn of_kind(kind: &str) -> Result<Vec<sound::Thing>, Never> {
  match LocalObservations::run(query(
    Program::Pactl,
    &["-f", "json", "list", &format!("{kind}s")],
  )) {
    Ok(report) => sound::read(&report),
    Err(fault) => {
      console_core_logging::warn!("could not read audio {kind}s: {fault}");
      Ok(Vec::new())
    }
  }
}

fn hush(target: sound::VolumeTarget) -> Result<Handler, Never> {
  Handler::and_stay(move |showing| {
    let Ok(kind) = target.kind();
    let Ok(items) = of_kind(kind);
    let items_2: Vec<_> = items
      .iter()
      .reject(|item| target.matches(item) != Ok(sound::TargetMatch::Selected))
      .collect();
    let mute = match Muted::from(items_2.iter().all(|item| item.mute == Muted::Yes)) {
      Muted::Yes => "0",
      Muted::No => "1",
    };

    for item in items_2 {
      let Ok(_) = pactl(&[&format!("set-{kind}-mute"), &item.index.to_string(), mute]);
    }

    showing.refresh();
  })
}

fn select_sound_output(name: &str) -> core::result::Result<(), console_core_never::Never> {
  match crate::rocker::LocalPrograms::run(sound_server(&["set-default-sink", name])) {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("could not select the audio output: {fault}"),
  };

  Ok(())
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
      .reject(|item| target.matches(item) != Ok(sound::TargetMatch::Selected))
      .collect();
    let Ok(level) = sound::loudest(&items_2);
    let Ok(change) = VolumeStep::adjust(level, Step(step));
    let adjustment = match change {
      Some(adjustment) => adjustment,
      None => return,
    };
    let Ok(volume) = volume_argument(adjustment);

    for item in items_2 {
      let Ok(result) = set_volume(VolumeSetting {
        kind,
        index: item.index,
        volume: &volume,
      });

      let Ok(plan) = Preview::slider(result, &target, item, adjustment.to);
      let Ok(()) = rocker::LocalPreview::run(plan.play());
    }
  })
}

fn adjusted_stream(
  stream: &sound::Thing,
  app: Option<&sound::App>,
) -> Result<Option<i64>, Never> {
  let Ok(node) = stream.node();

  match node {
    sound::AudioNode::Internal => return Ok(None),
    sound::AudioNode::Application => {}
  }

  let Ok(volume) = sound::adjusted(stream);
  Ok(match (volume, app) {
    (sound::StreamVolume::Default, _) => None,
    (sound::StreamVolume::Adjusted, None) => Some(stream.index),
    (sound::StreamVolume::Adjusted, Some(requested)) => {
      let Ok(identity) = stream.app();
      (&identity == requested).then_some(stream.index)
    }
  })
}

fn reset_app_volumes(
  app: Option<&sound::App>,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(playing) = of_kind("sink-input");
  let default = format!("{}%", sound::DEFAULT_APP_VOLUME);

  for stream in &playing {
    let Ok(target) = adjusted_stream(stream, app);

    for index in target.into_iter() {
      let Ok(_change) = set_volume(VolumeSetting {
        kind: "sink-input",
        index,
        volume: &default,
      });
    }
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn set_playback_switch<Dependency: Programs>(
  setting: &str,
  next: Switch,
) -> impl Effect<(), Never, Dependency> {
  let value = match next {
    Switch::On => "true",
    Switch::Off => "false",
  };
  save_playback_setting(PlaybackSetting { setting, value })
}

struct PlaybackSetting<'a> {
  pub setting: &'a str,
  pub value: &'a str,
}

#[must_use = "this effect does nothing until it is run"]
fn save_playback_setting<Dependency: Programs>(
  setting: PlaybackSetting<'_>,
) -> impl Effect<(), Never, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut control) = Program::Wpctl.command();
    let response =
      programs.capture(control.args(["settings", "--save", setting.setting, setting.value]));

    report_leveling(setting.setting, response)
  }
}

#[must_use = "this effect does nothing until it is run"]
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
    Ok(output) => {
      let Ok(()) = report_output(setting, &output);
    }
    Err(fault) => console_core_logging::warn!("could not change {setting}: {fault}"),
  }

  Ok(())
}

fn report_output(setting: &str, output: &std::process::Output) -> Result<(), Never> {
  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      let Ok(()) = report_diagnostic(setting, output);
    }
  }

  Ok(())
}

fn report_diagnostic(setting: &str, output: &std::process::Output) -> Result<(), Never> {
  match std::str::from_utf8(&output.stderr) {
    Ok(text) => console_core_logging::warn!("could not change {setting}: {}", text.trim()),
    Err(fault) => console_core_logging::warn!(
      "could not change {setting}: {} with invalid diagnostic text ({fault})",
      output.status,
    ),
  }

  Ok(())
}

const SINKS: &str = "sinks";

const SPEAKERS: &str = "default sink";

const SOURCES: &str = "sources";

const MICROPHONE: &str = "default source";

fn current_outputs() -> io::Result<(Vec<sound::Thing>, String)> {
  let sinks = LocalObservations::run(query(Program::Pactl, &["-f", "json", "list", "sinks"]))?;
  let outputs = sound::decode(&sinks)?;
  let selected = match outputs.as_slice() {
    [] => String::new(),
    [_, ..] => LocalObservations::run(query(Program::Pactl, &["get-default-sink"]))?,
  };
  let Ok(((), ())) = LocalObservations::run(
    keep(SINKS, sinks.as_bytes()).zip(keep(SPEAKERS, selected.as_bytes())),
  );

  Ok((outputs, selected))
}

fn cached_outputs() -> Result<(Vec<sound::Thing>, String), Never> {
  let Ok((sinks, selected)) = LocalObservations::run(last(SINKS).zip(last(SPEAKERS)));
  let Ok(outputs) = match sinks.as_str() {
    "" => Ok(Vec::new()),
    report => sound::read(report),
  };

  Ok((outputs, selected))
}

const OUTPUT_LEVELING: &str = "console.balanced-playback.output-leveling";

fn gain(report: &str) -> Result<Option<i32>, Never> {
  let present = match report
    .strip_prefix("Value: ")
    .and_then(|value| value.split_whitespace().next())
  {
    Some(value) => value,
    None => return Ok(None),
  };

  let value = match present.parse::<i32>() {
    Ok(value) => value,
    Err(fault) => {
      console_core_logging::warn!("could not read equalizer gain {present:?}: {fault}");
      return Ok(None);
    }
  };

  Ok((MIN_GAIN..=MAX_GAIN).contains(&value).then_some(value))
}

fn key(band: Band) -> Result<&'static str, Never> {
  Ok(match band {
    Band::Bass => "console.balanced-playback.bass",
    Band::Midrange => "console.balanced-playback.mid",
    Band::Treble => "console.balanced-playback.treble",
  })
}

enum GainReport {
  Missing,
  Read(String),
}

fn gain_report(reading: Reading, key: &str) -> Result<GainReport, Never> {
  Ok(match reading {
    Reading::Cached => {
      let Ok(previous) = LocalObservations::run(last(key));

      GainReport::Read(previous)
    }
    Reading::Fresh => match LocalObservations::run(query(Program::Wpctl, &["settings", key])) {
      Ok(value) => GainReport::Read(value),
      Err(_unavailable) => GainReport::Missing,
    },
  })
}

fn remembered_gain(
  reading: Reading,
  key: &str,
  report: GainReport,
) -> Result<Option<i32>, Never> {
  let text = match report {
    GainReport::Missing => return Ok(None),
    GainReport::Read(text) => text,
  };
  let Ok(value) = gain(&text);

  match (reading, value) {
    (Reading::Fresh, Some(_)) => {
      let Ok(()) = LocalObservations::run(keep(key, text.as_bytes()));
    }
    (Reading::Fresh, None) | (Reading::Cached, _) => {}
  }

  Ok(value)
}

fn playing_now(freshness: Freshness) -> Result<Vec<sound::Thing>, Never> {
  match freshness {
    Freshness::Current => of_kind("sink-input"),
    Freshness::Preview | Freshness::Unavailable => Ok(Vec::new()),
  }
}

fn settings_for(freshness: Freshness) -> Result<Reading, Never> {
  Ok(match freshness {
    Freshness::Current => Reading::Fresh,
    Freshness::Preview | Freshness::Unavailable => Reading::Cached,
  })
}

fn bypassed_now(
  playing: &[sound::Thing],
  leveling: Option<Switch>,
) -> Result<Option<std::collections::BTreeSet<String>>, Never> {
  Ok(match (playing, leveling) {
    ([], _) | (_, None) => None,
    ([_, ..], Some(Switch::On | Switch::Off)) => {
      let Ok(found) = bypassed_metadata();

      found
    }
  })
}

fn bypassed_metadata() -> Result<Option<std::collections::BTreeSet<String>>, Never> {
  match LocalObservations::run(query(
    Program::PwMetadata,
    &["-n", sound::APP_LEVELING, "0"],
  )) {
    Ok(metadata) => sound::bypassed_apps(&metadata),
    Err(_unavailable) => Ok(None),
  }
}

fn setting(reading: Reading, key: &str) -> Result<String, Never> {
  match reading {
    Reading::Fresh => match LocalObservations::run(query(Program::Wpctl, &["settings", key])) {
      Ok(value) => {
        let Ok(()) = LocalObservations::run(keep(key, value.as_bytes()));
        Ok(value)
      }
      Err(_unavailable) => Ok(String::new()),
    },
    Reading::Cached => LocalObservations::run(last(key)),
  }
}

impl crate::MicrophoneSettings for Linux {
  type Inputs = LinuxInputs;

  fn microphones(reading: Reading) -> Result<LinuxInputs, Never> {
    Ok(LinuxInputs(reading))
  }
}

impl Sound for Linux {
  fn changed(line: &str) -> Result<console_events_client::again::Worth, Never> {
    console_events_client::again::mixer(line)
  }

  fn effects() -> Result<SoundEffects, Never> {
    console_sound_effects::LocalDefaults::run(SoundEffects::current())
  }

  fn set_effects(next: SoundEffects) -> Result<(), Never> {
    console_sound_effects::LocalDefaults::run(next.choose())
  }

  fn automatic_leveling(next: Switch) -> Result<(), Never> {
    LocalPrograms::run(set_playback_switch(sound::AUTOMATIC_LEVELING, next))
  }

  fn night_mode(next: Switch) -> Result<(), Never> {
    LocalPrograms::run(set_playback_switch(sound::NIGHT_MODE, next))
  }

  fn output_leveling(reading: Reading) -> Result<Option<Switch>, Never> {
    let Ok(report) = setting(reading, OUTPUT_LEVELING);
    sound::automatic_leveling(&report)
  }

  fn set_output_leveling(next: Switch) -> Result<(), Never> {
    LocalPrograms::run(set_playback_switch(OUTPUT_LEVELING, next))
  }

  fn gain(reading: Reading, band: Band) -> Result<Option<i32>, Never> {
    let Ok(key) = key(band);
    let Ok(report) = gain_report(reading, key);

    remembered_gain(reading, key, report)
  }

  fn set_gain(band: Band, value: i32) -> Result<(), Never> {
    let Ok(setting) = key(band);
    let numeric_json = format!(" {value}");
    LocalPrograms::run(save_playback_setting(PlaybackSetting {
      setting,
      value: &numeric_json,
    }))
  }

  fn playback(reading: Reading) -> Result<Playback, Never> {
    let Ok((freshness, (outputs, selected))) =
      reading.snapshot("audio outputs", current_outputs, cached_outputs);
    let Ok(playing) = playing_now(freshness);
    let Ok(settings) = settings_for(freshness);
    let Ok(report) = setting(settings, sound::AUTOMATIC_LEVELING);
    let Ok(leveling) = sound::automatic_leveling(&report);
    let Ok(mode) = setting(settings, sound::NIGHT_MODE);
    let Ok(night) = sound::automatic_leveling(&mode);
    let Ok(bypassed) = bypassed_now(&playing, leveling);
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

    Ok(Playback {
      freshness,
      outputs,
      playing,
      selected,
      controls,
      leveling,
      night,
    })
  }
}

fn fresh_inputs() -> io::Result<Inputs> {
  let (report, default) = LocalObservations::run(
    query(Program::Pactl, &["-f", "json", "list", "sources"])
      .zip(query(Program::Pactl, &["get-default-source"])),
  )?;
  let devices = sound::decode(&report)?;
  let Ok(((), ())) = LocalObservations::run(
    keep(SOURCES, report.as_bytes()).zip(keep(MICROPHONE, default.as_bytes())),
  );
  let Ok(inputs) = input_devices(&devices, &default);

  Ok(inputs)
}

fn cached_inputs() -> io::Result<Inputs> {
  let Ok((report, default)) = LocalObservations::run(last(SOURCES).zip(last(MICROPHONE)));
  let devices = cached_devices(&report)?;
  let Ok(inputs) = input_devices(&devices, &default);

  Ok(inputs)
}

fn cached_devices(report: &str) -> io::Result<Vec<sound::Thing>> {
  match report {
    "" => Ok(Vec::new()),
    cached => sound::decode(cached),
  }
}

fn reported_level(report: String) -> io::Result<i32> {
  let Ok(percent) = rocker::level(&report);
  let Ok(value) = rocker::value(percent);
  let level = value.ok_or(io::ErrorKind::InvalidData)?;

  i32::try_from(level).map_err(io::Error::other)
}

pub struct LinuxInputs(pub Reading);

impl Microphones for LinuxInputs {
  type Error = io::Error;

  fn inputs(&mut self) -> io::Result<Inputs> {
    match self.0 {
      Reading::Fresh => fresh_inputs(),
      Reading::Cached => cached_inputs(),
    }
  }

  fn level(&mut self, device: &str) -> io::Result<i32> {
    let report = LocalObservations::run(query(Program::Pactl, &["get-source-volume", device]))?;
    reported_level(report)
  }

  fn change(&mut self, device: &str, change: Change) -> io::Result<()> {
    let volume = match change {
      Change::Select => {
        return LocalPrograms::run(sound_server(&["set-default-source", device])).map(|_| ());
      }
      Change::SetMute(mute) => {
        let value = match mute {
          Mute::Muted => "1",
          Mute::Live => "0",
        };
        return LocalPrograms::run(sound_server(&["set-source-mute", device, value])).map(|_| ());
      }
      Change::SetVolume { from, to } => {
        let Ok(value) = volume_argument(VolumeStep { from, to });
        value
      }
    };
    LocalPrograms::run(sound_server(&["set-source-volume", device, &volume])).map(|_| ())
  }
}

pub(super) fn input_devices(sources: &[sound::Thing], default: &str) -> Result<Inputs, Never> {
  let Ok(available) = sound::microphones(sources);
  let devices: Vec<_> = available
    .map(|source| {
      let Ok(label) = source.device_name("Microphone");
      let Ok(percent) = source.level();
      let mute = match source.mute {
        Muted::Yes => Mute::Muted,
        Muted::No => Mute::Live,
      };
      Input {
        id: source.name.clone(),
        label,
        percent,
        mute,
      }
    })
    .collect();
  let selected = devices
    .iter()
    .find(|source| source.id == default.trim())
    .map(|source| source.id.clone());

  Ok(Inputs { devices, selected })
}
