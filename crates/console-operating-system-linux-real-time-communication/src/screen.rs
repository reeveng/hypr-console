//! Wayland screen selection and bounded video pipes. Starting capture
//! always asks the portal for a new selection. The parent owns both ends.

use crate::Linux;
use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect::portable::Effect;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_operating_system_processes::pipe::{LocalPipes, TimedPipe, TimedReadPipe};
use console_core_time::Duration;
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, Stdio};

pub use console_network_real_time_communication::screen::{
  ChooseScreen, Decode, Fragments, HEIGHT, Resulting, WIDTH,
};

const PIXELS: u32 = {
  let Ok(partial) = WithinLimits(WIDTH).multiply(HEIGHT);
  let Ok(value) = WithinLimits(partial).multiply(4);
  value
};
const MAX_FRAME: u32 = 4_194_304;

fn program() -> Result<Command, Never> {
  let Ok(mut command) = Program::Ffmpeg.command_from(Path::new("/usr/bin"));
  command.args([
    "-nostdin",
    "-hide_banner",
    "-loglevel",
    "error",
    "-max_alloc",
    "67108864",
    "-protocol_whitelist",
    "pipe",
    "-threads",
    "2",
    "-max_pixels",
    "8388608",
    "-probesize",
    "32",
    "-analyzeduration",
    "1",
  ]);
  command.stderr(Stdio::null()).stdout(Stdio::piped());
  Ok(command)
}

struct Reader {
  source: TimedReadPipe,
  bytes: Vec<u8>,
  filled: u32,
}

impl Reader {
  fn open(process: &mut BoundToParent) -> io::Result<Self> {
    let Ok(pipe) = process.take_stdout();
    let from = pipe.ok_or(io::ErrorKind::BrokenPipe)?;
    let source = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(from)))?;
    Ok(Self {
      source,
      bytes: Vec::new(),
      filled: 0,
    })
  }

  fn next(&mut self, total: u32) -> io::Result<Option<Vec<u8>>> {
    match total {
      1..=MAX_FRAME => {}
      _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
    }

    let Ok(size) = index(total);
    self.bytes.resize(size, 0);

    for _read in 0..384 {
      let Ok(start) = index(self.filled);
      let room = self
        .bytes
        .get_mut(start..)
        .ok_or(io::ErrorKind::InvalidData)?;

      match LocalPipes::run(self.source.read_some(room, Duration::ZERO)) {
        Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        Ok(count) => self.filled = self.filled.within_limits_add(count),
        Err(error) => {
          return crate::sound::PIPE_BUSY
            .contains(&error.kind())
            .then_some(None)
            .ok_or(error);
        }
      }

      match self.filled.cmp(&total) {
        std::cmp::Ordering::Equal => {
          self.filled = 0;
          return Ok(Some(std::mem::take(&mut self.bytes)));
        }
        std::cmp::Ordering::Less => {}
        std::cmp::Ordering::Greater => return Err(io::Error::from(io::ErrorKind::InvalidData)),
      }
    }

    Ok(None)
  }
}

enum Read {
  Stream,
  Header,
  Picture(u32),
}

pub struct Capture {
  reader: Reader,
  state: Read,
  _transcode: BoundToParent,
  _portal: BoundToParent,
}

#[doc = "Request fresh user consent and return a Matroska stream on standard output."]
pub trait ScreenPortal {
  fn select(&mut self) -> io::Result<Command>;
}

impl ScreenPortal for Linux {
  fn select(&mut self) -> io::Result<Command> {
    let Ok(mut selector) = Program::GpuScreenRecorder.command_from(Path::new("/usr/bin"));
    selector.args([
      "-w",
      "portal",
      "-restore-portal-session",
      "no",
      "-f",
      "10",
      "-s",
      "1280x720",
      "-k",
      "h264",
      "-encoder",
      "cpu",
      "-c",
      "mkv",
    ]);
    Ok(selector)
  }
}

impl<Host: ScreenPortal> Effect<Capture, io::Error, Host> for ChooseScreen {
  fn run(self, host: &mut Host) -> io::Result<Capture> {
    let mut selector = host.select()?;
    selector
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null());
    let mut portal = alongside().run(&mut selector)?;
    let Ok(pipe) = portal.take_stdout();
    let source = pipe.ok_or(io::ErrorKind::BrokenPipe)?;
    let Ok(mut command) = program();
    command.stdin(Stdio::from(source)).args([
            "-f","matroska","-i","pipe:0","-an","-sn","-dn","-vf",
            "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1",
            "-pix_fmt","yuv420p","-c:v","libvpx","-deadline","realtime","-cpu-used","7","-threads","2","-lag-in-frames","0",
            "-g","10","-b:v","1400k","-flush_packets","1","-f","ivf","pipe:1"
        ]);
    let mut transcode = alongside().run(&mut command)?;
    let reader = Reader::open(&mut transcode)?;
    Ok(Capture {
      reader,
      state: Read::Stream,
      _transcode: transcode,
      _portal: portal,
    })
  }
}

impl Capture {
  pub fn next_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
    for _step in 0..3 {
      let Ok(size) = self.next_frame_size();
      let data = self.reader.next(size)?;

      let part = match data {
        None => return Ok(None),
        Some(bytes) => bytes,
      };

      match (&self.state, part.as_slice()) {
        (
          Read::Stream,
          [
            b'D',
            b'K',
            b'I',
            b'F',
            0,
            0,
            32,
            0,
            b'V',
            b'P',
            b'8',
            b'0',
            ..,
          ],
        ) => self.state = Read::Header,
        (Read::Header, [a, b, c, d, ..]) => {
          self.state = Read::Picture(u32::from_le_bytes([*a, *b, *c, *d]))
        }
        (Read::Picture(_), _) => {
          self.state = Read::Header;
          return Ok(Some(part));
        }
        _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
      }
    }

    Ok(None)
  }

  fn next_frame_size(&mut self) -> Result<u32, Never> {
    Ok(match self.state {
      Read::Stream => 32,
      Read::Header => 12,
      Read::Picture(size) => size,
    })
  }
}

pub struct Viewer {
  reader: Reader,
  writer: TimedPipe,
  queued: Vec<u8>,
  sent: u32,
  codec: Decode,
  count: u64,
  _decoder: BoundToParent,
}

impl Effect<Viewer, io::Error, Linux> for Decode {
  fn run(self, _host: &mut Linux) -> io::Result<Viewer> {
    let Ok(mut command) = program();
    let (format, codec) = match self {
      Decode::Vp8 => ("ivf", "vp8"),
      Decode::Vp9 => ("ivf", "vp9"),
      Decode::H264 => ("h264", "h264"),
    };
    command.stdin(Stdio::piped()).args([
            "-flags","low_delay","-f",format,"-c:v",codec,"-i","pipe:0","-an","-sn","-dn",
            "-vf","scale=960:540:force_original_aspect_ratio=decrease,pad=960:540:(ow-iw)/2:(oh-ih)/2,setsar=1",
            "-fps_mode","passthrough","-pix_fmt","rgba","-threads","1","-f","rawvideo","pipe:1"
        ]);
    let mut process = alongside().run(&mut command)?;
    let Ok(pipe) = process.take_stdin();
    let input = pipe.ok_or(io::ErrorKind::BrokenPipe)?;
    let writer = LocalPipes::run(TimedPipe::new(OwnedFd::from(input)))?;
    let reader = Reader::open(&mut process)?;
    Ok(Viewer {
      reader,
      writer,
      queued: Vec::new(),
      sent: 0,
      codec: self,
      count: 0,
      _decoder: process,
    })
  }
}

impl Viewer {
  pub fn feed(&mut self, frame: &[u8]) -> io::Result<()> {
    let Ok(size) = fixed_index(frame.len());
    let length = self.feed_size(size)?;

    self.feed_extend_from_slice(frame, length)
  }

  fn feed_extend_from_slice(&mut self, frame: &[u8], length: u32) -> io::Result<()> {
    match (self.codec, self.count) {
      (Decode::H264, _) => {}
      (codec, number) => {
        match number {
          0 => {
            self.queued.extend_from_slice(b"DKIF\x00\x00\x20\x00");
            self.feed_for_codec(codec)?;
          }
          _ => {}
        }

        self.queued.extend_from_slice(&length.to_le_bytes());
        self.queued.extend_from_slice(&number.to_le_bytes());
      }
    }

    self.count = self.count.within_limits_add(1);
    self.queued.extend_from_slice(frame);
    self.flush()
  }

  fn feed_size(&mut self, size: u64) -> io::Result<u32> {
    let length = u32::try_from(size).map_err(io::Error::other)?;
    let Ok(backlog) = fixed_index(self.queued.len());

    (matches!(
      (length <= MAX_FRAME, backlog <= u64::from(MAX_FRAME)),
      (true, true)
    ))
    .then_some(())
    .ok_or(io::ErrorKind::InvalidData)?;
    Ok(length)
  }

  fn feed_for_codec(&mut self, codec: Decode) -> io::Result<()> {
    let encoding = match codec {
      Decode::Vp8 => b"VP80",
      Decode::Vp9 => b"VP90",
      Decode::H264 => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    self.queued.extend_from_slice(encoding);
    self.queued.extend_from_slice(&1280_u16.to_le_bytes());
    self.queued.extend_from_slice(&720_u16.to_le_bytes());

    for word in [10_u32, 1, 0, 0] {
      self.queued.extend_from_slice(&word.to_le_bytes());
    }

    Ok(())
  }

  fn flush(&mut self) -> io::Result<()> {
    for _step in 0..32 {
      let Ok(start) = index(self.sent);
      let bytes = self.queued.get(start..).ok_or(io::ErrorKind::InvalidData)?;

      match bytes {
        [] => {
          self.queued.clear();
          self.sent = 0;
          break;
        }
        [_, ..] => {}
      }

      match LocalPipes::run(self.writer.write_some(bytes, Duration::ZERO)) {
        Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
        Ok(count) => self.sent = self.sent.within_limits_add(count),
        Err(error) => {
          return crate::sound::PIPE_BUSY
            .contains(&error.kind())
            .then_some(())
            .ok_or(error);
        }
      }
    }

    Ok(())
  }

  pub fn picture(&mut self) -> io::Result<Option<Vec<u8>>> {
    self.flush()?;
    self.reader.next(PIXELS)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn linux_always_requests_a_fresh_portal_selection() -> io::Result<()> {
    let selection = Linux.select()?;
    let Ok(recorder) = Program::GpuScreenRecorder.name();
    assert_eq!(
      selection.get_program(),
      Path::new("/usr/bin").join(recorder)
    );
    let mut args = selection.get_args();
    assert_eq!(args.next(), Some("-w".as_ref()));
    assert_eq!(args.next(), Some("portal".as_ref()));
    assert_eq!(args.next(), Some("-restore-portal-session".as_ref()));
    assert_eq!(args.next(), Some("no".as_ref()));
    Ok(())
  }
}
