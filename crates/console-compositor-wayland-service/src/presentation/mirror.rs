//! A mirror has no independent workspaces, input region or lock surface.
//! Draw the source's upright scene into a centered rectangle on the sink.
//! The canvas keeps the scanout pitch so a background fill cannot paint the
//! black bars beside the scene.

use super::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_number_conversion::checked_index;

fn fit(source: Size<u32>, sink: Size<u32>) -> io::Result<Rectangle<u32>> {
  let width = u64::from(source.width);
  let height = u64::from(source.height);

  match (width, height, sink.width, sink.height) {
    (0, _, _, _) | (_, 0, _, _) | (_, _, 0, _) | (_, _, _, 0) => {
      return Err(io::Error::other(INVALID_SCANOUT));
    }
    _ => {}
  }

  let horizontal = u64::from(sink.width).within_limits_multiply(height);
  let vertical = u64::from(sink.height).within_limits_multiply(width);
  let size = match horizontal.cmp(&vertical) {
    Ordering::Less => {
      let scaled = horizontal
        .checked_div(width)
        .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
      let scaled_height = u32::try_from(scaled).map_err(io::Error::other)?;

      Size {
        width: sink.width,
        height: scaled_height.max(1),
      }
    }
    Ordering::Greater | Ordering::Equal => {
      let scaled = vertical
        .checked_div(height)
        .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
      let scaled_width = u32::try_from(scaled).map_err(io::Error::other)?;

      Size {
        width: scaled_width.max(1),
        height: sink.height,
      }
    }
  };
  Ok(Rectangle {
    origin: Point {
      x: sink.width.within_limits_subtract(size.width).div_euclid(2),
      y: sink
        .height
        .within_limits_subtract(size.height)
        .div_euclid(2),
    },
    size,
  })
}

pub fn mirror(
  desktop: &Desktop,
  source: Display,
  pixels: &mut [u8],
  layout: FrameLayout,
) -> io::Result<()> {
  let target = Scanout::from_buffer(layout, pixels)?;
  let fitted = fit(source.geometry.pixels, layout.extent)?;
  let offset = u64::from(layout.pitch)
    .within_limits_multiply(u64::from(fitted.origin.y))
    .within_limits_add(u64::from(fitted.origin.x).within_limits_multiply(4));
  let start = checked_index(offset).map_err(io::Error::other)?;
  target.bytes.fill(0);
  let canvas = target
    .bytes
    .get_mut(start..)
    .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
  let inner = FrameLayout {
    pitch: layout.pitch,
    extent: fitted.size,
  };
  let clip = Bounds {
    x0: 0,
    y0: 0,
    x1: fitted.size.width,
    y1: fitted.size.height,
  };
  let Ok(()) = paint_scene_clipped(desktop, source, canvas, inner, Some(clip));
  let Ok(cursor) = desktop.cursor_image_on(source);
  let Ok(()) = paint_cursor(canvas, inner, source.geometry.logical, cursor);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn side_bars_remain_black_on_every_row() -> io::Result<()> {
    let Ok(desktop) = Desktop::new(OUTPUT);
    let Ok(source) = desktop.primary_display();
    let mut pixels = [255; 512];
    let layout = FrameLayout {
      pitch: 64,
      extent: Size {
        width: 16,
        height: 8,
      },
    };
    mirror(&desktop, source, &mut pixels, layout)?;

    for line in pixels.chunks_exact(64) {
      assert_eq!(line.first_chunk::<4>(), Some(&[0; 4]));
      assert_eq!(line.last_chunk::<4>(), Some(&[0; 4]));
      assert_eq!(line.get(31), Some(&255));
    }

    Ok(())
  }

  #[test]
  fn centers_the_upright_desktop_and_preserves_its_aspect_ratio() -> io::Result<()> {
    let source = Size {
      width: 2560,
      height: 1600,
    };
    let sink = Size {
      width: 1920,
      height: 1080,
    };
    let bounds = fit(source, sink)?;
    assert_eq!(bounds.origin, Point { x: 96, y: 0 });
    assert_eq!(
      bounds.size,
      Size {
        width: 1728,
        height: 1080
      }
    );
    let rotated = fit(sink, source)?;
    let invalid = fit(Size::default(), sink).map_err(|fault| fault.kind());

    assert_eq!(rotated.origin, Point { x: 0, y: 80 });
    assert!(matches!(invalid, Err(io::ErrorKind::Other)));
    Ok(())
  }
}
