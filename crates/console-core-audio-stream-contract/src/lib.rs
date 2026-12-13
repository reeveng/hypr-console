//! PCM streams and the effect for starting an independent audio recording.

use std::io;
use std::path::Path;

use console_core_state_machine::portable::Effect;

pub trait AudioRecorder {
  type Recording;

  fn record_wav(&mut self, format: Pcm, output: &Path) -> io::Result<Self::Recording>;
}

#[must_use]
pub fn record_wav<Recorder: AudioRecorder>(
  format: Pcm,
  output: &Path,
) -> impl Effect<Recorder::Recording, io::Error, Recorder> {
  move |recorder: &mut Recorder| recorder.record_wav(format, output)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
  I16,
  F32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
  pub rate_hz: u32,
  pub channels: u32,
  pub sample: Sample,
}
