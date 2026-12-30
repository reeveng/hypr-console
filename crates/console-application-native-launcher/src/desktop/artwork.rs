//! Pixel art for the launcher. Each row is a sixteen-bit silhouette.
use super::{Canvas, DrawingSurface, Never, Point, Press, Size};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

const EDITOR: [u16; 16] = [
  0x0000, 0x3fe0, 0x2020, 0x2006, 0x204f, 0x201e, 0x203c, 0x2078, 0x20f0, 0x21e0, 0x2380, 0x2320,
  0x2020, 0x3fe0, 0x0000, 0x0000,
];
const BOOK: [u16; 16] = [
  0, 0, 0x7c3e, 0xc3c3, 0x8181, 0x8181, 0xb19d, 0x8181, 0xb19d, 0x8181, 0x8181, 0x8181, 0xfffe,
  0x03c0, 0, 0,
];
const GLOBE: [u16; 16] = [
  0x07e0, 0x1a58, 0x2424, 0x4422, 0x7ffe, 0x8811, 0x8811, 0xffff, 0x8811, 0x8811, 0x8811, 0x7ffe,
  0x4422, 0x2424, 0x1a58, 0x07e0,
];
const CALCULATOR: [u16; 16] = [
  0x3ffc, 0x2004, 0x2ff4, 0x2ff4, 0x2004, 0x2db4, 0x2db4, 0x2004, 0x2db4, 0x2db4, 0x2004, 0x2db4,
  0x2db4, 0x2004, 0x3ffc, 0,
];

impl<S: DrawingSurface> Canvas<'_, S> {
  pub(super) fn icon(
    &mut self,
    press: Press,
    origin: Point<u64>,
    colour: u32,
  ) -> Result<(), Never> {
    let rows = match press {
      Press::Document(super::DocumentAction::Editor) => EDITOR,
      Press::Document(super::DocumentAction::Reader) => BOOK,
      Press::Browser => GLOBE,
      Press::Calculator(crate::CalculatorAction::Open) => CALCULATOR,
      Press::Document(_)
      | Press::Calculator(_)
      | Press::Files
      | Press::Calendar
      | Press::TextSize
      | Press::Intensity => return Ok(()),
    };

    self.silhouette(rows, origin, colour)
  }

  fn silhouette(
    &mut self,
    rows: [u16; 16],
    Point { x, y }: Point<u64>,
    colour: u32,
  ) -> Result<(), Never> {
    for (row, dy) in rows.into_iter().zip((0..80).step_by(5)) {
      'pixels: for (bit, dx) in (0..16).rev().zip((0..80).step_by(5)) {
        match row & 1u16.wrapping_shl(bit) {
          0 => continue 'pixels,
          _ => {}
        }

        let Ok(()) = self.fill(
          Point {
            x: x.within_limits_add(dx),
            y: y.within_limits_add(dy),
          },
          Size {
            width: 5,
            height: 5,
          },
          colour,
        );
      }
    }

    Ok(())
  }

  pub(super) fn landscape(&mut self) -> Result<(), Never> {
    let Ok(()) = self.sky();
    self.ridges()
  }

  fn sky(&mut self) -> Result<(), Never> {
    for (i, tint) in (0u64..).zip([
      0x292655, 0x322d66, 0x403371, 0x553b80, 0x734584, 0x995282, 0xca6e83, 0xf09a8e,
    ]) {
      let Ok(()) = self.fill(
        Point {
          x: 48,
          y: 64u64.within_limits_add(i.within_limits_multiply(24)),
        },
        Size {
          width: 1184,
          height: 24,
        },
        tint,
      );
    }

    for (x, y) in [
      (644, 115),
      (778, 92),
      (838, 142),
      (1152, 116),
      (1098, 87),
      (934, 100),
    ] {
      let Ok(()) = self.fill(
        Point { x, y },
        Size {
          width: 4,
          height: 4,
        },
        0xf0ceeb,
      );
    }

    for y in (0u64..112).step_by(4) {
      let dy = y.abs_diff(56);
      let radius = 3136u64
        .within_limits_subtract(dy.within_limits_multiply(dy))
        .isqrt();
      let Ok(()) = self.fill(
        Point {
          x: 989u64.within_limits_subtract(radius),
          y: 96u64.within_limits_add(y),
        },
        Size {
          width: radius.within_limits_multiply(2),
          height: 4,
        },
        0xfbd697,
      );
    }

    Ok(())
  }

  fn ridges(&mut self) -> Result<(), Never> {
    for x in (48u64..1232).step_by(8) {
      let ridge = 144u64
        .within_limits_add(
          x.abs_diff(768)
            .min(x.abs_diff(1112))
            .div_euclid(16)
            .within_limits_multiply(8),
        )
        .min(256);
      let Ok(()) = self.fill(
        Point { x, y: ridge },
        Size {
          width: 8,
          height: 256u64.within_limits_subtract(ridge),
        },
        0x4f437d,
      );
      let near = 164u64
        .within_limits_add(
          x.abs_diff(860)
            .min(x.abs_diff(1224))
            .div_euclid(16)
            .within_limits_multiply(8),
        )
        .min(256);
      let Ok(()) = self.fill(
        Point { x, y: near },
        Size {
          width: 8,
          height: 256u64.within_limits_subtract(near),
        },
        0x302d59,
      );
      let base = 214u64
        .within_limits_add(
          x.abs_diff(660)
            .min(x.abs_diff(1136))
            .div_euclid(24)
            .within_limits_multiply(4),
        )
        .min(256);
      let Ok(()) = self.fill(
        Point { x, y: base },
        Size {
          width: 8,
          height: 256u64.within_limits_subtract(base),
        },
        0x1d203e,
      );
    }

    for i in 0u64..24 {
      let step = i.within_limits_multiply(8);
      let Ok(()) = self.fill(
        Point {
          x: 48,
          y: 64u64.within_limits_add(step),
        },
        Size {
          width: 520u64.within_limits_add(step.div_euclid(2)),
          height: 8,
        },
        0x232442,
      );
    }

    Ok(())
  }
}
