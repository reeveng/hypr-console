//! Linux camera capabilities and the frame stream they grant.

#![cfg(target_os = "linux")]

use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
use console_operating_system_unix::LocalFileDescriptors;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use std::cmp::Ordering;
use std::convert::Infallible;
use std::io::{self, BufReader};
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use console_operating_system_waiting::clock::Instant;

use console_core_concurrency_actors::{Actor, Scope, SendError, Supervision};
use console_operating_system_workers::{HostWorkers, Workers};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_geometry::Size;
use console_core_iteration::{Step, iterate};
use console_core_pixel_buffers::StridedPixels;
use console_core_state_machine::{
  EffectDependencies, Never, Queued, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::monotonic_time;
use console_operating_system_process_supervision_local::{BoundToParent, LocalSupervision};
use console_program_lifetime::supervision;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use rustix::ioctl::{Getter, ioctl, opcode};

const VIDEO_CAPTURE: u32 = 0x0000_0001;
const VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
const STREAMING: u32 = 0x0400_0000;
const DEVICE_CAPS: u32 = 0x8000_0000;

#[repr(C)]
struct QueryCapabilities {
  driver: [u8; 16],
  card: [u8; 32],
  bus_info: [u8; 32],
  version: u32,
  capabilities: u32,
  device_caps: u32,
  reserved: [u32; 3],
}

const QUERY_CAPABILITIES: u32 = opcode::read::<QueryCapabilities>(b'V', 0);

pub struct Source {
  path: PathBuf,
  pub label: String,
}

impl Source {
  pub fn path(&self) -> Result<&Path, Infallible> {
    Ok(&self.path)
  }
}

pub trait Device {
  fn discover(&mut self) -> io::Result<Vec<Source>>;

  fn open(&mut self, source: &Source) -> io::Result<Stream>;

  fn close(&mut self, mut stream: Stream) -> Result<(), Never> {
    stream.stop_inbox()
  }
}

pub struct LocalCamera;

impl Device for LocalCamera {
  fn discover(&mut self) -> io::Result<Vec<Source>> {
    sources()
  }

  fn open(&mut self, source: &Source) -> io::Result<Stream> {
    Stream::start_source(source)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn discover<CameraDevice: Device>()
-> impl console_core_effect::portable::Effect<Vec<Source>, io::Error, CameraDevice> {
  CameraDevice::discover
}

enum CameraNode {
  CharacterDevice,
  Other,
}

impl From<bool> for CameraNode {
  fn from(character_device: bool) -> Self {
    match character_device {
      true => Self::CharacterDevice,
      false => Self::Other,
    }
  }
}

fn sources() -> io::Result<Vec<Source>> {
  let mut found = Vec::new();
  let mut unavailable = None;

  let devices = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory("/dev"),
  )?;

  for entry in devices {
    let entry_2 = entry?;
    let name = entry_2.file_name();

    let node = match name.to_str() {
      Some(node) => node,
      None => continue,
    };
    let suffix = match node.strip_prefix("video") {
      Some(suffix) => suffix,
      None => continue,
    };
    let number = match suffix.parse::<u32>() {
      Ok(number) => number,
      Err(_invalid_video_number) => continue,
    };

    let file_type = entry_2.file_type()?;

    match CameraNode::from(file_type.is_char_device()) {
      CameraNode::CharacterDevice => {}
      CameraNode::Other => continue,
    }

    let path = entry_2.path();

    match query(&path, node) {
      Ok(Some(label)) => found.push((number, Source { path, label })),
      Ok(None) => {}
      Err(fault) => {
        console_core_logging::warn!("checking camera {}: {fault}", path.display());
        unavailable = Some(fault);
      }
    }
  }

  match (found.as_slice(), unavailable) {
    ([], Some(fault)) => return Err(fault),
    ([], None) | ([_, ..], _) => {}
  }

  found.sort_by_key(|(number, _)| *number);
  Ok(found.into_iter().map(|(_, source)| source).collect())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the camera boundary queries a V4L2 device using the kernel's repr(C) capability layout"
  )
)]
fn query(path: &Path, node: &str) -> io::Result<Option<String>> {
  let fd = LocalFileDescriptors::run(open_nonblocking_read(path, LinkResolution::Follow))?;
  // SAFETY: VIDIOC_QUERYCAP initializes the full v4l2_capability represented by QueryCapabilities.
  let caps = unsafe { ioctl(fd, Getter::<QUERY_CAPABILITIES, QueryCapabilities>::new()) }?;
  let Ok(flags) = device_flags(&caps);

  query_with_flags(node, caps, flags)
}

fn query_with_flags(
  node: &str,
  caps: QueryCapabilities,
  flags: u32,
) -> io::Result<Option<String>> {
  match (
    flags & STREAMING,
    flags & (VIDEO_CAPTURE | VIDEO_CAPTURE_MPLANE),
  ) {
    (0, _) | (_, 0) => return Ok(None),
    _ => {}
  }

  let card = match caps.card.split(|byte| *byte == 0).next() {
    Some(card) => card,
    None => return Ok(Some(node.to_owned())),
  };
  let Ok(label) = query_label(node, card);
  Ok(Some(label))
}

fn query_label(node: &str, card: &[u8]) -> core::result::Result<String, Never> {
  Ok(match std::str::from_utf8(card) {
    Ok(card_text) => match card_text.trim() {
      "" => node.to_owned(),
      label => format!("{label} ({node})"),
    },
    Err(_card_is_not_text) => node.to_owned(),
  })
}

fn device_flags(caps: &QueryCapabilities) -> Result<u32, Infallible> {
  Ok(match caps.capabilities & DEVICE_CAPS {
    0 => caps.capabilities,
    _ => caps.device_caps,
  })
}

const MAX_FRAME: Size<u32> = Size {
  width: 1280,
  height: 1280,
};
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Received {
  frame: Option<StridedPixels>,
  fault: Option<io::Error>,
}

enum CameraRequest {
  Offer(StridedPixels),
  End(io::Error),
  Take,
}

#[derive(Debug)]
enum Receipt {
  Frame(StridedPixels),
  Error(io::Error),
}

impl EffectDependencies for Receipt {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

type Inbox = Queued<Received>;

#[doc = "A failed handoff ends the capture reader. A fresh inbox alone cannot"]
#[doc = "resume that reader or restore its pending frame."]
fn start_inbox() -> io::Result<console_core_concurrency_actors::Booted<Inbox>> {
  let policy = Supervision::<Inbox> {
    max_restarts: 0,
    ..Supervision::default()
  };
  HostWorkers::run(policy.boot(())).map_err(io::Error::other)
}

#[doc = "Owner = The capture stream owns the latest frame and its terminal error."]
#[doc = "Lifetime = 1 capture stream until the receiver is dropped"]
#[doc = "Cost = 1 retained frame and one pending fault"]
#[doc = "Failure = End records a fault behind the last buffered frame."]
#[doc = "Recovery = Take drains each pending item once and a new stream starts empty."]
#[doc = "Late events = Each offer replaces the previous frame within this stream only."]
#[doc = "Authorize Initialize by capture stream -> none"]
#[doc = "Authorize Offer by capture worker -> none"]
#[doc = "Authorize End by capture worker -> none"]
#[doc = "Authorize Take by stream reader -> Frame, Error"]
impl SingleEffectMachine for Received {
  type Input = ();
  type State = Self;
  type Request = CameraRequest;
  type Effect = Receipt;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Receipt>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Received,
    request: CameraRequest,
  ) -> Result<SingleTransition<Self, Receipt>, Never> {
    let effect = match request {
      CameraRequest::Offer(frame) => {
        state.frame = Some(frame);
        None
      }
      CameraRequest::End(fault) => {
        state.fault = Some(fault);
        None
      }
      CameraRequest::Take => match state.frame.take() {
        Some(frame) => Some(Receipt::Frame(frame)),
        None => state.fault.take().map(Receipt::Error),
      },
    };

    Ok(SingleTransition { state, effect })
  }
}

pub struct Stream {
  _capture: BoundToParent,
  received: Actor<Inbox>,
  scope: Option<Scope>,
  last_frame: Instant,
}

impl Stream {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<CameraDevice: Device>(
    source: &Source,
  ) -> impl console_core_effect::portable::Effect<Self, io::Error, CameraDevice> {
    move |device: &mut CameraDevice| device.open(source)
  }

  #[doc = "Stop the frame inbox before releasing the process and its capture devices."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn close<CameraDevice: Device>(
    self,
  ) -> impl console_core_effect::portable::Effect<(), Never, CameraDevice> {
    move |device: &mut CameraDevice| device.close(self)
  }

  fn stop_inbox(&mut self) -> Result<(), Never> {
    match self.scope.take() {
      Some(scope) => HostWorkers::run(scope.close()),
      None => Ok(()),
    }
  }

  fn start_source(source: &Source) -> io::Result<Self> {
    let Ok(mut capture) = Program::Ffmpeg.command();
    capture
      .args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "video4linux2",
        "-i",
      ])
      .arg(&source.path)
      .stdin(Stdio::null());
    Self::start(&mut capture)
  }

  fn start(capture: &mut std::process::Command) -> io::Result<Self> {
    let (process, pipe) = capture_frames(capture)?;
    let inbox = start_inbox()?;
    let sender = inbox.actor.clone();
    let started = HostWorkers::run(move |workers: &mut HostWorkers| {
      workers.start(String::from("camera-frames"), move || {
        let Ok(()) = read_frames(BufReader::new(pipe), &sender);
      })
    });
    let worker = match started {
      Ok(worker) => worker,
      Err(fault) => {
        let Ok(()) = HostWorkers::run(inbox.scope.close());
        return Err(fault);
      }
    };
    drop(worker);

    let Ok(started_at) =
      console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);

    Ok(Self {
      _capture: process,
      received: inbox.actor,
      scope: Some(inbox.scope),
      last_frame: started_at,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn frame(
    now: Instant,
  ) -> impl console_core_effect::portable::Effect<Option<StridedPixels>, io::Error, Self> {
    move |stream: &mut Self| stream.take_frame(now)
  }

  fn take_frame(&mut self, now: Instant) -> io::Result<Option<StridedPixels>> {
    let effects = self
      .received
      .send(CameraRequest::Take)
      .map_err(io::Error::other)?;

    match effects.into_iter().next() {
      Some(Receipt::Frame(frame)) => {
        self.last_frame = now;
        Ok(Some(frame))
      }
      Some(Receipt::Error(fault)) => Err(fault),
      None => {
        let elapsed = now.time_since_or_zero(self.last_frame);

        match elapsed.cmp(&FRAME_TIMEOUT) {
          Ordering::Equal | Ordering::Greater => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "camera did not send frames",
          )),
          Ordering::Less => Ok(None),
        }
      }
    }
  }
}

fn capture_frames(
  capture: &mut std::process::Command,
) -> io::Result<(BoundToParent, UnixStream)> {
  capture.args([
    "-map", "0:v:0",
    "-filter_threads", "1",
    "-vf", "scale=w='min(iw,1280)':h='min(ih,1280)':force_original_aspect_ratio=decrease:flags=fast_bilinear",
    "-fps_mode", "passthrough", "-threads", "1",
    "-c:v", "ppm", "-pix_fmt", "rgb24", "-f", "image2pipe", "pipe:1",
  ]);
  let (output, child_output) = UnixStream::pair()?;
  output.set_read_timeout(Some(FRAME_TIMEOUT))?;
  capture.stdout(Stdio::from(OwnedFd::from(child_output)));
  let started = LocalSupervision::run(supervision::alongside(capture));
  capture.stdout(Stdio::null());
  let process = started?;
  Ok((process, output))
}

impl Drop for Stream {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      Self::stop_inbox,
      self,
      "a stream abandoned before its close effect runs must still stop the inbox before releasing capture resources",
    );
  }
}

fn read_frames(pipe: impl io::BufRead, inbox: &Actor<Inbox>) -> Result<(), Never> {
  let stopped = iterate(pipe, |mut input| {
    let decoded = console_core_portable_pixmap_files::read_portable_pixmap(&mut input, MAX_FRAME);
    let request = match decoded {
      Ok(Some(frame)) => CameraRequest::Offer(frame),
      Ok(None) => CameraRequest::End(io::Error::other("camera stream ended")),
      Err(fault) => CameraRequest::End(fault),
    };
    let continues = matches!(request, CameraRequest::Offer(_));
    let submitted = inbox.send(request);

    Ok(match (submitted, continues) {
      (Ok(_receipt), true) => Step::Again(input),
      (Ok(_), false) | (Err(SendError::Closed), _) => Step::Halt(()),
      (
        Err(fault @ (SendError::Stopped(_) | SendError::TimedOut | SendError::MachineDefect(_))),
        _,
      ) => {
        console_core_logging::warn!("camera frame inbox: {fault}");
        Step::Halt(())
      }
    })
  });

  read_stopped(stopped)
}

fn read_stopped(
  stopped: core::result::Result<(), console_core_iteration::Endless>,
) -> Result<(), Never> {
  match stopped {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("camera frame reader: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn capture_nodes_use_their_own_capabilities() {
    let caps = QueryCapabilities {
      driver: [0; 16],
      card: [0; 32],
      bus_info: [0; 32],
      version: 0,
      capabilities: VIDEO_CAPTURE | STREAMING | DEVICE_CAPS,
      device_caps: 0,
      reserved: [0; 3],
    };
    let Ok(flags) = device_flags(&caps);
    assert_eq!(flags & VIDEO_CAPTURE, 0);
    let Ok(legacy_flags) = device_flags(&QueryCapabilities {
      capabilities: VIDEO_CAPTURE,
      ..caps
    });
    assert_eq!(legacy_flags, VIDEO_CAPTURE);
  }

  #[test]
  fn the_reader_keeps_the_latest_complete_frame() -> io::Result<()> {
    let size = Size {
      width: 2,
      height: 1,
    };
    let Ok(first) =
      console_core_portable_pixmap_files::portable_pixmap(size, &[5, 6, 7, 8, 9, 10]);
    let Ok(second) =
      console_core_portable_pixmap_files::portable_pixmap(size, &[11, 12, 13, 14, 15, 16]);
    let inbox = start_inbox()?;
    let input = [first, second].concat();
    let Ok(()) = read_frames(input.as_slice(), &inbox.actor);
    let newest = inbox.actor.send(CameraRequest::Take);
    let terminal = inbox.actor.send(CameraRequest::Take);
    let drained = inbox.actor.send(CameraRequest::Take);
    let Ok(()) = HostWorkers::run(inbox.scope.close());
    let last_frame = newest.map_err(io::Error::other)?;
    let ended = terminal.map_err(io::Error::other)?;
    let remaining = drained.map_err(io::Error::other)?;
    assert!(remaining.is_empty());

    check_last_frame(&last_frame, &ended)
  }

  #[cfg(test)]
  fn check_last_frame(last_frame: &Vec<Receipt>, ended: &Vec<Receipt>) -> io::Result<()> {
    match last_frame.as_slice() {
      [Receipt::Frame(pixels)] => assert_eq!(pixels.bytes, [11, 12, 13, 255, 14, 15, 16, 255]),
      _ => return Err(io::Error::other("latest camera frame was lost")),
    }

    match ended.as_slice() {
      [Receipt::Error(fault)] => assert_eq!(fault.to_string(), "camera stream ended"),
      _ => return Err(io::Error::other("camera fault was lost")),
    }

    Ok(())
  }

  #[test]
  #[ignore = "requires the desktop FFmpeg with the lavfi test source"]
  fn a_monochrome_stream_can_be_previewed_and_encoded() -> io::Result<()> {
    let Ok(mut capture) = Program::Ffmpeg.command();
    capture.args([
      "-nostdin",
      "-loglevel",
      "error",
      "-f",
      "lavfi",
      "-i",
      "testsrc=size=16x8:rate=10,format=gray",
      "-frames:v",
      "2",
    ]);
    let (_capture, pipe) = capture_frames(&mut capture)?;
    let mut source = BufReader::new(pipe);
    let decoded_frame =
      console_core_portable_pixmap_files::read_portable_pixmap(&mut source, MAX_FRAME)?;
    let frame = decoded_frame.ok_or_else(|| io::Error::other("no camera frame was decoded"))?;
    let size = Size {
      width: 16,
      height: 8,
    };
    let png = console_core_portable_network_graphics_files::encoded_rgba(size, &frame.bytes)
      .map_err(io::Error::other)?;
    let decoded =
      console_core_portable_network_graphics_files::decoded(&png).map_err(io::Error::other)?;
    assert_eq!(decoded.size, size);
    assert_eq!(decoded.bytes, frame.bytes);
    let (pixels, incomplete) = frame.bytes.as_chunks::<4>();
    assert!(incomplete.is_empty());
    assert!(
      pixels
        .iter()
        .all(|[red, green, blue, alpha]| { (&red, &green, &(*alpha)) == (&green, &blue, &255) })
    );
    Ok(())
  }
}
