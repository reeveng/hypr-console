//! Volume, outputs, microphones and playback processing as a request.
//!
//! The rocker still steps. This is the rest of what the Sound tab can change,
//! as words a command can take and an effect that carries them out.

use std::io;

use console_application_settings_controls::level::Muted;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_core_controls::Switch;
use console_core_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_core_words::Words;
use console_sound_effects::SoundEffects;

use crate::Band;
use crate::playback::{MAX_GAIN, MIN_GAIN};
use crate::rocker::{self, sound_server};
use crate::sound::{self, VolumeStep, volume_argument};
pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-volume",
  about: "the volume of this machine, and what the Sound tab can change",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Asked {
  #[words(word = "up", about = "louder, and unsilenced")]
  Up,
  #[words(word = "down", about = "quieter")]
  Down,
  #[words(word = "mute", about = "silence it, or stop silencing it")]
  Mute,
  #[words(word = "mic-mute", about = "mute or unmute the default microphone")]
  MicMute,
  #[words(word = "get", about = "how loud the default output is")]
  Get,
  #[words(word = "set", about = "put the default output at PERCENT")]
  Set,
  #[words(word = "outputs", about = "the outputs this machine can play through")]
  Outputs,
  #[words(word = "output", about = "play through NAME")]
  Output,
  #[words(word = "microphone", about = "the default microphone, or put it at PERCENT")]
  Microphone,
  #[words(word = "apps", about = "each application that is playing")]
  Apps,
  #[words(word = "app", about = "one application, or put it at PERCENT")]
  App,
  #[words(word = "equalizer", about = "bass, midrange and treble, or set BAND DB")]
  Equalizer,
  #[words(word = "leveling", about = "automatic leveling, or turn it on or off")]
  Leveling,
  #[words(word = "night", about = "night mode, or turn it on or off")]
  Night,
  #[words(word = "effects", about = "sound effects, or turn them on or off")]
  Effects,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
  Rocker(rocker::ButtonPress),
  Get,
  Set(i32),
  Outputs,
  Output(String),
  Microphone,
  MicrophoneSet(i32),
  MicrophoneMute,
  Apps,
  App(String),
  AppSet { name: String, percent: i32 },
  Equalizer,
  EqualizerSet { band: Band, gain: i32 },
  Leveling,
  LevelingSet(Switch),
  Night,
  NightSet(Switch),
  Effects,
  EffectsSet(SoundEffects),
}

pub fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = read_with::<Asked, String>(&COMMAND, words)?;
  let asked = line.require_subcommand()?;
  let Ok(operands) = line.operands();

  match asked {
    Asked::Up => line.exactly([]).map(|[]| Request::Rocker(rocker::ButtonPress::Up)),
    Asked::Down => line.exactly([]).map(|[]| Request::Rocker(rocker::ButtonPress::Down)),
    Asked::Mute => line.exactly([]).map(|[]| Request::Rocker(rocker::ButtonPress::Mute)),
    Asked::MicMute => line.exactly([]).map(|[]| Request::Rocker(rocker::ButtonPress::MicMute)),
    Asked::Get => line.exactly([]).map(|[]| Request::Get),
    Asked::Set => {
      let [value] = line.exactly(["PERCENT"])?;

      line.validate(parsed_percent(value)).map(Request::Set)
    }
    Asked::Outputs => line.exactly([]).map(|[]| Request::Outputs),
    Asked::Output => line.exactly(["NAME"]).map(|[name]| Request::Output(name.clone())),
    Asked::Microphone => line.validate(microphone_request(operands)),
    Asked::Apps => line.exactly([]).map(|[]| Request::Apps),
    Asked::App => line.validate(app_request(operands)),
    Asked::Equalizer => line.validate(equalizer_request(operands)),
    Asked::Leveling => line.validate(switch(operands, Request::Leveling, Request::LevelingSet)),
    Asked::Night => line.validate(switch(operands, Request::Night, Request::NightSet)),
    Asked::Effects => line.validate(effects(operands)),
  }
}

fn microphone_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Microphone),
    [percent] => parsed_percent(percent).map(Request::MicrophoneSet),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn app_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [name] => Ok(Request::App(name.clone())),
    [name, percent] => {
      let volume = parsed_percent(percent)?;
      Ok(Request::AppSet {
        name: name.clone(),
        percent: volume,
      })
    }
    [] => Err(Reason::MissingOperands(vec!["NAME"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn equalizer_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Equalizer),
    [band, gain] => {
      let target = parsed_band(band)?;
      let level = parsed_gain(gain)?;
      Ok(Request::EqualizerSet {
        band: target,
        gain: level,
      })
    }
    [_] => Err(Reason::MissingOperands(vec!["DB"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn switch(
  operands: &[String],
  reading: Request,
  write: fn(Switch) -> Request,
) -> Result<Request, Reason> {
  match operands {
    [] => Ok(reading),
    [word] => parsed_switch(word).map(write),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn effects(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [] => Ok(Request::Effects),
    [word] => parsed_effects(word).map(Request::EffectsSet),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn parsed_percent(said: &str) -> Result<i32, Reason> {
  let value = match said.parse::<i32>() {
    Ok(value) => value,
    Err(_not_a_number) => {
      return Operand("PERCENT").invalid(said);
    }
  };

  match value {
    0..=100 => Ok(value),
    _outside => Operand("PERCENT").invalid(said),
  }
}

fn parsed_gain(said: &str) -> Result<i32, Reason> {
  let value = match said.parse::<i32>() {
    Ok(value) => value,
    Err(_not_a_number) => {
      return Operand("DB").invalid(said);
    }
  };

  match value {
    MIN_GAIN..=MAX_GAIN => Ok(value),
    _outside => Operand("DB").invalid(said),
  }
}

fn parsed_band(said: &str) -> Result<Band, Reason> {
  match said {
    "bass" => Ok(Band::Bass),
    "midrange" => Ok(Band::Midrange),
    "treble" => Ok(Band::Treble),
    _unknown => Operand("BAND").invalid(said),
  }
}

fn parsed_switch(said: &str) -> Result<Switch, Reason> {
  match said {
    "on" => Ok(Switch::On),
    "off" => Ok(Switch::Off),
    _unknown => Operand("on or off").invalid(said),
  }
}

fn parsed_effects(said: &str) -> Result<SoundEffects, Reason> {
  match said {
    "on" => Ok(SoundEffects::On),
    "off" => Ok(SoundEffects::Off),
    _unknown => Operand("on or off").invalid(said),
  }
}

pub fn carry(request: &Request) -> io::Result<Vec<String>> {
  match request {
    Request::Rocker(_) => Ok(Vec::new()),
    Request::Get => get_output(),
    Request::Set(percent) => set_output(*percent),
    Request::Outputs => list_outputs(),
    Request::Output(name) => choose_output(name),
    Request::Microphone => get_microphone(),
    Request::MicrophoneSet(percent) => set_microphone(*percent),
    Request::MicrophoneMute => mute_microphone(),
    Request::Apps => list_apps(),
    Request::App(name) => get_app(name),
    Request::AppSet { name, percent } => set_app(name, *percent),
    Request::Equalizer => get_equalizer(),
    Request::EqualizerSet { band, gain } => set_equalizer(*band, *gain),
    Request::Leveling => get_switch(sound::AUTOMATIC_LEVELING),
    Request::LevelingSet(next) => set_switch(sound::AUTOMATIC_LEVELING, *next),
    Request::Night => get_switch(sound::NIGHT_MODE),
    Request::NightSet(next) => set_switch(sound::NIGHT_MODE, *next),
    Request::Effects => get_effects(),
    Request::EffectsSet(next) => set_effects(*next),
  }
}

fn asked(arguments: &[&str]) -> io::Result<String> {
  rocker::LocalPrograms::run(sound_server(arguments))
}

fn default_sink() -> io::Result<String> {
  let said = asked(&["get-default-sink"])?;
  let device = said.trim();

  match device.len() {
    0 => Err(io::Error::other("pactl reported no default output")),
    1.. => Ok(device.to_string()),
  }
}

fn default_source() -> io::Result<String> {
  let said = asked(&["get-default-source"])?;
  let device = said.trim();

  match device.len() {
    0 => Err(io::Error::other("pactl reported no default microphone")),
    1.. => Ok(device.to_string()),
  }
}

fn percent_of(said: &str) -> io::Result<i32> {
  let Ok(level) = rocker::level(said);
  let Ok(value) = rocker::value(level);

  match value {
    Some(amount) => i32::try_from(amount).map_err(io::Error::other),
    None => Err(io::Error::other("pactl reported no volume")),
  }
}

fn get_output() -> io::Result<Vec<String>> {
  let device = default_sink()?;
  let volume = asked(&["get-sink-volume", &device])?;
  let mute = asked(&["get-sink-mute", &device])?;
  let Ok(muted) = rocker::muted(&mute);
  let level = percent_of(&volume)?;

  let Ok(word) = muted_word(muted);

  Ok(vec![format!("{level}"), word.to_string()])
}

fn set_output(percent: i32) -> io::Result<Vec<String>> {
  let device = default_sink()?;
  let current = {
    let volume = asked(&["get-sink-volume", &device])?;
    percent_of(&volume)?
  };
  let Ok(argument) = volume_argument(VolumeStep {
    from: current,
    to: percent,
  });
  let _reply = asked(&["set-sink-volume", &device, &argument])?;

  get_output()
}

fn list_outputs() -> io::Result<Vec<String>> {
  let report = asked(&["-f", "json", "list", "sinks"])?;
  let Ok(sinks) = sound::read(&report);
  let Ok(available) = sound::outputs(&sinks);
  let selected = default_sink()?;
  let mut lines = Vec::new();

  for sink in available {
    let Ok(label) = sink.output_name();
    let mark = match Chosen::from(sink.name == selected) {
      Chosen::Current => "current",
      Chosen::Available => "available",
    };
    lines.push(format!("{}\t{label}\t{mark}", sink.name));
  }

  Ok(lines)
}

fn choose_output(name: &str) -> io::Result<Vec<String>> {
  let report = asked(&["-f", "json", "list", "sinks"])?;
  let Ok(sinks) = sound::read(&report);
  let Ok(available) = sound::outputs(&sinks);
  let found = available.into_iter().find(|sink| {
    let Ok(label) = sink.output_name();

    sink.name == name || label == name
  });
  let sink = found.ok_or_else(|| io::Error::other(format!("no output called {name}")))?;
  let chosen = sink.name.clone();
  let _reply = asked(&["set-default-sink", &chosen])?;

  Ok(vec![chosen])
}

fn get_microphone() -> io::Result<Vec<String>> {
  let device = default_source()?;
  let volume = asked(&["get-source-volume", &device])?;
  let mute = asked(&["get-source-mute", &device])?;
  let Ok(muted) = rocker::muted(&mute);
  let level = percent_of(&volume)?;

  let Ok(word) = muted_word(muted);

  Ok(vec![format!("{level}"), word.to_string()])
}

fn set_microphone(percent: i32) -> io::Result<Vec<String>> {
  let device = default_source()?;
  let current = {
    let volume = asked(&["get-source-volume", &device])?;
    percent_of(&volume)?
  };
  let Ok(argument) = volume_argument(VolumeStep {
    from: current,
    to: percent,
  });
  let _reply = asked(&["set-source-volume", &device, &argument])?;

  get_microphone()
}

fn mute_microphone() -> io::Result<Vec<String>> {
  let device = default_source()?;
  let _reply = asked(&["set-source-mute", &device, "toggle"])?;

  get_microphone()
}

fn playing() -> io::Result<Vec<sound::Thing>> {
  let report = asked(&["-f", "json", "list", "sink-inputs"])?;
  let Ok(streams) = sound::read(&report);

  Ok(streams)
}

fn list_apps() -> io::Result<Vec<String>> {
  let streams = playing()?;
  let Ok(apps) = sound::applications(&streams);
  let mut lines = Vec::new();

  for members in apps.values() {
    let first = match members.first() {
      Some(first) => first,
      None => continue,
    };
    let Ok(name) = first.display_name();
    let Ok(level) = first.level();
    lines.push(format!("{name}\t{level}"));
  }

  Ok(lines)
}

fn streams_named<'a>(
  streams: &'a [sound::Thing],
  name: &str,
) -> io::Result<Vec<&'a sound::Thing>> {
  let Ok(apps) = sound::applications(streams);
  let found = apps.into_iter().find(|(_app, members)| {
    members.first().is_some_and(|stream| {
      let Ok(said) = stream.display_name();

      said == name
    })
  });

  match found {
    Some((_app, members)) => Ok(members),
    None => Err(io::Error::other(format!("nothing playing called {name}"))),
  }
}

fn get_app(name: &str) -> io::Result<Vec<String>> {
  let streams = playing()?;
  let members = streams_named(&streams, name)?;
  let first = members
    .first()
    .ok_or_else(|| io::Error::other(format!("nothing playing called {name}")))?;
  let Ok(level) = first.level();

  Ok(vec![format!("{level}")])
}

fn set_app(name: &str, percent: i32) -> io::Result<Vec<String>> {
  let streams = playing()?;
  let members = streams_named(&streams, name)?;

  for stream in members {
    let Ok(current) = stream.level();
    let Ok(argument) = volume_argument(VolumeStep {
      from: current,
      to: percent,
    });
    let index = stream.index.to_string();
    let _reply = asked(&["set-sink-input-volume", &index, &argument])?;
  }

  get_app(name)
}

fn band_key(band: Band) -> Result<&'static str, Never> {
  Ok(match band {
    Band::Bass => "console.balanced-playback.bass",
    Band::Midrange => "console.balanced-playback.mid",
    Band::Treble => "console.balanced-playback.treble",
  })
}

enum Chosen {
  Current,
  Available,
}

impl From<bool> for Chosen {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Current,
      false => Self::Available,
    }
  }
}

fn wpctl(arguments: &[&str]) -> io::Result<String> {
  output(Program::Wpctl, arguments)
}

fn output(program: Program, arguments: &[&str]) -> io::Result<String> {
  let Ok(mut command) = program.command();
  command.args(arguments);
  let said = LocalPrograms::run(capture(command))?;

  Ok(said)
}

#[must_use = "this effect does nothing until it is run"]
fn capture<Dependency: Programs>(
  mut command: std::process::Command,
) -> impl console_core_external_programs::Effect<String, io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let output = programs.capture(&mut command)?;

    match output.status.code() {
      Some(0) => String::from_utf8(output.stdout).map_err(io::Error::other),
      Some(_) | None => {
        let diagnostic = String::from_utf8(output.stderr).map_err(io::Error::other)?;

        Err(io::Error::other(diagnostic))
      }
    }
  }
}

fn gain_of(report: &str) -> io::Result<i32> {
  let present = report
    .strip_prefix("Value: ")
    .and_then(|value| value.split_whitespace().next())
    .ok_or_else(|| io::Error::other("wpctl reported no equalizer gain"))?;

  present.parse::<i32>().map_err(io::Error::other)
}

fn get_equalizer() -> io::Result<Vec<String>> {
  let mut lines = Vec::new();

  for band in [Band::Bass, Band::Midrange, Band::Treble] {
    let line = equalizer_line(band)?;
    lines.push(line);
  }

  Ok(lines)
}

fn equalizer_line(band: Band) -> io::Result<String> {
  let Ok(key) = band_key(band);
  let report = wpctl(&["settings", key])?;
  let gain = gain_of(&report)?;
  let Ok(word) = band_word(band);

  Ok(format!("{word}\t{gain}"))
}

fn band_word(band: Band) -> Result<&'static str, Never> {
  Ok(match band {
    Band::Bass => "bass",
    Band::Midrange => "midrange",
    Band::Treble => "treble",
  })
}

fn set_equalizer(band: Band, gain: i32) -> io::Result<Vec<String>> {
  let value = format!(" {gain}");
  let Ok(key) = band_key(band);
  let _reply = wpctl(&["settings", "--save", key, &value])?;

  get_equalizer()
}

fn switch_of(report: &str) -> io::Result<Switch> {
  let Ok(found) = sound::automatic_leveling(report);

  found.ok_or_else(|| io::Error::other("wpctl reported no switch"))
}

fn get_switch(key: &str) -> io::Result<Vec<String>> {
  let report = wpctl(&["settings", key])?;
  let switch = switch_of(&report)?;

  let Ok(word) = switch_word(switch);

  Ok(vec![word.to_string()])
}

fn set_switch(key: &str, next: Switch) -> io::Result<Vec<String>> {
  let value = match next {
    Switch::On => "true",
    Switch::Off => "false",
  };
  let _reply = wpctl(&["settings", "--save", key, value])?;

  get_switch(key)
}

fn get_effects() -> io::Result<Vec<String>> {
  let Ok(effects) = console_sound_effects::LocalDefaults::run(SoundEffects::current());

  let Ok(word) = effects_word(effects);

  Ok(vec![word.to_string()])
}

fn set_effects(next: SoundEffects) -> io::Result<Vec<String>> {
  let Ok(()) = console_sound_effects::LocalDefaults::run(next.choose());

  get_effects()
}

fn muted_word(muted: Muted) -> Result<&'static str, Never> {
  Ok(match muted {
    Muted::Yes => "muted",
    Muted::No => "live",
  })
}

fn switch_word(switch: Switch) -> Result<&'static str, Never> {
  Ok(match switch {
    Switch::On => "on",
    Switch::Off => "off",
  })
}

fn effects_word(effects: SoundEffects) -> Result<&'static str, Never> {
  Ok(match effects {
    SoundEffects::On => "on",
    SoundEffects::Off => "off",
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_rocker_words_still_ask_for_the_rocker() -> Result<(), ValidationError> {
    let up = request(&["up".to_string()])?;
    assert_eq!(up, Request::Rocker(rocker::ButtonPress::Up));
    let get = request(&["get".to_string()])?;
    assert_eq!(get, Request::Get);
    let set = request(&["set".to_string(), "40".to_string()])?;
    assert_eq!(set, Request::Set(40));
    let equalizer = request(&[
      "equalizer".to_string(),
      "bass".to_string(),
      "2".to_string(),
    ])?;
    assert_eq!(
      equalizer,
      Request::EqualizerSet {
        band: Band::Bass,
        gain: 2,
      }
    );

    Ok(())
  }
}
