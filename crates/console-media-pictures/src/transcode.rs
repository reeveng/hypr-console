//! Fit, transform, and encode pictures with composable effects or a staged driver.
//!
//! ```no_run
//! use std::path::Path;
//! use console_operating_system_workers::Cores;
//! use console_core_geometry::Size;
//! use console_media_pictures::{Effect, LocalPictureSources};
//! use console_media_pictures::transcode::{Encoding, encode, grayscale, load};
//!
//! # fn main() -> Result<(), console_media_pictures::transcode::Error> {
//! let Ok(cores) = Cores::one();
//! let photo = load(cores, Path::new("photo.jpg"), Size { width: 800, height: 600 });
//! let png = LocalPictureSources::run(
//!   photo.pipe(grayscale).pipe(|photo| encode(photo, Encoding::Png)),
//! )?;
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::path::Path;

use console_operating_system_workers::Cores;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_pixel_buffers::{BYTES_PER_PIXEL, grayscale_rgba, rgba_pixels_mut};
use console_core_raster_image_decoding::{EncodeError, encoded};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

use crate::{Bitmap, Effect, PictureError, PictureSources, decoded};
pub use console_core_raster_image_decoding::{Encoding, Quality};

#[doc = "Load a fitted picture into tightly packed RGBA8 rows."]
#[must_use = "this effect does nothing until it is run"]
pub fn load<Dependency: PictureSources>(
  cores: Cores,
  source: &Path,
  within: Size<u32>,
) -> impl crate::Effect<Bitmap, Error, Dependency> {
  move |sources: &mut Dependency| {
    let decoded_pixels = decoded(cores, source, within)
      .run(sources)
      .map_err(Error::Decode)?;
    let pixels = decoded_pixels.ok_or(Error::NoPicture)?;
    let Ok(size) = pixels.size();
    let packed = size
      .width
      .checked_mul(BYTES_PER_PIXEL)
      .ok_or(Error::Strided)?;
    (packed == pixels.stride)
      .then_some(())
      .ok_or(Error::Strided)?;

    Ok(Bitmap {
      size,
      bytes: pixels.bytes,
    })
  }
}

#[doc = "Pipe a picture through a grayscale conversion. Alpha is preserved."]
#[must_use = "this effect does nothing until it is run"]
pub fn grayscale<Dependency: ?Sized, Fault>(
  photo: impl crate::Effect<Bitmap, Fault, Dependency>,
) -> impl crate::Effect<Bitmap, Fault, Dependency> {
  photo.map(|bitmap| {
    let Ok(gray) = grayscale_pixels(bitmap);

    gray
  })
}

#[doc = "Pipe a picture into the requested raster encoder."]
#[must_use = "this effect does nothing until it is run"]
pub fn encode<Dependency: ?Sized>(
  photo: impl crate::Effect<Bitmap, Error, Dependency>,
  encoding: Encoding,
) -> impl crate::Effect<Vec<u8>, Error, Dependency> {
  move |services: &mut Dependency| {
    let bitmap = photo.run(services)?;
    write(&bitmap, encoding)
  }
}

fn write(photo: &Bitmap, encoding: Encoding) -> Result<Vec<u8>, Error> {
  encoded(photo.size, &photo.bytes, encoding).map_err(Error::Encode)
}

fn grayscale_pixels(mut photo: Bitmap) -> Result<Bitmap, Never> {
  let Ok(pixels) = rgba_pixels_mut(&mut photo.bytes);
  let Ok(()) = grayscale_rgba(pixels);

  Ok(photo)
}

#[derive(Clone, Copy)]
pub enum Tone {
  Color,
  Grayscale,
}

#[doc = "A conversion can borrow its path inline or carry an owned path across a queue."]
pub struct Transcode<Source> {
  pub source: Source,
  pub within: Size<u32>,
  pub cores: Cores,
  pub encoding: Encoding,
  pub tone: Tone,
}

#[derive(Debug)]
pub enum Error {
  Decode(PictureError),
  Encode(EncodeError),
  NoPicture,
  Strided,
  Incomplete,
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Decode(error) => write!(out, "reading the picture: {error}"),
      Self::Encode(error) => write!(out, "encoding the picture: {error}"),
      Self::NoPicture => out.write_str("the source did not contain a picture"),
      Self::Strided => out.write_str("the picture encoder needs packed RGBA rows"),
      Self::Incomplete => out.write_str("the picture conversion did not finish"),
    }
  }
}

impl std::error::Error for Error {}

pub enum State {
  Decoding { encoding: Encoding, tone: Tone },
  Transforming(Encoding),
  Encoding,
  Finished(Result<Vec<u8>, Error>),
}

pub enum Work<Source> {
  Decode {
    source: Source,
    within: Size<u32>,
    cores: Cores,
  },
  Grayscale(Bitmap),
  Encode {
    pixels: Bitmap,
    encoding: Encoding,
  },
}

pub enum Reply {
  Decoded(Result<Bitmap, Error>),
  Transformed(Bitmap),
  Encoded(Result<Vec<u8>, Error>),
}

impl<Source> EffectDependencies for Work<Source> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Decode { .. } => &[Service::FileSystem, Service::Compute, Service::Process],
      Self::Grayscale(_) | Self::Encode { .. } => &[Service::Compute],
    })
  }
}

#[doc = "Owner = one transcoding job owns the source and decoded pixels"]
#[doc = "Lifetime = 1 turn per codec result"]
#[doc = "Cost = 1 codec operation per turn"]
#[doc = "Failure = return the decode or encode fault"]
#[doc = "Recovery = start a fresh job for another source"]
#[doc = "Late events = ignore results outside their codec phase"]
#[doc = "Authorize Initialize by picture encoder -> Decode"]
#[doc = "Authorize Decoded by decoder -> Grayscale, Encode"]
#[doc = "Authorize Encoded by encoder -> none"]
#[doc = "Authorize Transformed by pixel transform -> Encode"]
impl<Source: Clone> SingleEffectMachine for Transcode<Source> {
  type Input = Self;
  type State = State;
  type Request = Reply;
  type Effect = Work<Source>;

  fn initialize(
    input: &Self,
    previous: Option<State>,
  ) -> Result<SingleTransition<State, Work<Source>>, Never> {
    Ok(match previous {
      Some(state) => SingleTransition {
        state,
        effect: None,
      },
      None => SingleTransition {
        state: State::Decoding {
          encoding: input.encoding,
          tone: input.tone,
        },
        effect: Some(Work::Decode {
          source: input.source.clone(),
          within: input.within,
          cores: input.cores,
        }),
      },
    })
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Work<Source>>, Never> {
    let next = match (state, reply) {
      (
        State::Decoding {
          encoding,
          tone: Tone::Grayscale,
        },
        Reply::Decoded(Ok(pixels)),
      ) => {
        return Ok(SingleTransition {
          state: State::Transforming(encoding),
          effect: Some(Work::Grayscale(pixels)),
        });
      }
      (
        State::Decoding {
          encoding,
          tone: Tone::Color,
        },
        Reply::Decoded(Ok(pixels)),
      )
      | (State::Transforming(encoding), Reply::Transformed(pixels)) => {
        return Ok(SingleTransition {
          state: State::Encoding,
          effect: Some(Work::Encode { pixels, encoding }),
        });
      }
      (State::Decoding { .. }, Reply::Decoded(Err(error))) => State::Finished(Err(error)),
      (State::Encoding, Reply::Encoded(bytes)) => State::Finished(bytes),
      (unchanged, Reply::Decoded(_) | Reply::Transformed(_) | Reply::Encoded(_)) => unchanged,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

impl<Source: AsRef<Path>> Work<Source> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn perform<Dependency: PictureSources>(
    self,
  ) -> impl crate::Effect<Reply, Never, Dependency> {
    move |sources: &mut Dependency| {
      Ok(match self {
        Self::Decode {
          source,
          within,
          cores,
        } => Reply::Decoded(load(cores, source.as_ref(), within).run(sources)),
        Self::Grayscale(pixels) => {
          let Ok(gray) = grayscale_pixels(pixels);

          Reply::Transformed(gray)
        }
        Self::Encode { pixels, encoding } => Reply::Encoded(write(&pixels, encoding)),
      })
    }
  }
}

impl<Source: AsRef<Path> + Clone> Transcode<Source> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn effect<Dependency: PictureSources>(
    self,
  ) -> impl crate::Effect<Vec<u8>, Error, Dependency> {
    const PIPELINE_STEPS: u32 = 3;

    move |sources: &mut Dependency| match Self::program(self, None, PIPELINE_STEPS, Work::perform)
      .run(sources)
    {
      Ok(State::Finished(result)) => result,
      Ok(State::Decoding { .. } | State::Transforming(_) | State::Encoding) | Err(_) => {
        Err(Error::Incomplete)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::LocalPictureSources;
  use console_core_raster_image_decoding::{DecodeMode, Format};

  #[test]
  fn an_unreadable_picture_finishes_without_scheduling_encoding() -> Result<(), Never> {
    for tone in [Tone::Color, Tone::Grayscale] {
      let state = State::Decoding {
        encoding: Encoding::Png,
        tone,
      };
      let Ok(turn) = Transcode::<&Path>::handle(state, Reply::Decoded(Err(Error::NoPicture)));
      assert!(turn.effect.is_none());
      assert!(matches!(turn.state, State::Finished(Err(Error::NoPicture))));
    }

    Ok(())
  }

  #[test]
  fn grayscale_pipe_and_staged_conversion_produce_the_same_png()
  -> Result<(), Box<dyn std::error::Error>> {
    let source = Path::new(concat!(
      env!("CARGO_MANIFEST_DIR"),
      "/../console-core-portable-network-graphics-files/tests/pictures/rgba-8.png"
    ));
    let within = Size {
      width: 64,
      height: 64,
    };
    let Ok(cores) = Cores::one();
    let input = check_piped(source, within, cores)?;

    let Ok(quality) = Quality::percent(85);
    let jpeg = LocalPictureSources::run(
      load(cores, source, within)
        .pipe(grayscale)
        .pipe(|photo| encode(photo, Encoding::Jpeg(quality))),
    )?;
    let jpeg_size = console_core_raster_image_decoding::measured(Format::Jpeg, &jpeg)?;
    assert_eq!(jpeg_size, input.size);

    Ok(())
  }

  #[cfg(test)]
  fn check_piped(
    source: &Path,
    within: Size<u32>,
    cores: Cores,
  ) -> Result<console_core_pixel_buffers::PackedPixels, Box<dyn std::error::Error>> {
    let piped = LocalPictureSources::run(
      load(cores, source, within)
        .pipe(grayscale)
        .pipe(|photo| encode(photo, Encoding::Png)),
    )?;
    let staged = LocalPictureSources::run(
      Transcode {
        source,
        within,
        cores,
        encoding: Encoding::Png,
        tone: Tone::Grayscale,
      }
      .effect(),
    )?;
    assert_eq!(piped, staged);

    let input = LocalPictureSources::run(load(cores, source, within))?;
    let output =
      console_core_raster_image_decoding::decoded(Format::Png, &piped, DecodeMode::Embedded)?;
    assert_eq!(output.size, input.size);
    let Ok(expected) = input.pixels();
    let Ok(gray) = output.pixels();

    for ([_, _, _, original_alpha], [red, green, blue, alpha]) in expected.iter().zip(gray) {
      assert_eq!(red, green);
      assert_eq!(green, blue);
      assert_eq!(alpha, original_alpha);
    }

    Ok(input)
  }
}
