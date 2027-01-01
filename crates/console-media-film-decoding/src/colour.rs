//! A decoded picture, and the red, green and blue it is drawn as.
//!
//! A decoder hands back luma at the size of the picture and two planes of
//! chroma at that size or smaller -- half across and half down for nearly
//! every film -- in eight bits or in ten or twelve. Each pixel is its luma and
//! the chroma sample that covers it, with no blending between chroma samples:
//! what is drawn from this is nearly always made smaller afterwards, and the
//! shrinking averages more neighbours than a blend would have.
//!
//! The weights are the ones the film says it was made with. BT.709 is high
//! definition, BT.601 is what came before it and what a film that says
//! nothing is taken to be below 720 rows, and BT.2020 is what a phone writes
//! in HDR; a film whose samples are already red, green and blue says so, and
//! is read as it stands. Studio range puts black at 16 and white at 235, and a
//! film that says it is full range is read from 0 to 255. Deeper samples are
//! brought down to eight bits before any of it, which is all a screen here
//! shows. Each weight is a whole number with fourteen bits below the point,
//! worked out once a picture from the two numbers that define the matrix.
//!
//! A phone held upright records a film lying down and says how to turn it, and
//! the pixels come back turned, so what callers measure is what is seen.
//!
//! A picture wanted smaller than it was written -- every frame of a film
//! played on a card -- is not coloured whole and then shrunk. [`Picture::rgba_at`]
//! shrinks each plane to the size it is shown at, chroma straight from its own
//! size, and colours only those pixels; colouring a frame whole and shrinking
//! it took longer than a frame lasts. The three planes are drawn on cores of
//! their own, counted once by whoever draws many pictures.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use std::borrow::Cow;
use std::cmp::Ordering;

#[cfg(feature = "hosted-compute")]
mod compute;
#[cfg(feature = "hosted-compute")]
pub use compute::{DmaBufFrame, colour_glsl};

use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index, whole_i32};
use console_core_picture_scaling::{Plane, scaled_plane};
use console_core_pixel_buffers::{BYTES_PER_PIXEL, PixelTarget, RowLayout, copy_rotated_region};
use console_core_screen_orientation::Transform;
use console_core_video_decoding::{Colour, Decoded, Matrix, Planes, Range, Strides};
use console_operating_system_workers::Cores;

use crate::Seconds;
use crate::tracks::{Turn, Video};

const FRACTION: u32 = 14;

const ONE: f64 = 16384.0;

const HALF: i32 = 8192;

const MIDDLE: i32 = 128;

const STUDIO_BLACK: i32 = 16;

const NEUTRAL: u8 = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
  at: Seconds,
  stored: Size<u32>,
  chroma: Size<u32>,
  planes: Planes,
  strides: Strides,
  colour: Colour,
  turn: Turn,
}

pub type Bitmap = console_core_pixel_buffers::PackedPixels;

impl Picture {
  pub(crate) fn from_decoded(decoded: Decoded, video: &Video) -> Result<Picture, Never> {
    let Ok(at) = video.seconds(decoded.pts);

    Ok(Picture {
      at,
      stored: decoded.stored,
      chroma: decoded.chroma,
      planes: decoded.planes,
      strides: decoded.strides,
      colour: decoded.colour,
      turn: video.turn,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Weights {
  luma: i32,
  red_from_red: i32,
  green_from_blue: i32,
  green_from_red: i32,
  blue_from_blue: i32,
  black: i32,
}

fn weights(colour: Colour, height: u32) -> Result<Weights, Never> {
  let (red, blue) = match (colour.matrix, height >= 720) {
    (Matrix::Bt709, _) | (Matrix::Unsaid, true) => (0.2126, 0.0722),
    (Matrix::Bt601, _) | (Matrix::Unsaid, false) | (Matrix::Rgb, _) => (0.299, 0.114),
    (Matrix::Bt2020, _) => (0.2627, 0.0593),
  };

  let green = 1.0 - red - blue;

  let (luma_gain, chroma_gain, black) = match colour.range {
    Range::Studio => (255.0 / 219.0, 255.0 / 224.0, STUDIO_BLACK),
    Range::Full => (1.0, 1.0, 0),
  };

  let Ok(luma) = whole_i32(luma_gain * ONE);
  let Ok(red_from_red) = whole_i32(chroma_gain * 2.0 * (1.0 - red) * ONE);
  let Ok(blue_from_blue) = whole_i32(chroma_gain * 2.0 * (1.0 - blue) * ONE);
  let Ok(green_from_blue) = whole_i32(chroma_gain * 2.0 * blue * (1.0 - blue) / green * ONE);
  let Ok(green_from_red) = whole_i32(chroma_gain * 2.0 * red * (1.0 - red) / green * ONE);

  Ok(Weights {
    luma,
    red_from_red,
    green_from_blue,
    green_from_red,
    blue_from_blue,
    black,
  })
}

#[inline(always)]
fn channel(value: i32) -> Result<u8, Never> {
  let [low, ..] = value
    .within_limits_add(HALF)
    .wrapping_shr(FRACTION)
    .clamp(0, 255)
    .to_le_bytes();

  Ok(low)
}

#[inline(always)]
fn pixel(weights: &Weights, sample: [u8; 3]) -> Result<[u8; 4], Never> {
  let [luma, blue, red] = sample;
  let bright = i32::from(luma)
    .wrapping_sub(weights.black)
    .wrapping_mul(weights.luma);
  let blue_2 = i32::from(blue).wrapping_sub(MIDDLE);
  let red_2 = i32::from(red).wrapping_sub(MIDDLE);
  let Ok(r) = channel(bright.wrapping_add(red_2.wrapping_mul(weights.red_from_red)));
  let Ok(g) = channel(
    bright
      .wrapping_sub(blue_2.wrapping_mul(weights.green_from_blue))
      .wrapping_sub(red_2.wrapping_mul(weights.green_from_red)),
  );
  let Ok(b) = channel(bright.wrapping_add(blue_2.wrapping_mul(weights.blue_from_blue)));

  Ok([r, g, b, u8::MAX])
}

#[inline(always)]
fn as_it_stands(sample: [u8; 3]) -> Result<[u8; 4], Never> {
  let [green, blue, red] = sample;

  Ok([red, green, blue, u8::MAX])
}

trait Sample: Copy {
  fn eight(self, depth: u32) -> u8;
}

impl Sample for u8 {
  #[inline(always)]
  fn eight(self, _depth: u32) -> u8 {
    self
  }
}

impl Sample for u16 {
  #[inline(always)]
  fn eight(self, depth: u32) -> u8 {
    let [low, ..] = self
      .wrapping_shr(depth.within_limits_subtract(8))
      .min(255)
      .to_le_bytes();

    low
  }
}

struct Layout {
  stored: Size<u32>,
  chroma: Size<u32>,
  strides: Strides,
  depth: u32,
}

fn scaled_down(at: u32, sides: (u32, u32)) -> Result<u32, Never> {
  let (chroma, whole) = sides;

  let scaled = match u64::from(at)
    .within_limits_multiply(u64::from(chroma))
    .checked_div(u64::from(whole))
  {
    Some(scaled) => scaled,
    None => 0,
  };

  fitted::<u64, u32>(scaled)
}

fn rows_of(size: Size<u32>, stride: u32) -> Result<Option<RowLayout>, Never> {
  let rows = RowLayout::new(
    Size {
      width: u64::from(size.width),
      height: u64::from(size.height),
    },
    0,
    i64::from(stride),
  );

  Ok(match rows {
    Ok(layout) => Some(layout),
    Err(_invalid_plane_layout) => None,
  })
}

fn row_at<'a, T>(layout: Option<&RowLayout>, plane: &'a [T], y: u32) -> Result<&'a [T], Never> {
  Ok(match layout {
    Some(rows) => match rows.row(plane, u64::from(y)) {
      Ok(row) => row,
      Err(_row_is_missing) => &[],
    },
    None => &[],
  })
}

fn converted(matrix: Matrix, weights: &Weights, sample: [u8; 3]) -> Result<[u8; 4], Never> {
  match matrix {
    Matrix::Rgb => as_it_stands(sample),
    Matrix::Bt601 | Matrix::Bt709 | Matrix::Bt2020 | Matrix::Unsaid => pixel(weights, sample),
  }
}

struct Colouring {
  matrix: Matrix,
  weights: Weights,
  depth: u32,
}

fn draw_row<T: Sample>(
  into: &mut [u8],
  [luma, blue, red]: [&[T]; 3],
  across: &[u32],
  colouring: &Colouring,
) -> Result<(), Never> {
  for ((out, bright), x) in into.as_chunks_mut::<4>().0.iter_mut().zip(luma).zip(across) {
    let Ok(at) = index(*x);

    let (blue_2, red_2) = match (blue.get(at), red.get(at)) {
      (Some(blue_3), Some(red_3)) => {
        (blue_3.eight(colouring.depth), red_3.eight(colouring.depth))
      }
      (_, _) => (NEUTRAL, NEUTRAL),
    };
    let sample = [bright.eight(colouring.depth), blue_2, red_2];
    let Ok(pixel) = converted(colouring.matrix, &colouring.weights, sample);

    *out = pixel;
  }

  Ok(())
}

fn drawn<T: Sample>(
  planes: &[Vec<T>; 3],
  layout: &Layout,
  colour: Colour,
) -> Result<Vec<u8>, Never> {
  let Layout {
    stored,
    chroma,
    strides,
    depth,
  } = *layout;
  let [luma, blue, red] = planes;
  let Ok(area) = index(
    u64::from(stored.width)
      .within_limits_multiply(u64::from(stored.height))
      .within_limits_multiply(4),
  );

  match (area, area.cmp(&luma.len().within_limits_multiply(4))) {
    (0, _) | (_, Ordering::Greater) => return Ok(Vec::new()),
    (_, Ordering::Equal | Ordering::Less) => {}
  }

  let Ok(line) = index(u64::from(stored.width).within_limits_multiply(4));
  let mut rgba = vec![0u8; area.min(luma.len().within_limits_multiply(4))];
  let Ok(weights) = weights(colour, stored.height);
  let colouring = Colouring {
    matrix: colour.matrix,
    weights,
    depth,
  };
  let Ok(luma_layout) = rows_of(stored, strides.luma);
  let Ok(chroma_layout) = rows_of(chroma, strides.chroma);

  let across: Vec<u32> = (0..stored.width)
    .map(|x| {
      let Ok(at) = scaled_down(x, (chroma.width, stored.width));

      at
    })
    .collect();

  for (out, y) in rgba.chunks_exact_mut(line.max(1)).zip(0..stored.height) {
    let Ok(luma_row) = row_at(luma_layout.as_ref(), luma, y);
    let Ok(down) = scaled_down(y, (chroma.height, stored.height));
    let Ok(blue_row) = row_at(chroma_layout.as_ref(), blue, down);
    let Ok(red_row) = row_at(chroma_layout.as_ref(), red, down);

    let Ok(()) = draw_row(out, [luma_row, blue_row, red_row], &across, &colouring);
  }

  Ok(rgba)
}

#[doc = "Apply the stored picture's clockwise turn using the screen transform's inverse mapping."]
fn turned(mut rgba: Vec<u8>, stored: Size<u32>, turn: Turn) -> Result<Vec<u8>, Never> {
  let Ok(transform) = turned_transform(turn);
  let Ok(size) = transform.picture_size(stored);
  let stride = match size.width.checked_mul(BYTES_PER_PIXEL) {
    Some(stride) => stride,
    None => return Ok(Vec::new()),
  };
  let required = u64::from(stride).wrapping_mul(u64::from(size.height));
  let (pixels, _) = rgba.as_chunks::<4>();
  let Ok(available) = fixed_index(pixels.as_flattened().len());

  match available.cmp(&required) {
    Ordering::Equal => {}
    Ordering::Less | Ordering::Greater => return Ok(Vec::new()),
  }

  let Ok(length) = index(available);
  rgba.truncate(length);

  match turn {
    Turn::Upright => return Ok(rgba),
    Turn::Half => {
      rgba.as_chunks_mut::<4>().0.reverse();
      return Ok(rgba);
    }
    Turn::Quarter | Turn::ThreeQuarters => {}
  }

  turned_with_stride(&rgba, stored, transform, size, stride)
}

fn turned_transform(turn: Turn) -> Result<Transform, Never> {
  Ok(match turn {
    Turn::Upright => Transform::Normal,
    Turn::Quarter => Transform::Degrees270,
    Turn::Half => Transform::Degrees180,
    Turn::ThreeQuarters => Transform::Degrees90,
  })
}

fn turned_with_stride(
  rgba: &[u8],
  stored: Size<u32>,
  transform: Transform,
  size: Size<u32>,
  stride: u32,
) -> Result<Vec<u8>, Never> {
  let mut output = vec![0; rgba.len()];
  let target = PixelTarget {
    bytes: &mut output,
    size,
    stride,
  };
  let region = Rectangle {
    origin: Point::default(),
    size: stored,
  };

  Ok(match copy_rotated_region(transform, rgba, target, region) {
    Ok(()) => output,
    Err(_outside_pixels) => Vec::new(),
  })
}

impl Picture {
  pub fn at(&self) -> Result<f64, Never> {
    Ok(self.at.0)
  }

  pub fn size(&self) -> Result<Size<u32>, Never> {
    Ok(match self.turn {
      Turn::Upright | Turn::Half => self.stored,
      Turn::Quarter | Turn::ThreeQuarters => Size {
        width: self.stored.height,
        height: self.stored.width,
      },
    })
  }

  fn colour_layout(&self) -> Result<Layout, Never> {
    let depth = match &self.planes {
      Planes::Eight(_) => 8,
      Planes::Deep(_, depth) => *depth,
    };

    Ok(Layout {
      stored: self.stored,
      chroma: self.chroma,
      strides: self.strides,
      depth,
    })
  }

  pub fn color_pixels(&self) -> Result<Bitmap, Never> {
    let Ok(layout) = self.colour_layout();
    let Ok(rgba) = match &self.planes {
      Planes::Eight(planes) => drawn(planes, &layout, self.colour),
      Planes::Deep(planes, _) => drawn(planes, &layout, self.colour),
    };

    self.coloured_bitmap(rgba)
  }

  fn coloured_bitmap(&self, rgba: Vec<u8>) -> Result<Bitmap, Never> {
    let rgba_2 = match self.turn {
      Turn::Upright => rgba,
      Turn::Half | Turn::Quarter | Turn::ThreeQuarters => {
        let Ok(turned) = turned(rgba, self.stored, self.turn);

        turned
      }
    };

    let Ok(size) = self.size();

    Ok(Bitmap {
      size,
      bytes: rgba_2,
    })
  }
}

#[derive(Clone, Copy)]
enum Samples<'picture> {
  Eight(&'picture [u8]),
  Deep { values: &'picture [u16], depth: u32 },
}

impl<'picture> Samples<'picture> {
  fn eight_bit(self) -> Result<Cow<'picture, [u8]>, Never> {
    Ok(match self {
      Self::Eight(values) => Cow::Borrowed(values),
      Self::Deep { values, depth } => {
        Cow::Owned(values.iter().map(|sample| sample.eight(depth)).collect())
      }
    })
  }
}

fn coloured_at(
  planes: [&[u8]; 3],
  made: Size<u32>,
  colour: Colour,
  tall: u32,
) -> Result<Vec<u8>, Never> {
  let [luma, blue, red] = planes;
  let Ok(weights) = weights(colour, tall);
  let Ok(area) = index(u64::from(made.width).within_limits_multiply(u64::from(made.height)));

  let mut rgba = [0, 0, 0, u8::MAX].repeat(area.min(luma.len()));
  let pixels = rgba.as_chunks_mut::<4>().0.iter_mut();

  match (blue.len() == area, red.len() == area) {
    (true, true) => {
      let samples = luma.iter().zip(blue).zip(red);

      for (into, ((luma_2, blue_2), red_2)) in pixels.zip(samples) {
        let Ok(coloured) = converted(colour.matrix, &weights, [*luma_2, *blue_2, *red_2]);

        *into = coloured;
      }
    }
    (_, _) => {
      for (into, bright) in pixels.zip(luma) {
        let Ok(coloured) = converted(colour.matrix, &weights, [*bright, NEUTRAL, NEUTRAL]);

        *into = coloured;
      }
    }
  }

  Ok(rgba)
}

impl Picture {
  fn unturned_size(&self, shown: Size<u32>) -> Result<Size<u32>, Never> {
    Ok(match self.turn {
      Turn::Upright | Turn::Half => shown,
      Turn::Quarter | Turn::ThreeQuarters => Size {
        width: shown.height,
        height: shown.width,
      },
    })
  }

  fn scaled_planes(&self, made: Size<u32>, cores: Cores) -> Result<[Vec<u8>; 3], Never> {
    let [luma, blue, red] = match &self.planes {
      Planes::Eight(planes) => planes.each_ref().map(|plane| Samples::Eight(plane)),
      Planes::Deep(planes, depth) => planes.each_ref().map(|plane| Samples::Deep {
        values: plane,
        depth: *depth,
      }),
    };

    let planes = [
      (luma, self.strides.luma, self.stored),
      (blue, self.strides.chroma, self.chroma),
      (red, self.strides.chroma, self.chroma),
    ];

    let scaled = cores.run(console_operating_system_workers::map(
      &planes,
      |&(samples, stride, size)| {
        let Ok(eight) = samples.eight_bit();
        let Ok(scaled) = scaled_plane(
          Plane {
            samples: &eight,
            stride,
            size,
          },
          made,
        );

        scaled
      },
    ));

    Ok(match scaled.map(<[Vec<u8>; 3]>::try_from) {
      Ok(Ok(three)) => three,
      Ok(Err(_not_three)) => [Vec::new(), Vec::new(), Vec::new()],
      Err(_a_plane_panicked) => [Vec::new(), Vec::new(), Vec::new()],
    })
  }

  pub fn color_pixels_at(&self, shown: Size<u32>, cores: Cores) -> Result<Bitmap, Never> {
    let Ok(made) = self.unturned_size(shown);
    let Ok([luma_2, blue_2, red_2]) = self.scaled_planes(made, cores);

    let Ok(rgba) = coloured_at(
      [&luma_2, &blue_2, &red_2],
      made,
      self.colour,
      self.stored.height,
    );

    let rgba_2 = match self.turn {
      Turn::Upright => rgba,
      Turn::Half | Turn::Quarter | Turn::ThreeQuarters => {
        let Ok(turned) = turned(rgba, made, self.turn);

        turned
      }
    };

    Ok(Bitmap {
      size: shown,
      bytes: rgba_2,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn a_declared_frame_cannot_allocate_pixels_without_backing_samples() {
    let layout = Layout {
      stored: Size {
        width: u32::MAX,
        height: u32::MAX,
      },
      chroma: Size {
        width: 1,
        height: 1,
      },
      strides: Strides {
        luma: u32::MAX,
        chroma: 1,
      },
      depth: 8,
    };
    let colour = Colour {
      matrix: Matrix::Bt709,
      range: Range::Studio,
    };
    let Ok(rgba) = drawn(&[Vec::<u8>::new(), Vec::new(), Vec::new()], &layout, colour);

    assert!(rgba.is_empty());
  }

  fn grey(colour: Colour, luma: u8) -> Result<[u8; 4], Never> {
    let Ok(weights) = weights(colour, 1080);

    pixel(&weights, [luma, 128, 128])
  }

  #[test]
  fn black_and_white_at_studio_range_are_black_and_white() {
    let studio = Colour {
      matrix: Matrix::Bt709,
      range: Range::Studio,
    };

    assert_eq!(grey(studio, 16), Ok([0, 0, 0, 255]));
    assert_eq!(grey(studio, 235), Ok([255, 255, 255, 255]));
  }

  #[test]
  fn full_range_is_read_as_it_is_written() {
    let full = Colour {
      matrix: Matrix::Bt601,
      range: Range::Full,
    };

    assert_eq!(grey(full, 0), Ok([0, 0, 0, 255]));
    assert_eq!(grey(full, 100), Ok([100, 100, 100, 255]));
  }

  #[test]
  fn pure_red_comes_back_red_under_each_matrix() {
    let cases = [
      (Matrix::Bt601, [81, 90, 240]),
      (Matrix::Bt709, [63, 102, 240]),
      (Matrix::Bt2020, [74, 97, 240]),
    ];

    for (matrix, sample) in cases {
      let Ok(weights) = weights(
        Colour {
          matrix,
          range: Range::Studio,
        },
        1080,
      );
      let Ok([red, green, blue, _]) = pixel(&weights, sample);

      assert!(
        matches!((red, green, blue), (250.., ..=5, ..=5)),
        "{matrix:?} drew {red}, {green}, {blue}"
      );
    }
  }

  #[test]
  fn a_quarter_turn_puts_the_bottom_left_at_the_top_left() -> Result<(), Never> {
    let rgba: Vec<u8> = [
      [1, 0, 0, 255],
      [2, 0, 0, 255],
      [3, 0, 0, 255],
      [4, 0, 0, 255],
      [5, 0, 0, 255],
      [6, 0, 0, 255],
    ]
    .concat();
    let stored = Size {
      width: 3,
      height: 2,
    };
    let Ok(quarter) = turned(rgba.clone(), stored, Turn::Quarter);
    let half_source = rgba.clone();
    let allocation = half_source.as_ptr();
    let Ok(half) = turned(half_source, stored, Turn::Half);
    let Ok(three) = turned(rgba, stored, Turn::ThreeQuarters);
    let reds = |rgba_2: &[u8]| {
      rgba_2
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[red, ..]| *red)
        .collect::<Vec<u8>>()
    };

    assert_eq!(reds(&quarter), vec![4, 1, 5, 2, 6, 3]);
    assert_eq!(half.as_ptr(), allocation);
    assert_eq!(reds(&half), vec![6, 5, 4, 3, 2, 1]);
    assert_eq!(reds(&three), vec![3, 6, 2, 5, 1, 4]);

    Ok(())
  }

  #[test]
  fn scaled_deep_planes_keep_their_colour_channels_when_using_several_workers() {
    let stored = Size {
      width: 2,
      height: 2,
    };
    let chroma = Size {
      width: 1,
      height: 1,
    };
    let colour = Colour {
      matrix: Matrix::Bt709,
      range: Range::Full,
    };
    let picture = Picture {
      at: Seconds(0.0),
      stored,
      chroma,
      planes: Planes::Deep([vec![400; 4], vec![480], vec![544]], 10),
      strides: Strides { luma: 2, chroma: 1 },
      colour,
      turn: Turn::Upright,
    };
    let Ok(one) = Cores::one();
    let several = std::num::NonZeroU32::MIN.within_limits_add(2);
    let Ok(three) = Cores::limited(several);
    let Ok(serial) = picture.color_pixels_at(chroma, one);
    let Ok(parallel) = picture.color_pixels_at(chroma, three);
    let Ok(expected) = coloured_at([&[100], &[120], &[136]], chroma, colour, stored.height);

    assert_eq!(serial.bytes, expected);
    assert_eq!(parallel, serial);
  }
}
