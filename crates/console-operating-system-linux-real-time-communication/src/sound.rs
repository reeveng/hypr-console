//! Fixed-duration PipeWire communication streams. Closing a stream drops
//! its parent-bound client and any buffered samples.

use crate::Linux;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect::portable::Effect;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_number_conversion::index;
use console_operating_system_processes::pipe::{LocalPipes, TimedPipe, TimedReadPipe};
use console_core_time::Duration;
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
pub use console_network_real_time_communication::sound::{Listen, Speak};
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::Stdio;

pub use console_core_audio_decoding::opus::Decoder;

enum Purpose {
  Speak,
  Hear,
}

fn open(purpose: Purpose) -> io::Result<BoundToParent> {
  let Ok(mut command) = Program::PwCat.command_from(Path::new("/usr/bin"));
  command.args([
    "--raw",
    "--rate",
    "48000",
    "--channels",
    "1",
    "--latency",
    "20ms",
    "--properties",
    "{ media.role = Communication application.name = \"Console call\" }",
  ]);

  match purpose {
    Purpose::Speak => {
      command
        .args(["--record", "--format", "s16", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    }
    Purpose::Hear => {
      command
        .args(["--playback", "--format", "f32", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    }
  }

  command.stderr(Stdio::null());
  alongside().run(&mut command)
}

pub struct Microphone {
  _capture: BoundToParent,
  pipe: TimedReadPipe,
  pending: [u8; 1920],
  filled: u32,
}

pub struct Output {
  _playback: BoundToParent,
  pipe: TimedPipe,
}

impl Effect<Output, io::Error, Linux> for Listen {
  fn run(self, _host: &mut Linux) -> io::Result<Output> {
    let mut process = open(Purpose::Hear)?;
    let Ok(input) = process.take_stdin();
    let writer = input.ok_or(io::ErrorKind::BrokenPipe)?;
    let pipe = LocalPipes::run(TimedPipe::new(OwnedFd::from(writer)))?;
    Ok(Output {
      _playback: process,
      pipe,
    })
  }
}

impl Effect<Microphone, io::Error, Linux> for Speak {
  fn run(self, _host: &mut Linux) -> io::Result<Microphone> {
    let mut process = open(Purpose::Speak)?;
    let Ok(output) = process.take_stdout();
    let reader = output.ok_or(io::ErrorKind::BrokenPipe)?;
    let pipe = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(reader)))?;
    Ok(Microphone {
      _capture: process,
      pipe,
      pending: [0; 1920],
      filled: 0,
    })
  }
}

impl Microphone {
  #[doc = "A pending read leaves processing state untouched. Supply the corresponding"]
  #[doc = "rendered block again when polling for this frame."]
  pub fn processed_samples(
    &mut self,
    voice: &mut crate::voice::Voice,
    playback: Option<&crate::voice::Playback>,
  ) -> io::Result<Option<crate::voice::Capture>> {
    let mut frame = self.samples()?;

    match &mut frame {
      Some(samples) => {
        let Ok(()) = voice.process(samples, playback);
      }
      None => {}
    }

    Ok(frame)
  }

  pub fn samples(&mut self) -> io::Result<Option<[i16; 960]>> {
    let Ok(start) = index(self.filled);
    let room = self
      .pending
      .get_mut(start..)
      .ok_or(io::ErrorKind::InvalidData)?;
    let result = LocalPipes::run(self.pipe.read_some(room, Duration::ZERO));

    match result {
      Err(error) => {
        return PIPE_BUSY
          .contains(&error.kind())
          .then_some(None)
          .ok_or(error);
      }
      Ok(0) => return Err(io::Error::other("The microphone stopped.")),
      Ok(bytes) => self.filled = self.filled.within_limits_add(bytes),
    }

    match self.filled {
      1920 => {
        self.filled = 0;
        let mut pcm = [0_i16; 960];

        for (value, pair) in pcm.iter_mut().zip(self.pending.as_chunks::<2>().0) {
          #[cfg(target_endian = "little")]
          let sample = i16::from_le_bytes(*pair);
          #[cfg(target_endian = "big")]
          let sample = i16::from_be_bytes(*pair);
          *value = sample;
        }

        Ok(Some(pcm))
      }
      _ => Ok(None),
    }
  }
}

impl Output {
  pub fn play(&mut self, frame: &[f32; 960]) -> io::Result<()> {
    self.play_referenced(frame).map(|_| ())
  }

  #[doc = "Return the accepted reference for voice processing. A busy output"]
  #[doc = "dropped the frame and must advance the echo reference with silence."]
  pub fn play_referenced<'a>(
    &mut self,
    frame: &'a crate::voice::Playback,
  ) -> io::Result<Option<&'a crate::voice::Playback>> {
    let mut data = [0u8; 3840];

    for (next, sample) in data.as_chunks_mut::<4>().0.iter_mut().zip(frame) {
      let Ok(value) = crate::voice::rendered(crate::voice::PlaybackSample(*sample));
      #[cfg(target_endian = "little")]
      let bytes = value.to_le_bytes();
      #[cfg(target_endian = "big")]
      let bytes = value.to_be_bytes();
      *next = bytes;
    }

    match LocalPipes::run(self.pipe.write_some(&data, Duration::from_millis(2))) {
      Ok(3840) => Ok(Some(frame)),
      Ok(_) => Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err(error) => PIPE_BUSY.contains(&error.kind()).then_some(None).ok_or(error),
    }
  }
}

pub(super) const PIPE_BUSY: [io::ErrorKind; 2] =
  [io::ErrorKind::TimedOut, io::ErrorKind::WouldBlock];
