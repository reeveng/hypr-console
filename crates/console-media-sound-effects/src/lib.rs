//! What a press sounds like.
//!
//! The rocker changed a number that was only ever shown, and a list stepped
//! through by the pad answered with nothing but a moved highlight, so a hand on
//! the device had nothing to go on while its eyes were somewhere else. This is
//! codincod's cue engine brought across: a cue is a short timeline of notes, a
//! note is a scale degree rather than a frequency, and [`synthesis`] is what
//! turns one into sound. [`catalogue`] is every cue this desktop plays, by name.
//!
//! A cue is rendered here and played through the shared desktop audio stream.
//! No sound file and no sound theme:
//! the freedesktop theme has no tick for a list, and a synthesised one can be
//! pitched, which is what lets a row further down sound higher than the one
//! above it.
//!
//! [`play`] submits the samples and returns while the audio stream drains.
//!
//! The volume preview uses the same note at every setting. Its sink sets its
//! loudness, and the rendered note supplies the reference for balancing cues.
//!
//! Nothing sounds until somebody asks for it. A machine that starts making
//! noises after an update is a machine doing something nobody chose, so
//! [`SoundEffects`] is off until the switch on the Sound tab is turned, and it
//! is the callers that ask it, at their edge, rather than [`play`].

pub mod balance;
pub mod catalogue;
pub mod gain;
pub mod preview;
pub mod synthesis;

use console_core_time::Duration;
use console_core_words::Words;
pub use console_device_preferences::LocalDefaults;
use console_device_preferences::{Preference, Store, Toggle};
use std::fmt;
use std::io;
use std::num::NonZeroU32;

use console_media_audio_streams::{CueError, CuePlayback, Pcm, Sample, play_cue};
pub use console_media_audio_streams::{Effect, LocalAudio};
use console_core_never::Never;
use console_core_number_conversion::fitted;

pub use preview::play_volume;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
  Tap,
  Bell,
  Bass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Degree(pub i32);

const TWO_OCTAVES: NonZeroU32 = match NonZeroU32::new(10) {
  Some(span) => span,
  None => NonZeroU32::MIN,
};

impl Degree {
  #[must_use]
  pub fn degree_at(position: u32) -> Result<Degree, Never> {
    let Ok(degree) = fitted::<u32, i32>(position % TWO_OCTAVES);

    Ok(Degree(degree))
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
  pub at: Duration,
  pub degree: Degree,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
  pub voice: Voice,
  pub notes: &'static [Note],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key)]
pub enum SoundEffects {
  #[words(key = "on")]
  On,
  #[words(key = "off")]
  Off,
}

impl SoundEffects {
  pub const SWITCH: Toggle<Self> = Toggle {
    key: "sound-effects",
    label: "Sound Effects",
    variants: Self::SCHEMA_VARIANTS,
  };

  pub fn preference() -> Result<Preference<Toggle<Self>>, Never> {
    Self::SWITCH.preference(Self::Off)
  }

  #[must_use = "read the sound effects switch"]
  pub fn current<SettingsStore: Store>() -> impl Effect<SoundEffects, Never, SettingsStore> {
    |settings: &mut SettingsStore| {
      let Ok(preference) = Self::preference();
      preference.current().run(settings)
    }
  }

  #[must_use]
  pub fn read(told: Option<&str>) -> Result<SoundEffects, Never> {
    let Ok(preference) = Self::preference();
    preference.read(told)
  }

  #[must_use = "save the sound effects switch"]
  pub fn choose<SettingsStore: Store>(self) -> impl Effect<(), Never, SettingsStore> {
    Self::SWITCH.choose(self)
  }

  #[must_use]
  pub fn flipped(self) -> Result<SoundEffects, Never> {
    match self {
      SoundEffects::On => Ok(SoundEffects::Off),
      SoundEffects::Off => Ok(SoundEffects::On),
    }
  }
}

#[derive(Debug)]
pub enum PlaybackError {
  Cue(synthesis::RenderError),
  Preview(io::Error),
  Output(CueError),
}

impl fmt::Display for PlaybackError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      PlaybackError::Cue(fault) => write!(formatter, "{fault}"),
      PlaybackError::Preview(fault) => {
        write!(formatter, "could not handle the volume preview: {fault}")
      }
      PlaybackError::Output(fault) => write!(formatter, "{fault}"),
    }
  }
}

const CUE_PCM: Pcm = Pcm {
  rate_hz: synthesis::RATE,
  channels: 1,
  sample: Sample::I16,
};

#[must_use = "this effect does nothing until it is run"]
pub fn play<Dependency: CuePlayback>(
  cue: &Cue,
  root: Degree,
) -> impl Effect<(), PlaybackError, Dependency> {
  move |audio: &mut Dependency| {
    let mut sound = synthesis::render(cue, root).map_err(PlaybackError::Cue)?;
    let format = balance::PlaybackFormat {
      sample_rate_hz: synthesis::RATE,
      channels: CUE_PCM.channels,
    };
    let mut balance = balance::Balance::new(format).map_err(PlaybackError::Cue)?;
    let Ok(()) = balance.apply_mono_pcm16(&mut sound);

    play_cue(CUE_PCM, &sound, None)
      .run(audio)
      .map_err(PlaybackError::Output)
  }
}

fn volume_samples() -> Result<Vec<u8>, synthesis::RenderError> {
  let Ok(cue) = catalogue::Sound::Volume.cue();

  synthesis::render(&cue, Degree(10))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn climbing_goes_up_two_octaves_and_starts_again() {
    assert_eq!(Degree::degree_at(0), Ok(Degree(0)));
    assert_eq!(Degree::degree_at(9), Ok(Degree(9)));
    assert_eq!(Degree::degree_at(10), Ok(Degree(0)));
    assert_eq!(Degree::degree_at(23), Ok(Degree(3)));
  }

  #[test]
  fn both_positions_round_trip_and_flip_back() {
    for &value in SoundEffects::VARIANTS {
      assert_eq!(
        console_core_schema::laws::round_trip(&SoundEffects::SWITCH, &value),
        Ok(())
      );
      let Ok(other) = value.flipped();
      assert_eq!(other.flipped(), Ok(value));
    }
  }

  #[test]
  fn sound_effects_are_off_until_someone_turns_them_on() {
    assert_eq!(SoundEffects::read(None), Ok(SoundEffects::Off));
    assert_eq!(SoundEffects::read(Some("off")), Ok(SoundEffects::Off));
    assert_eq!(
      SoundEffects::read(Some("yes please")),
      Ok(SoundEffects::Off)
    );
    assert_eq!(SoundEffects::read(Some("on")), Ok(SoundEffects::On));
  }
}
