//! Pair rendered audio with microphone frames from the same call.
//! The last three playback intervals cover a short capture backlog.
//! Record silence for a dropped output and consume nothing on a pending read.

use super::{Capture, Playback, Switch, Voice};
use alloc::collections::VecDeque;
use console_core_never::Never;
use console_core_number_conversion::fitted;

pub struct Duplex {
  voice: Voice,
  gate: Option<NoiseGate>,
  playback: VecDeque<Option<Playback>>,
}

impl Duplex {
  pub fn new(voice: Voice, gate: Switch) -> Result<Self, Never> {
    let playback = VecDeque::with_capacity(3);
    let gate = match gate {
      Switch::On => Some(NoiseGate::default()),
      Switch::Off => None,
    };
    Ok(Self {
      voice,
      gate,
      playback,
    })
  }

  pub fn played(&mut self, reference: Option<&Playback>) -> Result<(), Never> {
    match self.voice.settings.echo_cancellation {
      Switch::Off => return Ok(()),
      Switch::On => {}
    }
    match self.playback.len() {
      0..=2 => {}
      _ => {
        let _stale = self.playback.pop_front();
      }
    }
    self.playback.push_back(reference.copied());
    Ok(())
  }

  pub fn captured(&mut self, block: &mut Capture) -> Result<(), Never> {
    let reference = self.playback.pop_front().flatten();
    let Ok(()) = self.voice.process(block, reference.as_ref());
    match &mut self.gate {
      Some(gate) => gate.apply(block),
      None => Ok(()),
    }
  }

  #[doc = "Mute, a route change or a new caller retires the previous playback history."]
  pub fn reset(&mut self) -> Result<(), Never> {
    self.playback.clear();
    self.gate = self.gate.take().map(|_old| NoiseGate::default());
    self.voice.reset()
  }
}

// Hold for 200 ms between syllables and ramp gain over 5 ms at 48 kHz.
#[derive(Default)]
struct NoiseGate {
  hold: u8,
  gain: i32,
}

impl NoiseGate {
  fn apply(&mut self, frame: &mut Capture) -> Result<(), Never> {
    self.hold = match frame.iter().find(|sample| sample.unsigned_abs() >= 512) {
      Some(_) => 10,
      None => self.hold.saturating_sub(1),
    };
    let step = match self.hold {
      0 => -1,
      _ => 1,
    };
    for sample in frame {
      self.gain = self.gain.saturating_add(step).clamp(0, 240);
      let scaled = i32::from(*sample)
        .saturating_mul(self.gain)
        .saturating_div(240);
      let Ok(value) = fitted(scaled);
      *sample = value;
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::voice::Processing;

  #[test]
  fn silence_advances_reference_and_reset_forgets_the_speaker() {
    let Ok(voice) = Voice::new(Processing {
      echo_cancellation: Switch::On,
      ..Processing::default()
    });
    let Ok(mut duplex) = Duplex::new(voice, Switch::On);
    for _interval in 0..4 {
      let Ok(()) = duplex.played(Some(&[0.5; 960]));
    }
    let Ok(()) = duplex.played(None);
    assert_eq!(duplex.playback.len(), 3);
    assert_eq!(duplex.playback.back(), Some(&None));
    let Ok(()) = duplex.captured(&mut [8192; 960]);
    assert_eq!(duplex.playback.len(), 2);
    let Ok(()) = duplex.reset();
    assert!(duplex.playback.is_empty());
    let mut quiet = [32; 960];
    let Ok(()) = duplex.captured(&mut quiet);
    assert_eq!(quiet, [0; 960]);
  }
}
