//! PQ/BT.2020 to the sRGB compositor working space for captures and
//! composition. Direct HDR scanout keeps the original ten-bit samples.

use crate::PixelFormat;
use console_core_never::Never;
use console_core_number_conversion::{index, whole_u8, whole_u32};
use std::cell::OnceCell;
use std::cmp::Ordering;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Encoding {
  #[default]
  Srgb,
  Pq,
}

#[derive(Default)]
pub struct Conversion {
  tables: OnceCell<Tables>,
}

struct Tables {
  pq: Vec<f64>,
  srgb: Vec<u8>,
}

impl Tables {
  fn new() -> Result<Self, Never> {
    let pq = (0..=1023_u32)
      .map(|code| {
        let p = (f64::from(code) / 1023.0).powf(32.0 / 2523.0);
        let linear = (p - 3424.0 / 4096.0).max(0.0) / (2413.0 / 128.0 - 2392.0 / 128.0 * p);
        linear.powf(16384.0 / 2610.0) * (10_000.0 / 203.0)
      })
      .collect();
    let srgb = (0..=4095_u32)
      .map(|code| {
        let linear = f64::from(code) / 4095.0;
        let encoded = match linear.partial_cmp(&0.0031308) {
          Some(Ordering::Less | Ordering::Equal) => 12.92 * linear,
          Some(Ordering::Greater) => 1.055 * linear.powf(1.0 / 2.4) - 0.055,
          None => 0.0,
        };
        let Ok(value) = whole_u8(encoded * 255.0);
        value
      })
      .collect();
    Ok(Self { pq, srgb })
  }

  fn convert(&self, [blue, green, red]: [u32; 3], alpha: u8) -> Result<[u8; 4], Never> {
    let linear = |code| {
      let Ok(offset) = index(code);

      match self.pq.get(offset) {
        Some(&sample) => sample,
        None => 0.0,
      }
    };
    let r = linear(red);
    let g = linear(green);
    let b = linear(blue);
    let channel = |value: f64| {
      let Ok(code) = whole_u32(value.clamp(0.0, 1.0) * 4095.0);
      let Ok(offset) = index(code);
      let encoded = match self.srgb.get(offset) {
        Some(&sample) => sample,
        None => 0,
      };
      let Ok(premultiplied) = whole_u8(f64::from(encoded) * f64::from(alpha) / 255.0);
      premultiplied
    };
    Ok([
      channel(-0.018151 * r - 0.100579 * g + 1.118730 * b),
      channel(-0.124550 * r + 1.132900 * g - 0.008350 * b),
      channel(1.660491 * r - 0.587641 * g - 0.072850 * b),
      alpha,
    ])
  }
}

impl Conversion {
  fn tables(&self) -> Result<&Tables, Never> {
    Ok(self.tables.get_or_init(|| {
      let Ok(tables) = Tables::new();

      tables
    }))
  }

  pub fn unpack(&self, encoding: Encoding, bytes: &mut [u8]) -> Result<(), Never> {
    let table = match encoding {
      Encoding::Srgb => None,
      Encoding::Pq => {
        let Ok(tables) = self.tables();

        Some(tables)
      }
    };

    for pixel in bytes.as_chunks_mut::<4>().0 {
      let word = u32::from_le_bytes(*pixel);
      let samples = [0, 10, 20].map(|shift| word.wrapping_shr(shift) & 1023);
      *pixel = match &table {
        Some(transform) => {
          let Ok(converted) = transform.convert(samples, 255);

          converted
        }
        None => {
          let [b, g, r] = samples.map(|sample| {
            let Ok(value) = whole_u8(f64::from(sample) * 255.0 / 1023.0);
            value
          });
          [b, g, r, 255]
        }
      };
    }

    Ok(())
  }

  pub fn convert(
    &self,
    encoding: Encoding,
    bytes: &mut [u8],
    format: PixelFormat,
  ) -> Result<(), Never> {
    match encoding {
      Encoding::Srgb => return Ok(()),
      Encoding::Pq => {}
    }

    let Ok(transform) = self.tables();

    for pixel in bytes.as_chunks_mut::<4>().0 {
      let [b, g, r, a] = *pixel;
      let alpha = match format {
        PixelFormat::Opaque => 255,
        PixelFormat::Premultiplied => a,
      };
      let samples = [b, g, r].map(|byte| {
        let Ok(sample) = whole_u32(f64::from(byte.min(alpha)) * 1023.0 / f64::from(alpha.max(1)));
        sample
      });
      let Ok(converted) = transform.convert(samples, alpha);
      *pixel = converted;
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsMultiply;

  #[test]
  fn reference_white_and_black_survive_pq_conversion() {
    let mut image = [0_u32, 594_u32.within_limits_multiply(1_049_601)].map(u32::to_le_bytes);
    let converter = Conversion::default();
    let Ok(()) = converter.unpack(Encoding::Pq, image.as_flattened_mut());
    let [black, white] = image;
    assert_eq!(black, [0, 0, 0, 255]);
    assert!(white.iter().all(|sample| *sample >= 254));
  }
}
