//! Fixed-duration PipeWire communication streams. Closing a stream drops
//! its parent-bound client and any buffered samples.

use crate::Linux;
use console_core_effect::portable::Effect;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_processes::pipe::{LocalPipes, TimedPipe, TimedReadPipe};
use console_core_state_machine::{EffectDependencies, Service};
use console_core_time::Duration;
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::Stdio;

pub use console_core_audio_decoding_opus::Decoder;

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

#[must_use]
pub struct Listen;

#[must_use]
pub struct Speak;

impl EffectDependencies for Listen {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Audio, Service::Process])
  }
}

impl EffectDependencies for Speak {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Audio, Service::Process])
  }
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
  pub fn samples(&mut self) -> io::Result<Option<[i16; 960]>> {
    let Ok(start) = index(self.filled);
    let room = self
      .pending
      .get_mut(start..)
      .ok_or(io::ErrorKind::InvalidData)?;
    let result = LocalPipes::run(self.pipe.read_some(room, Duration::ZERO));

    match result {
      Err(error)
        if matches!(
          error.kind(),
          io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) =>
      {
        return Ok(None);
      }
      Err(error) => return Err(error),
      Ok(0) => return Err(io::Error::other("The microphone stopped.")),
      Ok(bytes) => self.filled = self.filled.saturating_add(bytes),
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
    let mut data = [0u8; 3840];

    for (next, sample) in data.as_chunks_mut::<4>().0.iter_mut().zip(frame) {
      let value = sample.clamp(-1.0, 1.0);
      #[cfg(target_endian = "little")]
      let bytes = value.to_le_bytes();
      #[cfg(target_endian = "big")]
      let bytes = value.to_be_bytes();
      *next = bytes;
    }

    match LocalPipes::run(self.pipe.write_some(&data, Duration::from_millis(2))) {
      Ok(3840) => Ok(()),
      Ok(_) => Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err(error)
        if matches!(
          error.kind(),
          io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) =>
      {
        Ok(())
      }
      Err(error) => Err(error),
    }
  }
}
