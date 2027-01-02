//! One processor per mono 48 kHz call. Supply the actual playback block aligned
//! to the microphone clock (including device latency), or None for silence.
//! No allocation, locks, device access or cross-call state on the audio path.
//!
//! The normalized least-mean-squares echo filter learns 128 taps following
//! the configured device delay. Quiet or near-end dominated samples cannot
//! update the filter. Noise reduction tracks the background in two bands.
//! Gain increases gradually and limits peaks before converting back to PCM.

use alloc::collections::VecDeque;
use console_core_never::Never;
use console_core_number_conversion::{index, whole_i16};
use core::num::FpCategory;

mod duplex;
pub use duplex::Duplex;

pub type Capture = [i16; 960];
pub type Playback = [f32; 960];

#[derive(Clone, Copy)]
pub struct PlaybackSample(pub f32);

struct Amplitude(f32);

struct Energy(f32);

struct Gain(f32);

#[doc = "Apply the same sample policy to the device and the echo estimator."]
pub fn rendered(PlaybackSample(sample): PlaybackSample) -> Result<f32, Never> {
  Ok(match sample.classify() {
    FpCategory::Infinite | FpCategory::Nan => 0.,
    FpCategory::Normal | FpCategory::Subnormal | FpCategory::Zero => sample.clamp(-1., 1.),
  })
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
  #[default]
  Off,
  On,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Processing {
  pub echo_cancellation: Switch,
  pub noise_suppression: Switch,
  pub automatic_gain_control: Switch,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DelayError {
  TooLong,
  Capacity,
}

pub struct Voice {
  delay: VecDeque<f32>,
  settings: Processing,
  echo: Echo,
  low: Band,
  high: Band,
  gain: Gain,
}

impl Voice {
  pub fn new(settings: Processing) -> Result<Self, Never> {
    Ok(Self {
      settings,
      delay: VecDeque::new(),
      echo: Echo {
        history: [0.; 128],
        weights: [0.; 128],
      },
      low: Band::default(),
      high: Band::default(),
      gain: Gain(1.),
    })
  }

  #[doc = "Set the measured output-to-input delay in samples, up to 500 ms."]
  #[doc = "Allocate once before streaming. Pass simultaneous blocks to process."]
  pub fn with_delay(settings: Processing, samples: u16) -> Result<Self, DelayError> {
    let delay = Self::delay_line::<24_000>(samples)?;
    let Ok(mut processor) = Self::new(settings);
    processor.delay = delay;
    Ok(processor)
  }

  fn delay_line<const LIMIT: usize>(samples: u16) -> Result<VecDeque<f32>, DelayError> {
    let Ok(count) = index(samples);

    match LIMIT.checked_sub(count) {
      Some(_) => {}
      None => return Err(DelayError::TooLong),
    }

    let mut delay = VecDeque::new();
    delay
      .try_reserve_exact(count.min(LIMIT))
      .map_err(|_| DelayError::Capacity)?;
    delay.resize(count.min(LIMIT), 0.);
    Ok(delay)
  }

  #[doc = "Reset on a new call, mute or route change to retire all playback history."]
  pub fn reset(&mut self) -> Result<(), Never> {
    let Ok(mut fresh) = Self::new(self.settings);

    for sample in &mut self.delay {
      *sample = 0.;
    }

    fresh.delay = core::mem::take(&mut self.delay);
    *self = fresh;
    Ok(())
  }

  pub fn process(
    &mut self,
    pcm: &mut Capture,
    reference: Option<&Playback>,
  ) -> Result<(), Never> {
    match self.settings {
      Processing {
        echo_cancellation: Switch::Off,
        noise_suppression: Switch::Off,
        automatic_gain_control: Switch::Off,
      } => return Ok(()),
      _ => {}
    }

    let mut frame = [0.; 960];

    for (sample, input) in frame.iter_mut().zip(pcm.iter()) {
      *sample = f32::from(*input) / 32768.;
    }

    match self.settings.echo_cancellation {
      Switch::On => {
        let Ok(()) = self.cancel_echo(&mut frame, reference);
      }
      Switch::Off => {}
    }

    match self.settings.noise_suppression {
      Switch::On => {
        let Ok(()) = self.suppress(&mut frame);
      }
      Switch::Off => {}
    }

    self.write_pcm(pcm, &frame)
  }

  fn write_pcm(&mut self, pcm: &mut Capture, frame: &Playback) -> Result<(), Never> {
    let Ok(target) = self.level(frame);
    self.gain.0 = self.gain.0.min(target);
    let step = (target - self.gain.0) / 960.;

    for (out, sample) in pcm.iter_mut().zip(frame) {
      self.gain.0 += step;
      let Ok(value) = whole_i16(f64::from(sample * self.gain.0) * 32768.);
      *out = value;
    }

    self.gain = Gain(target);
    Ok(())
  }

  fn cancel_echo(
    &mut self,
    frame: &mut Playback,
    reference: Option<&Playback>,
  ) -> Result<(), Never> {
    let playback = match reference {
      Some(samples) => samples,
      None => &[0.; 960],
    };

    for (mic, speaker) in frame.iter_mut().zip(playback) {
      let Ok(current) = rendered(PlaybackSample(*speaker));
      let previous = self.delay.pop_front();
      let aligned = match previous {
        None => current,
        Some(earlier) => {
          self.delay.push_back(current);
          earlier
        }
      };
      let Ok(residual) = self.echo.remove(Amplitude(*mic), PlaybackSample(aligned));
      *mic = residual;
    }

    Ok(())
  }

  fn suppress(&mut self, frame: &mut Playback) -> Result<(), Never> {
    let (pairs, _) = frame.as_chunks_mut::<2>();
    let mut low = 0.;
    let mut high = 0.;

    for [a, b] in pairs.iter() {
      low += (a + b).abs();
      high += (a - b).abs();
    }

    let Ok(bass) = self.low.attenuation(Amplitude(low / 960.));
    let Ok(treble) = self.high.attenuation(Amplitude(high / 960.));

    for [a, b] in pairs {
      let sum = (*a + *b) * 0.5 * bass;
      let difference = (*a - *b) * 0.5 * treble;
      *a = sum + difference;
      *b = sum - difference;
    }

    Ok(())
  }

  fn level(&self, frame: &Playback) -> Result<f32, Never> {
    match self.settings.automatic_gain_control {
      Switch::Off => return Ok(1.),
      Switch::On => {}
    }

    let mean = frame.iter().map(|x| x.abs()).sum::<f32>() / 960.;
    let peak = frame.iter().fold(0_f32, |max, x| max.max(x.abs()));
    let wanted = match mean {
      ..0.004 => 1.,
      _ => (0.1 / mean).min(4.),
    }
    .min(0.95 / peak.max(0.00001));
    Ok(wanted.min(self.gain.0 + 0.08))
  }
}

struct Echo {
  history: [f32; 128],
  weights: [f32; 128],
}

impl Echo {
  fn remove(
    &mut self,
    Amplitude(mic): Amplitude,
    PlaybackSample(speaker): PlaybackSample,
  ) -> Result<f32, Never> {
    self.history.rotate_right(1);
    let [latest, ..] = &mut self.history;
    *latest = speaker;
    let mut echo = 0.;
    let mut energy = 0.;

    for (tap, x) in self.weights.iter().zip(&self.history) {
      echo += tap * x;
      energy += x * x;
    }

    let error = mic - echo;
    let Ok(update) = Self::correction(Amplitude(error), Energy(energy));
    let adjustment = match update {
      Some(step) => step,
      None => return Ok(error),
    };

    for (tap, x) in self.weights.iter_mut().zip(&self.history) {
      *tap = (*tap + adjustment * x).clamp(-1., 1.);
    }

    Ok(error)
  }

  #[doc = "Suppress adaptation below roughly -51 dBFS or when error exceeds"]
  #[doc = "three times the recent speaker RMS. Keep subtracting learned echo."]
  fn correction(
    Amplitude(error): Amplitude,
    Energy(energy): Energy,
  ) -> Result<Option<f32>, Never> {
    match energy {
      ..0.001 => return Ok(None),
      _ => {}
    }

    let excess = 128. * error * error - 9. * energy;
    Ok(match excess {
      ..=0. => Some(0.3 * error.clamp(-0.25, 0.25) / (energy + 0.01)),
      _ => None,
    })
  }
}

struct Band {
  floor: Amplitude,
  gain: Gain,
}

impl Default for Band {
  fn default() -> Self {
    Self {
      floor: Amplitude(0.003),
      gain: Gain(1.),
    }
  }
}

impl Band {
  fn attenuation(&mut self, Amplitude(level): Amplitude) -> Result<f32, Never> {
    let rate = match level - self.floor.0 {
      ..=0. => 0.2,
      _ => 0.012,
    };
    self.floor.0 += rate * (level.clamp(0.0005, 0.02) - self.floor.0);
    let target = (1. - self.floor.0 / level.max(0.00001)).clamp(0.1, 1.);
    self.gain = Gain(target.max(self.gain.0 * 0.7));
    Ok(self.gain.0)
  }
}

#[cfg(test)]
mod tests;
