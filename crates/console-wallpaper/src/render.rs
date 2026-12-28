//! Turning a source loop into the picture that goes on the screen.
//!
//! ffmpeg does the two things it is good at, decoding and encoding, and
//! everything between them is `loops`. The grade travels as a cube written by
//! `grade`, so the color decision is made in this repository's own terms and
//! then applied at ffmpeg's speed.
//!
//! Frames are taken from ffmpeg one at a time rather than collected. A whole
//! loop at the size of this screen is three gigabytes of raw pixels, and every
//! frame is wanted exactly once: to be compared with the one before it and then
//! never again.
//!
//! Nothing here writes a file. What comes back is the bytes of a picture, and
//! what to do with them is the caller's, because the same render runs against
//! the tree on a laptop and against `/usr/share/backgrounds` on the device.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_external_programs::Program;
use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, whole_u32};
use console_core_processes::pipe::LocalPipes;
use console_core_processes::pipe::TimedPipe;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Unpainted;
use crate::webp::{self, Frame};

use crate::loops::{self, Patch};
use crate::media_pipe::{FrameRead, LocalRenderPipes, Output, read_frame, write_frame};
use crate::units::{Fraction, Seconds};

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stir {
  pub rest_seconds: Seconds,
  pub seconds: Seconds,
  pub frames_per_second: u32,
  pub tolerance: u8,
  pub quality: u32,
}

impl Default for Stir {
  fn default() -> Self {
    Stir {
      rest_seconds: Seconds(0.0),
      seconds: Seconds(4.0),
      frames_per_second: 12,
      tolerance: 6,
      quality: 82,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loops {
  OverAndOver,
  AndRests,
}

impl Stir {
  pub fn loops(&self) -> Result<Loops, Never> {
    Ok(match self.rest_seconds.0.partial_cmp(&0.0) {
      Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => Loops::OverAndOver,
      Some(std::cmp::Ordering::Greater) | None => Loops::AndRests,
    })
  }

  pub fn frames(&self) -> Result<u32, Never> {
    whole_u32(self.seconds.0 * f64::from(self.frames_per_second))
  }

  pub fn each_milliseconds(&self) -> Result<u32, Never> {
    whole_u32(1000.0 / f64::from(self.frames_per_second))
  }

  pub fn opening_milliseconds(&self) -> Result<u32, Never> {
    let loops = self.loops()?;

    match loops {
      Loops::OverAndOver => self.each_milliseconds(),
      Loops::AndRests => whole_u32(self.rest_seconds.0 * 1000.0),
    }
  }
}

pub struct Rendered {
  pub animation: Vec<u8>,
  pub still: Vec<u8>,
  pub slice: (u32, u32),
  pub largest: Fraction,
}

fn decoding(
  source: &Path,
  cube: &Path,
  size: Size<u32>,
  stir: &Stir,
  slice: Option<(u32, u32)>,
) -> Result<Command, Never> {
  let filter = format!(
    "fps={fps},scale={wide}:{tall}:force_original_aspect_ratio=increase,crop={wide}:{tall},lut3d='{cube}'",
    fps = stir.frames_per_second,
    wide = size.width,
    tall = size.height,
    cube = cube.display()
  );
  let filter_2 = match slice {
    Some((from, to)) => format!("{filter},select='between(n\\,{from}\\,{to})',setpts=N/TB"),
    None => filter,
  };

  let Ok(mut asking) = Program::Ffmpeg.command();

  asking
    .args(["-hide_banner", "-loglevel", "error", "-i"])
    .arg(source)
    .args(["-vf", &filter_2, "-fps_mode", "passthrough"])
    .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]);

  Ok(asking)
}

const MAX_FRAME_BYTES: u64 = 1 << 30;

#[cfg_attr(
  dylint_lib = "explicit088_no_arriving_length",
  expect(
    explicit088_no_arriving_length,
    reason = "the RGB byte count is checked against MAX_FRAME_BYTES before reserving memory"
  )
)]
fn frame_buffer(size: Size<u32>) -> Result<Vec<u8>, Unpainted> {
  let bytes = u64::from(size.width)
    .within_limits_multiply(u64::from(size.height))
    .within_limits_multiply(3);

  match (bytes, bytes.cmp(&MAX_FRAME_BYTES)) {
    (0, _) | (_, std::cmp::Ordering::Greater) => return Err(Unpainted::FrameBytes(bytes)),
    (1.., std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {}
  }

  let Ok(room) = index(bytes);
  let mut frame = Vec::new();
  frame
    .try_reserve_exact(room)
    .map_err(Unpainted::FrameMemory)?;
  frame.extend(std::iter::repeat_n(0, room));

  Ok(frame)
}

struct Decode<'a> {
  source: &'a Path,
  cube: &'a Path,
  size: Size<u32>,
  stir: &'a Stir,
  slice: Option<(u32, u32)>,
}

fn each_frame<T>(
  decode: &Decode<'_>,
  into: &mut T,
  take: impl Fn(&mut T, &[u8]) -> Result<(), Unpainted>,
) -> Result<u32, Unpainted> {
  let frame = frame_buffer(decode.size)?;
  let Ok(mut command) = decoding(
    decode.source,
    decode.cube,
    decode.size,
    decode.stir,
    decode.slice,
  );
  command.stdout(Stdio::piped()).stderr(Stdio::piped());
  let mut child = console_operating_system::Effect::run(alongside(), &mut command)
    .map_err(Unpainted::NoFfmpeg)?;
  let mut output = LocalPipes::run(Output::take(&mut child))?;
  let count = pull_frames(&mut output, frame, into, &take)?;

  finish_decode(decode.source, &mut child, &output, count)
}

fn pull_frames<T>(
  output: &mut Output,
  frame: Vec<u8>,
  into: &mut T,
  take: &impl Fn(&mut T, &[u8]) -> Result<(), Unpainted>,
) -> Result<u32, Unpainted> {
  let read = console_core_iteration::iterate((output, frame, into, 0_u32), |state| {
    frame_arrived(state, take)
  });

  match read {
    Ok(counted) => counted,
    Err(endless) => Err(Unpainted::Stopped(std::io::Error::other(endless))),
  }
}

fn frame_arrived<'a, T, F>(
  state: (&'a mut Output, Vec<u8>, &'a mut T, u32),
  take: &F,
) -> Result<Step<(&'a mut Output, Vec<u8>, &'a mut T, u32), Result<u32, Unpainted>>, Never>
where
  F: Fn(&mut T, &[u8]) -> Result<(), Unpainted>,
{
  let (out, mut pixels, written, count) = state;

  Ok(match LocalRenderPipes::run(read_frame(out, &mut pixels)) {
    Ok(FrameRead::Whole) => taken_frame(out, pixels, written, count, take)?,
    Ok(FrameRead::Eof) => Step::Halt(Ok(count)),
    Err(fault) => Step::Halt(Err(Unpainted::Stopped(fault))),
  })
}

fn taken_frame<'a, T, F>(
  out: &'a mut Output,
  pixels: Vec<u8>,
  written: &'a mut T,
  count: u32,
  take: &F,
) -> Result<Step<(&'a mut Output, Vec<u8>, &'a mut T, u32), Result<u32, Unpainted>>, Never>
where
  F: Fn(&mut T, &[u8]) -> Result<(), Unpainted>,
{
  Ok(match take(written, &pixels) {
    Ok(()) => Step::Again((out, pixels, written, count.within_limits_add(1))),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

fn finish_decode(
  source: &Path,
  child: &mut BoundToParent,
  output: &Output,
  count: u32,
) -> Result<u32, Unpainted> {
  let ended =
    console_waiting::clock::LiveClock::run(child.wait()).map_err(Unpainted::Unfinished)?;

  accepted(source, output, ended.code(), count)
}

fn accepted(
  source: &Path,
  output: &Output,
  code: Option<i32>,
  count: u32,
) -> Result<u32, Unpainted> {
  match code {
    Some(0) => counted(source, count),
    Some(_) | None => {
      let Ok(diagnostic) = output.details();

      Err(Unpainted::Rejected(source.to_path_buf(), diagnostic))
    }
  }
}

fn counted(source: &Path, count: u32) -> Result<u32, Unpainted> {
  match count {
    0 => Err(Unpainted::DecodedToNothing(source.to_path_buf())),
    _ => Ok(count),
  }
}

fn encode(pixels: &[u8], size: Size<u32>, quality: u32) -> Result<Vec<u8>, Unpainted> {
  let mut child = start_encoder(size, quality)?;
  let (output, bytes) = feed_encoder(&mut child, pixels)?;

  finish_encoder(&mut child, &output, bytes)
}

fn start_encoder(
  size: Size<u32>,
  quality: u32,
) -> Result<console_operating_system::program_lifetime::BoundToParent, Unpainted> {
  let Ok(mut starting) = Program::Ffmpeg.command();

  starting
    .args([
      "-hide_banner",
      "-loglevel",
      "error",
      "-f",
      "rawvideo",
      "-pix_fmt",
      "rgb24",
      "-s",
      &format!("{}x{}", size.width, size.height),
      "-i",
      "pipe:0",
      "-c:v",
      "libwebp",
      "-quality",
      &quality.to_string(),
      "-frames:v",
      "1",
      "-f",
      "webp",
      "pipe:1",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

  console_operating_system::Effect::run(alongside(), &mut starting).map_err(Unpainted::NoFfmpeg)
}

fn feed_encoder(
  child: &mut console_operating_system::program_lifetime::BoundToParent,
  pixels: &[u8],
) -> Result<(Output, Vec<u8>), Unpainted> {
  let Ok(stdin) = child.take_stdin();
  let input = stdin.ok_or(Unpainted::NoPipeIn)?;
  let writer =
    LocalPipes::run(TimedPipe::new(OwnedFd::from(input))).map_err(Unpainted::Untaken)?;
  let mut output = LocalPipes::run(Output::take(child))?;

  LocalPipes::run(write_frame(&writer, pixels)).map_err(Unpainted::Untaken)?;
  drop(writer);
  let bytes = encoded_bytes(&mut output)?;

  Ok((output, bytes))
}

fn finish_encoder(
  child: &mut console_operating_system::program_lifetime::BoundToParent,
  output: &Output,
  bytes: Vec<u8>,
) -> Result<Vec<u8>, Unpainted> {
  let status =
    console_waiting::clock::LiveClock::run(child.wait()).map_err(Unpainted::Unfinished)?;

  match status.code() {
    Some(0) => Ok(bytes),
    Some(_) | None => {
      let Ok(diagnostic) = output.details();

      Err(Unpainted::RefusedAFrame(diagnostic))
    }
  }
}

fn encoded_bytes(output: &mut Output) -> Result<Vec<u8>, Unpainted> {
  let collected = console_core_iteration::iterate((output, Vec::new()), collect_chunk);

  match collected {
    Ok(collected_2) => collected_2,
    Err(endless) => Err(Unpainted::Stopped(std::io::Error::other(endless))),
  }
}

fn collect_chunk(
  state: (&mut Output, Vec<u8>),
) -> Result<Step<(&mut Output, Vec<u8>), Result<Vec<u8>, Unpainted>>, Never> {
  let (out, bytes) = state;
  let mut incoming = [0; 8192];
  let observed = match LocalRenderPipes::run(out.read(&mut incoming)) {
    Ok(0) => return Ok(Step::Halt(Ok(bytes))),
    Ok(observed) => observed,
    Err(fault) => return Ok(Step::Halt(Err(Unpainted::Stopped(fault)))),
  };

  keep_chunk(out, bytes, &incoming, observed)
}

fn keep_chunk<'a>(
  out: &'a mut Output,
  mut bytes: Vec<u8>,
  incoming: &[u8],
  observed: u32,
) -> Result<Step<(&'a mut Output, Vec<u8>), Result<Vec<u8>, Unpainted>>, Never> {
  let Ok(amount) = index(observed);
  let Ok(held) = fitted::<_, u64>(bytes.len());
  let total = held.within_limits_add(u64::from(observed));

  match total.cmp(&MAX_FRAME_BYTES) {
    std::cmp::Ordering::Greater => return Ok(Step::Halt(Err(Unpainted::FrameBytes(total)))),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
  }

  match incoming.get(..amount) {
    Some(part) => {
      bytes.extend_from_slice(part);

      Ok(Step::Again((out, bytes)))
    }
    None => Ok(Step::Halt(Err(Unpainted::CutShort))),
  }
}

fn slice(source: &Path, cube: &Path, stir: &Stir) -> Result<(u32, u32), Unpainted> {
  const LOOKING: Size<u32> = Size {
    width: 240,
    height: 150,
  };

  let mut small = Vec::new();
  let decode = Decode {
    source,
    cube,
    size: LOOKING,
    stir,
    slice: None,
  };
  let count = each_frame(&decode, &mut small, |small_2, frame| {
    small_2.push(frame.to_vec());

    Ok(())
  })?;

  let Ok(loops) = stir.loops();

  match loops {
    Loops::OverAndOver => Ok((0, count.within_limits_subtract(1))),
    Loops::AndRests => {
      let Ok(frames) = stir.frames();

      let Ok(slice) = loops::stir(&small, frames);

      Ok(slice)
    }
  }
}

#[derive(Default)]
struct Rendering {
  written: Vec<Frame>,
  before: Option<Vec<u8>>,
  largest: u64,
  carried: u32,
}

enum FrameUpdate {
  Written,
  Unchanged,
}

pub fn render(
  source: &Path,
  cube: &Path,
  size: Size<u32>,
  stir: &Stir,
) -> Result<Rendered, Unpainted> {
  let slice = slice(source, cube, stir)?;
  let mut rendering = Rendering::default();
  let decode = Decode {
    source,
    cube,
    size,
    stir,
    slice: Some(slice),
  };
  each_frame(&decode, &mut rendering, |rendering_2, frame| {
    record_frame(rendering_2, frame, size, stir)
  })?;

  finish_render(rendering, size, slice)
}

fn record_frame(
  rendering: &mut Rendering,
  frame: &[u8],
  size: Size<u32>,
  stir: &Stir,
) -> Result<(), Unpainted> {
  let wrote = note_frame(rendering, frame, size, stir)?;
  let Ok(each) = stir.each_milliseconds();

  match wrote {
    FrameUpdate::Written => {}
    FrameUpdate::Unchanged => rendering.carried = rendering.carried.within_limits_add(each),
  }

  rendering.before = Some(frame.to_vec());

  Ok(())
}

fn note_frame(
  rendering: &mut Rendering,
  frame: &[u8],
  size: Size<u32>,
  stir: &Stir,
) -> Result<FrameUpdate, Unpainted> {
  let previous = rendering.before.clone();

  match previous.as_deref() {
    None => opening_frame(rendering, frame, size, stir),
    Some(was) => changed_frame(rendering, was, frame, size, stir),
  }
}

fn opening_frame(
  rendering: &mut Rendering,
  frame: &[u8],
  size: Size<u32>,
  stir: &Stir,
) -> Result<FrameUpdate, Unpainted> {
  let picture = encode(frame, size, stir.quality)?;
  let Ok(opening) = stir.opening_milliseconds();
  let Ok(width) = fitted(size.width);
  let Ok(height) = fitted(size.height);

  rendering.written.push(Frame {
    x: 0,
    y: 0,
    width,
    height,
    milliseconds: opening,
    picture,
  });

  Ok(FrameUpdate::Written)
}

fn changed_frame(
  rendering: &mut Rendering,
  was: &[u8],
  frame: &[u8],
  size: Size<u32>,
  stir: &Stir,
) -> Result<FrameUpdate, Unpainted> {
  let Ok(moved) = loops::changed(was, frame, size.width, stir.tolerance);

  match moved {
    None => Ok(FrameUpdate::Unchanged),
    Some(patch) => patched_frame(rendering, frame, size.width, stir, patch),
  }
}

fn patched_frame(
  rendering: &mut Rendering,
  frame: &[u8],
  width: u32,
  stir: &Stir,
  patch: Patch,
) -> Result<FrameUpdate, Unpainted> {
  let Ok(cut) = loops::cut(frame, width, &patch);
  let picture = encode(
    &cut,
    Size {
      width: patch.width,
      height: patch.height,
    },
    stir.quality,
  )?;
  let Ok(area) = patch.area();
  let Ok(each) = stir.each_milliseconds();
  let Ok(x) = fitted(patch.x);
  let Ok(y) = fitted(patch.y);
  let Ok(across) = fitted(patch.width);
  let Ok(down) = fitted(patch.height);

  rendering.largest = rendering.largest.max(area);
  rendering.written.push(Frame {
    x,
    y,
    width: across,
    height: down,
    milliseconds: each.within_limits_add(std::mem::take(&mut rendering.carried)),
    picture,
  });

  Ok(FrameUpdate::Written)
}

fn finish_render(
  rendering: Rendering,
  size: Size<u32>,
  slice: (u32, u32),
) -> Result<Rendered, Unpainted> {
  let Rendering {
    mut written,
    largest,
    carried,
    before: _,
  } = rendering;

  match written.first_mut() {
    Some(first) => first.milliseconds = first.milliseconds.within_limits_add(carried),
    None => {}
  }

  let animation = animated(&written, size)?;
  let still = still_of(&written)?;
  let Ok(fraction) = coverage(largest, size);

  Ok(Rendered {
    animation,
    still,
    slice,
    largest: fraction,
  })
}

fn animated(written: &[Frame], size: Size<u32>) -> Result<Vec<u8>, Unpainted> {
  let Ok(wide) = fitted(size.width);
  let Ok(tall) = fitted(size.height);

  webp::animation(
    Size {
      width: wide,
      height: tall,
    },
    written,
  )
}

fn still_of(written: &[Frame]) -> Result<Vec<u8>, Unpainted> {
  written
    .first()
    .map(|frame| frame.picture.clone())
    .ok_or(Unpainted::NothingRendered)
}

fn coverage(largest: u64, size: Size<u32>) -> Result<Fraction, Never> {
  let Ok(whole) = Patch::whole(size);
  let Ok(area) = whole.area();
  let Ok(most) = largest.float();
  let Ok(whole_2) = area.float();

  Ok(Fraction(most / whole_2))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[ignore = "requires the desktop ffmpeg with the libwebp encoder"]
  fn a_fixture_frame_finishes_after_the_encoder_input_closes() -> Result<(), Unpainted> {
    let encoded = encode(
      &[128; 12],
      console_core_geometry::Size {
        width: 2,
        height: 2,
      },
      82,
    )?;

    assert!(encoded.starts_with(b"RIFF"));

    Ok(())
  }

  #[test]
  fn a_stir_is_as_many_frames_as_its_length_and_rate_make() {
    let stir = Stir {
      seconds: Seconds(4.0),
      frames_per_second: 12,
      ..Stir::default()
    };
    assert_eq!(stir.frames(), Ok(48));
    assert_eq!(stir.each_milliseconds(), Ok(83));
  }

  #[test]
  fn a_picture_that_does_not_rest_loops() {
    let stir = Stir {
      rest_seconds: Seconds(0.0),
      ..Stir::default()
    };
    assert_eq!(stir.loops(), Ok(Loops::OverAndOver));
    assert_eq!(stir.opening_milliseconds(), stir.each_milliseconds());
  }

  #[test]
  fn a_rest_is_a_frame_duration_like_any_other() {
    let stir = Stir {
      rest_seconds: Seconds(90.0),
      ..Stir::default()
    };
    assert_eq!(stir.loops(), Ok(Loops::AndRests));
    assert_eq!(stir.opening_milliseconds(), Ok(90_000));
  }

  #[test]
  fn a_rest_below_nothing_is_no_rest() {
    assert_eq!(
      Stir {
        rest_seconds: Seconds(-1.0),
        ..Stir::default()
      }
      .loops(),
      Ok(Loops::OverAndOver)
    );
  }
}
