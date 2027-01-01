use crate::preferences::{BOOLEAN, Leveling, Preference};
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
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_schema::Codec;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program, Programs};
use console_media_sound_effects::SoundEffects;
use console_panel_user_interface::before::{LocalObservations, keep, last, query};
use console_panel_user_interface::page::{Handler, Level};
use console_panel_user_interface::running::run_output;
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

fn save<S>(setting: Preference<S>, next: S::Value) -> Result<(), Never>
where
  S: Codec<Encoded = str>,
  S::Error: std::fmt::Debug,
{
  match LocalPrograms::run(setting.save(next)) {
    Ok(()) => {}
    Err(fault) => {
      let Ok(key) = setting.key();
      console_core_logging::warn!("could not change {key}: {fault}");
    }
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn set_app_leveling<Dependency: Programs>(
  key: &str,
  next: Switch,
) -> impl Effect<(), Never, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut metadata) = Program::PwMetadata.command();
    let value = match BOOLEAN.spelling(&next) {
      Ok(value) => value,
      Err(fault) => {
        console_core_logging::warn!("could not encode app leveling: {fault:?}");
        return Ok(());
      }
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

fn observed<S>(reading: Reading, setting: Preference<S>) -> Result<Option<S::Value>, Never>
where
  S: Codec<Encoded = str>,
  S::Error: std::fmt::Debug,
{
  let Ok(key) = setting.key();
  let report = match reading {
    Reading::Cached => {
      let Ok(previous) = LocalObservations::run(last(key));
      previous
    }
    Reading::Fresh => match LocalObservations::run(query(Program::Wpctl, &["settings", key])) {
      Ok(report) => report,
      Err(_unavailable) => return Ok(None),
    },
  };
  let value = match setting.reported(&report) {
    Ok(value) => value,
    Err(_missing) if report.is_empty() => return Ok(None),
    Err(fault) => {
      console_core_logging::warn!("could not read playback preference: {fault}");
      return Ok(None);
    }
  };

  match reading {
    Reading::Fresh => {
      let Ok(()) = LocalObservations::run(keep(key, report.as_bytes()));
    }
    Reading::Cached => {}
  }

  Ok(Some(value))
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

impl crate::MicrophoneSettings for Linux {
  type Inputs = LinuxInputs;

  fn microphones(reading: Reading) -> Result<LinuxInputs, Never> {
    Ok(LinuxInputs(reading))
  }
}

impl Sound for Linux {
  fn changed(line: &str) -> Result<console_device_events_client::again::Worth, Never> {
    console_device_events_client::again::mixer(line)
  }

  fn effects() -> Result<SoundEffects, Never> {
    console_media_sound_effects::LocalDefaults::run(SoundEffects::current())
  }

  fn set_effects(next: SoundEffects) -> Result<(), Never> {
    console_media_sound_effects::LocalDefaults::run(next.choose())
  }

  fn automatic_leveling(next: Switch) -> Result<(), Never> {
    let Ok(setting) = Leveling::Automatic.preference();
    save(setting, next)
  }

  fn night_mode(next: Switch) -> Result<(), Never> {
    let Ok(setting) = Leveling::Night.preference();
    save(setting, next)
  }

  fn output_leveling(reading: Reading) -> Result<Option<Switch>, Never> {
    let Ok(setting) = Leveling::Output.preference();
    observed(reading, setting)
  }

  fn set_output_leveling(next: Switch) -> Result<(), Never> {
    let Ok(setting) = Leveling::Output.preference();
    save(setting, next)
  }

  fn gain(reading: Reading, band: Band) -> Result<Option<i32>, Never> {
    let Ok(setting) = band.preference();
    observed(reading, setting)
  }

  fn set_gain(band: Band, value: i32) -> Result<(), Never> {
    let Ok(setting) = band.preference();
    save(setting, value)
  }

  fn playback(reading: Reading) -> Result<Playback, Never> {
    let Ok((freshness, (outputs, selected))) =
      reading.snapshot("audio outputs", current_outputs, cached_outputs);
    let Ok(playing) = playing_now(freshness);
    let Ok(settings) = settings_for(freshness);
    let Ok(automatic) = Leveling::Automatic.preference();
    let Ok(night_mode) = Leveling::Night.preference();
    let Ok(leveling) = observed(settings, automatic);
    let Ok(night) = observed(settings, night_mode);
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
