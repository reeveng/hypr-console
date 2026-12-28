//! Reading a color out of a screenshot.
//!
//! A screenshot no one looks at agrees with anything. The wallpaper on the
//! device had not been painting for days: hyprpaper 0.8 changed its config
//! format, the old lines stopped meaning anything, and it did not fail. It
//! started, said the monitor had no target, painted nothing and reported
//! success. What was on screen was the compositor's own default, near enough to
//! a plain dark background that no one went looking. A service being active
//! proves nothing about whether it is doing its job, and the only thing that
//! would have caught it is looking at the color of the screen.
//!
//! A place on the screen is said in logical pixels and the picture is in the
//! panel's own, so [`where_`] is handed the logical size rather than the file
//! that declares one. The two are not the same number: a nested desktop is cut
//! to whatever room the machine running it has, so the screen the picture came
//! off is the device's size at someone else's scale, and a row worked out from
//! the declared 2.5 is a third of the way down the wrong thing. What is asked
//! is the compositor that took the picture; reading the wrong row looks exactly
//! like a surface that does not paint.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i64, toward_zero_u32};
use std::path::Path;

use crate::Error;

pub const PATCH: PatchWidth = PatchWidth(0.02);

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is the sampled patch width as a fraction of image width"
  )
)]
pub struct PatchWidth(pub f64);

pub(crate) enum Capture {
  Pending,
  Success(Picture),
}

pub struct Picture {
  pub width: u32,
  pub height: u32,
  bands: Vec<u8>,
}

impl Picture {
  pub fn read(path: &Path) -> Result<Self, Error> {
    let bytes = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(path),
    )
    .map_err(|fault| Error::Read(path.to_path_buf(), fault))?;
    let picture = console_core_portable_network_graphics_files::decoded(&bytes)
      .map_err(|fault| Error::NotAPicture(path.to_path_buf(), fault))?;
    let Size { width, height } = picture.size;
    let Ok(pixels) = picture.pixels();
    let mut bands = Vec::with_capacity(pixels.len().within_limits_multiply(3));

    for pixel in pixels {
      let [red, green, blue, alpha] = *pixel;
      let channel = |value: u8| {
        let product = u16::from(value)
          .within_limits_multiply(u16::from(alpha))
          .within_limits_add(127)
          .within_limits_divide(255);
        let Ok(product_2) = fitted::<_, u8>(product);

        product_2
      };

      bands.extend([channel(red), channel(green), channel(blue)]);
    }

    Ok(Picture {
      width,
      height,
      bands,
    })
  }

  fn band(&self, spot: Point<u32>) -> Result<[u8; 3], Never> {
    let Ok(at) = index(
      spot
        .y
        .within_limits_multiply(self.width)
        .within_limits_add(spot.x)
        .within_limits_multiply(3),
    );

    Ok(match self.bands.get(at..at.within_limits_add(3)) {
      Some([red, green, blue]) => [*red, *green, *blue],
      Some(_) | None => [0, 0, 0],
    })
  }

  pub fn at(&self, spot: Point<f64>) -> Result<String, Error> {
    let Ok(across) = toward_zero_i64(spot.x);
    let Ok(down) = toward_zero_i64(spot.y);

    match (
      across,
      down,
      across.cmp(&i64::from(self.width)),
      down.cmp(&i64::from(self.height)),
    ) {
      (0.., 0.., core::cmp::Ordering::Less, core::cmp::Ordering::Less) => {}
      _ => {
        return Err(Error::OffTheEdge(
          Point { x: across, y: down },
          Size {
            width: self.width,
            height: self.height,
          },
        ));
      }
    }

    let Ok(column) = fitted(across);
    let Ok(row) = fitted(down);
    let Ok(band) = self.band(Point { x: column, y: row });
    let Ok(said) = hex(band);

    Ok(said)
  }

  pub fn average(&self, spot: Point<f64>, size: PatchWidth) -> Result<String, Never> {
    let Ok(side) = toward_zero_u32(f64::from(self.width) * size.0);
    let Ok(from_the_left) = toward_zero_u32(f64::from(self.width) * spot.x);
    let Ok(from_the_top) = toward_zero_u32(f64::from(self.height) * spot.y);

    let wide = side.max(1);
    let left = from_the_left
      .within_limits_subtract(wide.within_limits_divide(2))
      .min(self.width.within_limits_subtract(wide));
    let top = from_the_top
      .within_limits_subtract(wide.within_limits_divide(2))
      .min(self.height.within_limits_subtract(wide));
    let mut totals = [0u64; 3];
    let mut seen = 0u64;

    for down in top..top.within_limits_add(wide).min(self.height) {
      for across in left..left.within_limits_add(wide).min(self.width) {
        let Ok(bands) = self.band(Point { x: across, y: down });

        for (total, band) in totals.iter_mut().zip(bands) {
          *total = total.within_limits_add(u64::from(band));
        }

        seen = seen.within_limits_add(1);
      }
    }

    let seen_2 = seen.max(1);

    let mut bands = [0u8; 3];

    for (band, total) in bands.iter_mut().zip(totals) {
      let Ok(much) = fitted(total.within_limits_divide(seen_2));

      *band = much;
    }

    hex(bands)
  }

  pub fn most_common(&self) -> Result<String, Never> {
    let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let every = |size: u32| size.within_limits_divide(64).max(1);

    let Ok(rows) = index(every(self.height));
    let Ok(columns) = index(every(self.width));

    for down in (0..self.height).step_by(rows.max(1)) {
      for across in (0..self.width).step_by(columns.max(1)) {
        let Ok(band) = self.band(Point { x: across, y: down });
        let Ok(said) = hex(band);
        let often = seen.entry(said).or_insert(0);

        *often = often.within_limits_add(1);
      }
    }

    let most = seen
      .into_iter()
      .max_by_key(|(_, often)| *often)
      .map(|(color, _)| color);

    Ok(match most {
      Some(color) => color,
      None => String::new(),
    })
  }
}

fn hex([red, green, blue]: [u8; 3]) -> Result<String, Never> {
  Ok(format!("{red:02x}{green:02x}{blue:02x}"))
}

pub fn where_(picture: &Picture, spot: Point<f64>, logical: Size<u32>) -> Result<String, Error> {
  let each = f64::from(picture.width) / f64::from(logical.width.max(1));

  picture.at(Point {
    x: spot.x * each,
    y: spot.y * each,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  fn paint_picture(
    named: &str,
    size: Size<u32>,
    paint: impl Fn(Point<u32>) -> [u8; 3],
  ) -> Result<Picture, Failure> {
    let Ok(rgba) = painted(size, &paint);

    stored(named, size, rgba)
  }

  fn painted(size: Size<u32>, paint: &impl Fn(Point<u32>) -> [u8; 3]) -> Result<Vec<u8>, Never> {
    let mut rgba = Vec::new();

    for y in 0..size.height {
      let Ok(()) = paint_row(
        &mut rgba,
        self::PaintRowArguments {
          y,
          width: size.width,
        },
        paint,
      );
    }

    Ok(rgba)
  }

  fn paint_row(
    rgba: &mut Vec<u8>,
    PaintRowArguments { y, width }: PaintRowArguments,
    paint: &impl Fn(Point<u32>) -> [u8; 3],
  ) -> Result<(), Never> {
    for x in 0..width {
      let [red, green, blue] = paint(Point { x, y });

      rgba.extend([red, green, blue, 255]);
    }

    Ok(())
  }

  struct PaintRowArguments {
    y: u32,
    width: u32,
  }

  fn stored(named: &str, size: Size<u32>, rgba: Vec<u8>) -> Result<Picture, Failure> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("picture-{named}")),
    )?;
    let at = fresh.join("picture.png");
    let png = console_core_portable_network_graphics_files::encoded(
      &console_core_portable_network_graphics_files::Picture { size, bytes: rgba },
    )?;

    written_picture(&at, &png)
  }

  fn written_picture(at: &std::path::Path, png: &[u8]) -> Result<Picture, Failure> {
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(at, png))?;
    let picture = Picture::read(at)?;
    crate::missing_is_removed(console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(at),
    ))?;

    Ok(picture)
  }

  fn plain(named: &str, size: Size<u32>, color: [u8; 3]) -> Result<Picture, Failure> {
    paint_picture(named, size, |_point| color)
  }

  #[test]
  fn a_color_is_read_as_a_stylesheet_would_write_it() -> Result<(), Failure> {
    let picture = plain(
      "one-color",
      Size {
        width: 8,
        height: 8,
      },
      [255, 0, 128],
    )?;

    let color = picture.at(Point { x: 0.0, y: 0.0 })?;

    assert_eq!(color, "ff0080");

    Ok(())
  }

  #[test]
  fn somewhere_off_the_edge_is_said_rather_than_answered() -> Result<(), Failure> {
    let picture = plain(
      "off-the-edge",
      Size {
        width: 8,
        height: 8,
      },
      [0, 0, 0],
    )?;

    assert!(matches!(
      picture.at(Point { x: 8.0, y: 0.0 }),
      Err(Error::OffTheEdge(..))
    ));
    assert!(matches!(
      picture.at(Point { x: -1.0, y: 0.0 }),
      Err(Error::OffTheEdge(..))
    ));

    Ok(())
  }

  #[test]
  fn a_patch_is_the_average_of_what_is_in_it() -> Result<(), Failure> {
    let picture = paint_picture(
      "halves",
      Size {
        width: 100,
        height: 100,
      },
      |point| match ::core::cmp::PartialOrd::partial_cmp(&(point.x), &(50)) {
        Some(::core::cmp::Ordering::Less) => [255, 255, 255],
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => [0, 0, 0],
      },
    )?;

    assert_eq!(
      picture.average(Point { x: 0.25, y: 0.5 }, PATCH),
      Ok("ffffff".to_string())
    );
    assert_eq!(
      picture.average(Point { x: 0.75, y: 0.5 }, PATCH),
      Ok("000000".to_string())
    );

    Ok(())
  }

  #[test]
  fn the_commonest_color_is_what_most_of_the_screen_is() -> Result<(), Failure> {
    let picture = paint_picture(
      "a-square",
      Size {
        width: 100,
        height: 100,
      },
      |point| match (point.x, point.y) {
        (..20, ..20) => [255, 255, 255],
        _ => [25, 25, 25],
      },
    )?;

    assert_eq!(
      picture.most_common(),
      Ok("191919".to_string()),
      "the ground, not the square on it"
    );

    Ok(())
  }
}
