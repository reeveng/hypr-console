//! Portable pixmaps and a hosted adapter for bounded image streams.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsMultiply;
extern crate alloc;
#[cfg(feature = "stream")]
extern crate std;

use alloc::{format, vec::Vec};
#[cfg(feature = "stream")]
use console_core_bounded_reads::{Line, LineEnding};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_pixel_buffers::StridedPixels;
#[cfg(feature = "stream")]
use std::io::{self, BufRead, Read};

#[cfg(feature = "stream")]
const MAX_STREAM_RASTER_BYTES: u64 = 128 * 1024 * 1024;

struct ImageHeader<'a> {
  size: Size<u32>,
  pixels: &'a [u8],
}

fn portable_pixmap_header(bytes: &[u8]) -> Result<Option<ImageHeader<'_>>, Never> {
  Ok(bytes.strip_prefix(b"P6").and_then(|fields| {
    let mut numbers = [0; 3];
    let raster = numbers.iter_mut().try_fold(fields, |remaining, number| {
      let mut parts = remaining
        .trim_ascii_start()
        .splitn(2, u8::is_ascii_whitespace);
      let word = parts.next()?;
      let after = parts.next()?;
      *number = match core::str::from_utf8(word).map(str::parse::<u32>) {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(_not_a_number)) => return None,
        Err(_not_text) => return None,
      };

      Some(after)
    });

    match (numbers, raster) {
      ([width, height, 255], Some(pixels)) => Some(ImageHeader {
        size: Size { width, height },
        pixels,
      }),
      _ => None,
    }
  }))
}

pub fn portable_pixmap(size: Size<u32>, rgb: &[u8]) -> Result<Vec<u8>, Never> {
  let mut made = format!("P6\n{} {}\n255\n", size.width, size.height).into_bytes();

  made.extend_from_slice(rgb);

  Ok(made)
}

pub fn from_portable_pixmap(bytes: &[u8]) -> Result<Option<StridedPixels>, Never> {
  let Ok(parsed) = portable_pixmap_header(bytes);
  let ImageHeader { size, pixels } = match parsed {
    Some(header) => header,
    None => return Ok(None),
  };
  let wanted = u64::from(size.width)
    .within_limits_multiply(3)
    .within_limits_multiply(u64::from(size.height));
  let Ok(got) = console_core_number_conversion::fixed_index(pixels.len());

  match ::core::cmp::PartialOrd::partial_cmp(&(got), &(wanted)) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
      expand_rgb(size, pixels).map(Some)
    }
    Some(::core::cmp::Ordering::Less) | None => Ok(None),
  }
}

fn expand_rgb(size: Size<u32>, rgb: &[u8]) -> Result<StridedPixels, Never> {
  let mut rgba = Vec::new();

  for pixel in rgb.as_chunks::<3>().0 {
    rgba.extend_from_slice(pixel);
    rgba.push(u8::MAX);
  }

  StridedPixels::packed(size, rgba)
}

#[cfg(feature = "stream")]
pub fn read_portable_pixmap(
  reader: &mut impl BufRead,
  limit: Size<u32>,
) -> io::Result<Option<StridedPixels>> {
  let mut header_bytes = Vec::new();
  let Ok(mut field) = Line::new(64, LineEnding::Required);

  for line in 0..3 {
    let read = console_core_bounded_reads::Effect::run(field.read(), reader)?;

    match (read, line) {
      (None, 0) => return Ok(None),
      (None, _) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
      (Some(bytes), _) => {
        header_bytes.extend_from_slice(bytes);
        header_bytes.push(b'\n');
      }
    }

    let Ok(()) = field.clear();
  }

  let Ok(header) = portable_pixmap_header(&header_bytes);
  let ImageHeader { size, pixels } =
    header.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid pixmap header"))?;
  let Size { width, height } = size;
  let size_is_valid = match pixels {
    [] => [(width, limit.width), (height, limit.height)]
      .into_iter()
      .all(|(side, maximum)| (1..=maximum).contains(&side)),
    _ => false,
  };

  (size_is_valid).then_some(()).ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidData,
      "invalid pixmap dimensions or header",
    )
  })?;

  let pixel_count = u64::from(width).within_limits_multiply(u64::from(height));
  let bytes = pixel_count
    .checked_mul(3)
    .ok_or(io::ErrorKind::InvalidData)?;
  let bounded = bytes.min(MAX_STREAM_RASTER_BYTES);

  (bounded == bytes)
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::FileTooLarge))?;

  let Ok(expected) = console_core_number_conversion::fitted::<_, u32>(bounded);
  let mut payload = reader.take(bounded);
  let frame =
    console_core_bounded_reads::run(&mut payload, console_core_bounded_reads::bytes(expected))?;

  match payload.limit() {
    0 => {
      let Ok(decoded) = expand_rgb(size, &frame);
      Ok(Some(decoded))
    }
    _ => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
  }
}
