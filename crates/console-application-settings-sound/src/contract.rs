use crate::{rows::SoundControls, sound::Thing};
use console_application_settings_controls::Reading;
use console_core_audio_stream_contract::microphone::Microphones;
use console_core_controls::Switch;
use console_core_never::Never;
use console_sound_effects::SoundEffects;

pub struct Playback {
  pub freshness: console_application_settings_controls::Freshness,
  pub outputs: Vec<Thing>,
  pub playing: Vec<Thing>,
  pub selected: String,
  pub controls: SoundControls,
  pub leveling: Option<Switch>,
  pub night: Option<Switch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
  Bass,
  Midrange,
  Treble,
}

pub trait MicrophoneSettings: 'static {
  type Inputs: Microphones;

  fn microphones(reading: Reading) -> Result<Self::Inputs, Never>;
}

pub trait Sound: 'static {
  fn changed(line: &str) -> Result<console_events_client::again::Worth, Never>;

  fn playback(reading: Reading) -> Result<Playback, Never>;

  fn automatic_leveling(next: Switch) -> Result<(), Never>;

  fn night_mode(next: Switch) -> Result<(), Never>;

  fn output_leveling(reading: Reading) -> Result<Option<Switch>, Never>;

  fn set_output_leveling(next: Switch) -> Result<(), Never>;

  fn gain(reading: Reading, band: Band) -> Result<Option<i32>, Never>;

  fn set_gain(band: Band, value: i32) -> Result<(), Never>;

  fn effects() -> Result<SoundEffects, Never>;

  fn set_effects(next: SoundEffects) -> Result<(), Never>;
}
