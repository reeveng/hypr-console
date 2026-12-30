//! The four decoders, and what each hands back made into one shape.
//!
//! Each is handed the bytes of one picture from the container, in the order
//! the container keeps them, with the moment it is shown, and hands back
//! whichever pictures that made ready -- in the order they are shown, which
//! for H.264 and HEVC is not the order they arrived in, and for AV1 is a few
//! pictures later, because it is decoding several at once. The moment travels
//! with each picture through all of that, so nothing here counts frames.
//!
//! An AV1 decoder decoding several frames at once has a queue, and a full
//! queue refuses the next picture rather than taking it. A refusal is not a
//! fault: the pictures already finished are taken out and the same bytes are
//! handed over again, which is the order the decoder asks for.

use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_parallel_execution::Workers;
use console_core_video_planes::Plane;

use crate::{Colour, Decoded, Matrix, Planes, Range, Strides};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
  Avc(Vec<u8>),
  Hevc(Vec<u8>),
  Vp9,
  Av1,
}

#[derive(Debug)]
pub enum DecodeFault {
  Avc(console_core_video_decoding_advanced_video_coding::Error),
  Hevc(console_core_video_decoding_high_efficiency_video_coding::Error),
  Vp9(console_core_video_decoding_vp9::Error),
  Av1(console_core_video_decoding_aomedia_video_1::Error),
}

impl std::fmt::Display for DecodeFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      DecodeFault::Avc(fault) => write!(to, "H.264: {fault}"),
      DecodeFault::Hevc(fault) => write!(to, "HEVC: {fault}"),
      DecodeFault::Vp9(fault) => write!(to, "VP9: {fault}"),
      DecodeFault::Av1(fault) => write!(to, "AV1: {fault}"),
    }
  }
}

impl std::error::Error for DecodeFault {}

pub struct Decoder(Backend);

enum Backend {
  Avc(Box<console_core_video_decoding_advanced_video_coding::Decoder>),
  Hevc(Box<console_core_video_decoding_high_efficiency_video_coding::Decoder>),
  Vp9(Box<console_core_video_decoding_vp9::Decoder>),
  Av1(console_core_video_decoding_aomedia_video_1::Decoder),
}

impl Decoder {
  pub fn for_codec(codec: &Codec, workers: &impl Workers) -> Result<Decoder, DecodeFault> {
    let backend = match codec {
      Codec::Avc(record) => {
        let Ok(mut decoder) =
          console_core_video_decoding_advanced_video_coding::Decoder::with_workers(workers);
        match decoder.configure_avcc(record) {
          Ok(()) => Backend::Avc(Box::new(decoder)),
          Err(fault) => {
            let Ok(()) = decoder.close(workers);
            return Err(DecodeFault::Avc(fault));
          }
        }
      }
      Codec::Hevc(record) => {
        let Ok(mut decoder) =
          console_core_video_decoding_high_efficiency_video_coding::Decoder::with_workers(
            workers,
          );
        match decoder.configure_hvcc(record) {
          Ok(()) => Backend::Hevc(Box::new(decoder)),
          Err(fault) => {
            let Ok(()) = decoder.close(workers);
            return Err(DecodeFault::Hevc(fault));
          }
        }
      }
      Codec::Vp9 => {
        let Ok(decoder) = console_core_video_decoding_vp9::Decoder::with_workers(workers);
        Backend::Vp9(Box::new(decoder))
      }
      Codec::Av1 => {
        let mut settings = console_core_video_decoding_aomedia_video_1::Settings::default();
        settings.threads = 0;
        settings.max_frame_delay = 0;
        let decoder =
          console_core_video_decoding_aomedia_video_1::Decoder::with_workers(settings, workers)
            .map_err(|fault| DecodeFault::Av1(fault.decompose().0))?;
        Backend::Av1(decoder)
      }
    };

    Ok(Self(backend))
  }

  #[doc = "Release any worker pool without decoding additional output."]
  pub fn close(self, workers: &impl Workers) -> Result<(), Never> {
    match self.0 {
      Backend::Av1(decoder) => decoder.close(workers),
      Backend::Vp9(decoder) => decoder.close(workers),
      Backend::Avc(decoder) => decoder.close(workers),
      Backend::Hevc(decoder) => decoder.close(workers),
    }
  }

  pub fn fed(&mut self, unit: &[u8], pts: i64) -> Result<Vec<Decoded>, DecodeFault> {
    match &mut self.0 {
      Backend::Avc(decoder) => {
        let pictures = decoder.decode(unit, pts).map_err(DecodeFault::Avc)?;

        Ok(pictures.into_iter().flat_map(from_avc).collect())
      }
      Backend::Hevc(decoder) => {
        let pictures = decoder.decode(unit, pts).map_err(DecodeFault::Hevc)?;

        Ok(pictures.into_iter().flat_map(from_hevc).collect())
      }
      Backend::Vp9(decoder) => {
        let pictures = decoder.decode(unit, pts).map_err(DecodeFault::Vp9)?;

        Ok(pictures.into_iter().flat_map(from_vp9).collect())
      }
      Backend::Av1(decoder) => av1_fed(decoder, unit, pts),
    }
  }

  pub fn drained(&mut self) -> Result<Vec<Decoded>, DecodeFault> {
    Ok(match &mut self.0 {
      Backend::Avc(decoder) => {
        let Ok(flush) = decoder.flush();

        flush.into_iter().flat_map(from_avc).collect()
      }
      Backend::Hevc(decoder) => {
        let Ok(flush) = decoder.flush();

        flush.into_iter().flat_map(from_hevc).collect()
      }
      Backend::Vp9(decoder) => {
        let Ok(flush) = decoder.flush();

        flush.into_iter().flat_map(from_vp9).collect()
      }
      Backend::Av1(decoder) => {
        let flushed = decoder
          .flush()
          .map_err(|fault| DecodeFault::Av1(fault.decompose().0))?;

        flushed.iter().map(from_av1).collect::<Result<_, _>>()?
      }
    })
  }
}

fn h273((matrix, full_range): (u8, bool)) -> Result<Colour, Never> {
  let matrix_2 = match matrix {
    0 => Matrix::Rgb,
    1 => Matrix::Bt709,
    5..=7 => Matrix::Bt601,
    9 | 10 => Matrix::Bt2020,
    _unsaid_or_rare => Matrix::Unsaid,
  };

  let range = Range::from(full_range);

  Ok(Colour {
    matrix: matrix_2,
    range,
  })
}

fn from_avc(
  picture: console_core_video_decoding_advanced_video_coding::Picture,
) -> Result<Decoded, Never> {
  let Ok(colour) = h273((picture.color.matrix, picture.color.full_range));
  let Ok(luma) = fitted::<_, u32>(picture.y_stride);
  let Ok(chroma) = fitted::<_, u32>(picture.uv_stride);

  Ok(Decoded {
    pts: picture.pts,
    stored: Size {
      width: picture.width,
      height: picture.height,
    },
    chroma: Size {
      width: picture.chroma_width,
      height: picture.chroma_height,
    },
    planes: Planes::Eight([picture.y, picture.u, picture.v]),
    strides: Strides { luma, chroma },
    colour,
  })
}

fn planes_of(planes: [Plane; 3], depth: u32) -> Result<Planes, Never> {
  let [luma, blue, red] = planes;

  Ok(match (luma, blue, red) {
    (Plane::U8(luma_2), Plane::U8(blue_2), Plane::U8(red_2)) => {
      Planes::Eight([luma_2, blue_2, red_2])
    }
    (Plane::U16(luma_3), Plane::U16(blue_3), Plane::U16(red_3)) => {
      Planes::Deep([luma_3, blue_3, red_3], depth)
    }
    (_, _, _) => Planes::Eight([Vec::new(), Vec::new(), Vec::new()]),
  })
}

fn from_hevc(
  picture: console_core_video_decoding_high_efficiency_video_coding::Picture,
) -> Result<Decoded, Never> {
  let Ok(colour) = h273((picture.color.matrix, picture.color.full_range));
  let Ok(luma) = fitted::<_, u32>(picture.y_stride);
  let Ok(chroma) = fitted::<_, u32>(picture.uv_stride);

  let Ok(planes) = planes_of([picture.y, picture.u, picture.v], picture.bit_depth);

  Ok(Decoded {
    pts: picture.pts,
    stored: Size {
      width: picture.width,
      height: picture.height,
    },
    chroma: Size {
      width: picture.chroma_width,
      height: picture.chroma_height,
    },
    planes,
    strides: Strides { luma, chroma },
    colour,
  })
}

fn from_vp9(picture: console_core_video_decoding_vp9::Picture) -> Result<Decoded, Never> {
  let matrix = match picture.color.color_space {
    2 => Matrix::Bt709,
    1 | 3 | 4 => Matrix::Bt601,
    5 => Matrix::Bt2020,
    7 => Matrix::Rgb,
    _unsaid => Matrix::Unsaid,
  };

  let Ok(luma) = fitted::<_, u32>(picture.y_stride);
  let Ok(chroma) = fitted::<_, u32>(picture.uv_stride);

  let range = Range::from(picture.color.full_range);

  let Ok(planes) = planes_of([picture.y, picture.u, picture.v], picture.bit_depth);

  Ok(Decoded {
    pts: picture.pts,
    stored: Size {
      width: picture.width,
      height: picture.height,
    },
    chroma: Size {
      width: picture.chroma_width,
      height: picture.chroma_height,
    },
    planes,
    strides: Strides { luma, chroma },
    colour: Colour { matrix, range },
  })
}

fn av1_matrix(
  matrix: console_core_video_decoding_aomedia_video_1::MatrixCoefficients,
) -> Result<Matrix, Never> {
  Ok(match matrix {
    console_core_video_decoding_aomedia_video_1::MatrixCoefficients::Identity => Matrix::Rgb,
    console_core_video_decoding_aomedia_video_1::MatrixCoefficients::BT709 => Matrix::Bt709,
    console_core_video_decoding_aomedia_video_1::MatrixCoefficients::BT470BG
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::BT601
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::SMPTE240
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::FCC => Matrix::Bt601,
    console_core_video_decoding_aomedia_video_1::MatrixCoefficients::BT2020NCL
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::BT2020CL => Matrix::Bt2020,
    console_core_video_decoding_aomedia_video_1::MatrixCoefficients::Unspecified
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::Reserved
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::YCgCo
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::SMPTE2085
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::ChromaDerivedNCL
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::ChromaDerivedCL
    | console_core_video_decoding_aomedia_video_1::MatrixCoefficients::ICtCp => Matrix::Unsaid,
  })
}

fn tight<T: Copy>(rows: impl Iterator<Item = impl AsRef<[T]>>) -> Result<Vec<T>, Never> {
  let mut samples = Vec::new();

  for row in rows {
    samples.extend_from_slice(row.as_ref());
  }

  Ok(samples)
}

fn av1_samples<Pixel: Copy>(
  planes: [Option<console_core_video_decoding_aomedia_video_1::PlaneView<'_, Pixel>>; 3],
) -> Result<[Vec<Pixel>; 3], Never> {
  Ok(planes.map(|plane| match plane {
    Some(view) => {
      let Ok(rows) = view.rows();
      let Ok(samples) = tight(rows);
      samples
    }
    None => Vec::new(),
  }))
}

fn from_av1(
  frame: &console_core_video_decoding_aomedia_video_1::Frame,
) -> Result<Decoded, DecodeFault> {
  let colour = frame.color_info().map_err(DecodeFault::Av1)?;
  let Ok(matrix) = av1_matrix(colour.matrix_coefficients);

  let Ok(range) = from_range(colour);

  let Ok(width) = frame.width();
  let Ok(height) = frame.height();
  let stored = Size { width, height };

  let frame_planes = frame.planes().map_err(DecodeFault::Av1)?;
  let planes = match frame_planes {
    console_core_video_decoding_aomedia_video_1::Planes::Depth8(planes) => {
      let Ok(luma) = planes.y();
      let Ok(blue) = planes.u();
      let Ok(red) = planes.v();
      let Ok(samples) = av1_samples([Some(luma), blue, red]);

      Planes::Eight(samples)
    }
    console_core_video_decoding_aomedia_video_1::Planes::Depth16(planes) => {
      let Ok(luma) = planes.y();
      let Ok(blue) = planes.u();
      let Ok(red) = planes.v();
      let Ok(samples) = av1_samples([Some(luma), blue, red]);
      let Ok(depth) = frame.bit_depth();

      Planes::Deep(samples, u32::from(depth))
    }
  };

  let Ok(chroma) = frame.chroma_dimensions();

  let Ok(pts) = frame.timestamp();

  Ok(Decoded {
    pts,
    stored,
    chroma,
    planes,
    strides: Strides {
      luma: stored.width,
      chroma: chroma.width,
    },
    colour: Colour { matrix, range },
  })
}

fn from_range(
  colour: console_core_video_decoding_aomedia_video_1::ColorInfo,
) -> Result<Range, Never> {
  Ok(match colour.color_range {
    console_core_video_decoding_aomedia_video_1::ColorRange::Full => Range::Full,
    console_core_video_decoding_aomedia_video_1::ColorRange::Limited => Range::Studio,
  })
}

fn av1_ready(
  decoder: &mut console_core_video_decoding_aomedia_video_1::Decoder,
  into: &mut Vec<Decoded>,
) -> Result<(), DecodeFault> {
  let taken =
    console_core_iteration::iterate((&mut *decoder, &mut *into), |(decoder_2, into_2)| {
      Ok(match decoder_2.get_frame() {
        Ok(Some(frame)) => match from_av1(&frame) {
          Ok(decoded) => {
            into_2.push(decoded);
            Step::Again((decoder_2, into_2))
          }
          Err(fault) => Step::Halt(Err(fault)),
        },
        Ok(None) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(DecodeFault::Av1(fault.decompose().0))),
      })
    });

  av1_ready_with_taken(taken)
}

fn av1_ready_with_taken(
  taken: Result<Result<(), DecodeFault>, console_core_iteration::Endless>,
) -> Result<(), DecodeFault> {
  match taken {
    Ok(answer) => answer,
    Err(_endless) => Ok(()),
  }
}

fn av1_fed(
  decoder: &mut console_core_video_decoding_aomedia_video_1::Decoder,
  unit: &[u8],
  pts: i64,
) -> Result<Vec<Decoded>, DecodeFault> {
  let mut ready = Vec::new();

  let sent =
    console_core_iteration::iterate((&mut *decoder, &mut ready), |(decoder_2, ready_2)| {
      Ok(match decoder_2.decode_stamped(unit, pts) {
        Ok(Some(frame)) => match from_av1(&frame) {
          Ok(decoded) => {
            ready_2.push(decoded);
            Step::Halt(Ok(()))
          }
          Err(fault) => Step::Halt(Err(fault)),
        },
        Ok(None) => Step::Halt(Ok(())),
        Err(fault) => match fault.decompose().0 {
          console_core_video_decoding_aomedia_video_1::Error::NeedMoreData => {
            match av1_ready(decoder_2, ready_2) {
              Ok(()) => Step::Again((decoder_2, ready_2)),
              Err(fault_2) => Step::Halt(Err(fault_2)),
            }
          }
          fault_3 @ (console_core_video_decoding_aomedia_video_1::Error::InvalidSettings(_)
          | console_core_video_decoding_aomedia_video_1::Error::InitFailed
          | console_core_video_decoding_aomedia_video_1::Error::OutOfMemory
          | console_core_video_decoding_aomedia_video_1::Error::InvalidData
          | console_core_video_decoding_aomedia_video_1::Error::Cancelled
          | console_core_video_decoding_aomedia_video_1::Error::Other(_)) => {
            Step::Halt(Err(DecodeFault::Av1(fault_3)))
          }
        },
      })
    });

  match sent {
    Ok(Ok(())) => {}
    Ok(Err(fault)) => return Err(fault),
    Err(_endless) => return Ok(ready),
  }

  av1_ready(decoder, &mut ready)?;

  Ok(ready)
}

#[cfg(test)]
mod plane_tests {
  use super::{Planes, planes_of, tight};

  #[test]
  fn both_decoders_hand_back_the_same_sample_storage() {
    let luma: console_core_video_decoding_high_efficiency_video_coding::Plane =
      console_core_video_decoding_vp9::Plane::U16(vec![1023, 512]);
    let Ok(planes) = planes_of(
      [
        luma,
        console_core_video_decoding_vp9::Plane::U16(vec![256]),
        console_core_video_decoding_high_efficiency_video_coding::Plane::U16(vec![768]),
      ],
      10,
    );

    assert_eq!(
      planes,
      Planes::Deep([vec![1023, 512], vec![256], vec![768]], 10)
    );
  }

  #[test]
  fn packing_visible_rows_preserves_samples_without_row_padding()
  -> ::core::result::Result<(), console_core_pixel_buffers::RowLayoutError> {
    use console_core_geometry::Size;
    use console_core_pixel_buffers::RowLayout;

    let rows = [[1023u16, 512, 9999], [256, 768, 9999]];
    let layout = RowLayout::new(
      Size {
        width: 2,
        height: 2,
      },
      0,
      3,
    )?;
    let visible = layout.rows(rows.as_flattened())?;
    let Ok(packed) = tight(visible);

    assert_eq!(packed, [1023, 512, 256, 768]);
    ::core::result::Result::Ok(())
  }
}

#[cfg(test)]
mod worker_tests {
  use super::*;
  use console_concurrency::HostWorkers;
  use console_core_parallel_execution::{Failed, Worker};
  use std::cell::Cell;
  use std::io;
  use std::num::NonZeroU32;

  struct Grant {
    limit: NonZeroU32,
    refuse_at: Option<u32>,
    started: Cell<u32>,
    joined: Cell<u32>,
  }

  impl Workers for Grant {
    type StartError = io::Error;

    fn parallelism(&self) -> Result<NonZeroU32, Never> {
      Ok(self.limit)
    }

    fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
      let count = self.started.get().wrapping_add(1);
      assert!(count < self.limit.get(), "the parser occupies one slot");
      (self.refuse_at != Some(count))
        .then_some(())
        .ok_or(io::ErrorKind::WouldBlock)?;
      self.started.set(count);
      HostWorkers::default().start(name, work)
    }

    fn join(&self, worker: Worker) -> Result<(), Failed> {
      self.joined.set(self.joined.get().wrapping_add(1));
      worker.join()
    }
  }

  #[test]
  fn every_backend_uses_the_grant_and_returns_its_workers()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut hvcc = vec![1];
    hvcc.resize(23, 0);
    for codec in [
      Codec::Avc(vec![1, 0, 0, 0, 3, 0, 0]),
      Codec::Hevc(hvcc),
      Codec::Vp9,
      Codec::Av1,
    ] {
      for width in [1, 2, 3, 4] {
        let grant = Grant {
          limit: NonZeroU32::new(width)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?,
          refuse_at: None,
          started: Cell::new(0),
          joined: Cell::new(0),
        };
        let decoder = Decoder::for_codec(&codec, &grant)?;
        let inline = matches!((&codec, width), (_, 1) | (Codec::Av1, 2));
        assert_eq!(grant.started.get() == 0, inline, "{codec:?}");
        let Ok(()) = decoder.close(&grant);
        assert_eq!(grant.joined.get(), grant.started.get(), "{codec:?}");
      }
    }
    Ok(())
  }

  #[test]
  fn partial_start_and_invalid_configuration_return_all_handles() -> Result<(), io::Error> {
    let mut hvcc = vec![1];
    hvcc.resize(23, 0);
    for codec in [
      Codec::Avc(vec![1, 0, 0, 0, 3, 0, 0]),
      Codec::Hevc(hvcc),
      Codec::Vp9,
      Codec::Av1,
      Codec::Avc(Vec::new()),
      Codec::Hevc(Vec::new()),
    ] {
      let grant = Grant {
        limit: NonZeroU32::new(4).ok_or(io::ErrorKind::InvalidInput)?,
        refuse_at: Some(2),
        started: Cell::new(0),
        joined: Cell::new(0),
      };
      let opened = Decoder::for_codec(&codec, &grant);
      assert_eq!(grant.started.get(), 1);
      assert_eq!(grant.joined.get(), 1);
      match opened {
        Ok(decoder) => {
          let Ok(()) = decoder.close(&grant);
        }
        Err(DecodeFault::Av1(_) | DecodeFault::Avc(_) | DecodeFault::Hevc(_)) => {}
        Err(DecodeFault::Vp9(fault)) => return Err(io::Error::other(fault)),
      }
    }
    Ok(())
  }
}
