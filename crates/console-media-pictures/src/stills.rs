//! What nothing in this process reads yet, handed to ffmpeg.
//!
//! HEIF and AVIF, which is what a phone camera writes, and TIFF, are still
//! read by ffmpeg, as is a film in a container the film reader does not open.
//! They were all read that way until the decoders in this crate and in
//! `console-media-film-decoding` took over everything else, and this is what is
//! left of that path: ffprobe says how large the picture is, and ffmpeg is
//! handed the exact width and height to draw it at, so the run that comes back
//! is the size this crate already said it would be and a short one is a fault.
//! It goes when a HEIF item reader and a TIFF reader are written here.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract};
use std::cmp::Ordering;
use std::path::Path;
use std::process::Stdio;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_geometry::Size;
use console_core_shapes::Pixels;

use console_core_pixel_buffers::BYTES_PER_PIXEL;

use crate::{PictureError, PictureSources, fit_within};

pub(crate) fn measured(
  at: &Path,
  sources: &mut impl PictureSources,
) -> Result<Option<Size<u32>>, PictureError> {
  let Ok(mut asking) = Program::Ffprobe.command();

  asking
    .args([
      "-v",
      "error",
      "-select_streams",
      "v:0",
      "-show_entries",
      "stream=width,height",
    ])
    .args(["-of", "csv=p=0"])
    .arg(at);
  let said = sources
    .capture(&mut asking)
    .map_err(|fault| PictureError::Query("ffprobe", fault))?;

  match said.status.code() {
    Some(0) => {}
    Some(_) | None => return Ok(None),
  }

  let stdout = match std::str::from_utf8(&said.stdout) {
    Ok(text) => text,
    Err(fault) => {
      return Err(PictureError::Unmeasured(
        at.to_path_buf(),
        fault.to_string(),
      ));
    }
  };
  let printed = stdout.trim();

  measured_with_printed(at, printed)
}

fn measured_with_printed(at: &Path, printed: &str) -> Result<Option<Size<u32>>, PictureError> {
  let (wide, tall) = match (printed.split_once(','), printed.is_empty()) {
    (Some((wide, tall)), _) => (wide.trim(), tall.trim()),
    (None, true) => return Ok(None),
    (None, false) => {
      return Err(PictureError::Unmeasured(
        at.to_path_buf(),
        printed.to_string(),
      ));
    }
  };

  match (wide.parse::<u32>(), tall.parse::<u32>()) {
    (Ok(wide_2), Ok(tall_2)) => Ok(Some(Size {
      width: wide_2,
      height: tall_2,
    })),
    (Err(_), _) | (_, Err(_)) => Err(PictureError::Unmeasured(
      at.to_path_buf(),
      printed.to_string(),
    )),
  }
}

pub(crate) fn fitted(
  at: &Path,
  within: Size<u32>,
  sources: &mut impl PictureSources,
) -> Result<Option<Pixels>, PictureError> {
  let measured = measured(at, sources)?;

  let had = match measured {
    Some(had) => had,
    None => return Ok(None),
  };

  let Ok(made) = fit_within(had, within);
  let Size {
    width: wide,
    height: tall,
  } = made;
  let drawn = drawn(at, &format!("scale={wide}:{tall}"), sources)?;

  fitted_with_drawn(at, made, drawn)
}

fn fitted_with_drawn(
  at: &Path,
  made: Size<u32>,
  drawn: Option<Vec<u8>>,
) -> Result<Option<Pixels>, PictureError> {
  match drawn {
    Some(bytes) => pixels(at, (made, bytes)),
    None => Ok(None),
  }
}

pub(crate) fn squared(
  at: &Path,
  size: Size<u32>,
  sources: &mut impl PictureSources,
) -> Result<Option<Pixels>, PictureError> {
  let measured = measured(at, sources)?;

  let had = match measured {
    Some(had) => had,
    None => return Ok(None),
  };

  let side = had.width.min(had.height);
  let left = had
    .width
    .within_limits_subtract(side)
    .within_limits_divide(2);
  let top = had
    .height
    .within_limits_subtract(side)
    .within_limits_divide(2);
  let Size {
    width: wide,
    height: tall,
  } = size;
  let drawn = drawn(
    at,
    &format!("crop={side}:{side}:{left}:{top},scale={wide}:{tall}"),
    sources,
  )?;

  squared_with_drawn(at, size, drawn)
}

fn squared_with_drawn(
  at: &Path,
  size: Size<u32>,
  drawn: Option<Vec<u8>>,
) -> Result<Option<Pixels>, PictureError> {
  match drawn {
    Some(bytes) => pixels(at, (size, bytes)),
    None => Ok(None),
  }
}

fn drawn(
  at: &Path,
  filter: &str,
  sources: &mut impl PictureSources,
) -> Result<Option<Vec<u8>>, PictureError> {
  let Ok(mut asking) = Program::Ffmpeg.command();

  asking
    .args(["-v", "error", "-i"])
    .arg(at)
    .args(["-vf", filter, "-frames:v", "1"])
    .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
    .stderr(Stdio::piped());
  let said = sources
    .capture(&mut asking)
    .map_err(|fault| PictureError::Query("ffmpeg", fault))?;

  Ok(match said.status.code() {
    Some(0) => Some(said.stdout),
    Some(_) | None => None,
  })
}

fn pixels(at: &Path, drawn: (Size<u32>, Vec<u8>)) -> Result<Option<Pixels>, PictureError> {
  let (made, bytes) = drawn;
  let wanted = u64::from(made.width)
    .within_limits_multiply(u64::from(BYTES_PER_PIXEL))
    .within_limits_multiply(u64::from(made.height));
  let Ok(got) = console_core_number_conversion::fitted::<_, u64>(bytes.len());

  match got.cmp(&wanted) {
    Ordering::Equal => {}
    Ordering::Less | Ordering::Greater => {
      return Err(PictureError::Short {
        of: at.to_path_buf(),
        wanted,
        got,
      });
    }
  }

  let Ok(pixels) = Pixels::packed(made, bytes);

  Ok(Some(pixels))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_never::Never;

  #[test]
  fn a_file_ffmpeg_cannot_read_is_no_picture() -> Result<(), Never> {
    let at = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let measured = measured(&at, &mut crate::LocalPictureSources);

    assert!(matches!(measured, Ok(None)), "{measured:?}");

    Ok(())
  }
}
