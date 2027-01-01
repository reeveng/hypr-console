//! Read a single static Xcursor arrow at login. Keep the decoded frame on
//! the desktop so input and presentation never reread theme files.

use console_compositor_wayland_buffers::{Frame, PixelFormat};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_operating_system_atomic_writes::{
  Effect, Reader, filesystem, read_bounded_bytes, read_bounded_text,
};
use std::path::Path;

pub struct Arrow {
  pub frame: Frame,
  pub hotspot: Point<i32>,
}

const IMAGE: u32 = 0xfffd_0002;

impl Arrow {
  pub fn load(files: &mut (impl Reader + filesystem::FileSystem)) -> Result<Option<Self>, Never> {
    let Ok(config) = LocalPlaces::run(Base::Configuration.user());
    Ok(config.and_then(|folder| Self::configured(&folder, files)))
  }

  fn configured(
    folder: &Path,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> Option<Self> {
    let preferences = read_bounded_text(&folder.join("gtk-3.0/settings.ini"), 65536)
      .run(files)
      .ok()?;
    let (theme, size) = settings(&preferences)?;
    let icon = Path::new("/usr/share/icons")
      .join(theme)
      .join("cursors/left_ptr");
    let source = filesystem::canonicalize(&icon).run(files).ok()?;
    let bytes = read_bounded_bytes(&source, 1024 * 1024).run(files).ok()?;
    Self::decode(&bytes, size)
  }

  fn decode(mut bytes: &[u8], size: u32) -> Option<Self> {
    let source = bytes;
    let magic = word(&mut bytes)?;
    let header = word(&mut bytes)?;
    let version = word(&mut bytes)?;
    let count = word(&mut bytes)?;
    match (magic.to_le_bytes(), header, version, count) {
      ([b'X', b'c', b'u', b'r'], 16, 0x10000, 1..=1024) => {}
      _ => return None,
    }
    let mut best = None;
    for _ in 0..count {
      let kind = word(&mut bytes)?;
      let nominal = word(&mut bytes)?;
      let offset = word(&mut bytes)?;
      let distance = nominal.abs_diff(size);
      if kind == IMAGE && best.is_none_or(|(previous, _, _)| distance < previous) {
        best = Some((distance, nominal, offset));
      }
    }
    let (_, nominal, offset) = best?;
    let mut chunk = source.get(usize::try_from(offset).ok()?..)?;
    match (
      word(&mut chunk)?,
      word(&mut chunk)?,
      word(&mut chunk)?,
      word(&mut chunk)?,
    ) {
      (36, IMAGE, declared, 1) if declared == nominal => {}
      _ => return None,
    }
    let width = word(&mut chunk)?;
    let height = word(&mut chunk)?;
    let x = word(&mut chunk)?;
    let y = word(&mut chunk)?;
    let _delay = word(&mut chunk)?;
    match (width, height) {
      (1..=64, 1..=64) if x < width && y < height => {}
      _ => return None,
    }
    let length = width.checked_mul(height)?.checked_mul(4)?;
    let pixels = chunk.get(..usize::try_from(length).ok()?)?.to_vec();
    Some(Self {
      frame: Frame {
        size: Size { width, height },
        pixels,
        format: PixelFormat::Premultiplied,
      },
      hotspot: Point {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
      },
    })
  }
}

fn settings(preferences: &str) -> Option<(&str, u32)> {
  let setting = |key| {
    preferences.lines().find_map(|line| {
      let (name, value) = line.split_once('=')?;
      (name.trim() == key).then_some(value.trim())
    })
  };
  let theme = setting("gtk-cursor-theme-name")?;
  match theme {
    "" | "." | ".." => return None,
    _ if theme.contains('/') => return None,
    _ => {}
  }
  let size = setting("gtk-cursor-theme-size")
    .and_then(|value| value.parse().ok())
    .unwrap_or(24);
  Some((theme, size))
}

fn word(bytes: &mut &[u8]) -> Option<u32> {
  let (value, rest) = bytes.split_first_chunk::<4>()?;
  *bytes = rest;
  Some(u32::from_le_bytes(*value))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[ignore = "requires an installed GTK 3 cursor theme with a static left pointer"]
  fn installed_cursor_fits_the_hardware_plane() -> std::io::Result<()> {
    let Ok(icon) = Arrow::load(&mut console_operating_system_atomic_writes::LocalFiles);
    let arrow = icon.ok_or(std::io::ErrorKind::NotFound)?;
    let mut plane = [0xff; 64 * 64 * 4];
    let Ok(()) = crate::presentation::paint_pointer_plane(
      Some(&arrow),
      &mut plane,
      Size {
        width: 64,
        height: 64,
      },
      256,
    );
    assert!(
      plane
        .chunks_exact(4)
        .any(|pixel| matches!(pixel, [_, _, _, 1..=255]))
    );
    assert!(
      plane
        .chunks_exact(4)
        .any(|pixel| matches!(pixel, [0, 0, 0, 0]))
    );
    Ok(())
  }

  #[test]
  fn read_the_requested_size_with_its_hotspot_and_reject_incomplete_pixels() -> std::io::Result<()>
  {
    let bytes: Vec<_> = [
      u32::from_le_bytes(*b"Xcur"),
      16,
      0x10000,
      2,
      IMAGE,
      12,
      0,
      IMAGE,
      24,
      40,
      36,
      IMAGE,
      24,
      1,
      2,
      1,
      1,
      0,
      0,
      0,
      0xff112233,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let arrow = Arrow::decode(&bytes, 24).ok_or(std::io::ErrorKind::InvalidData)?;
    assert_eq!(arrow.hotspot, Point { x: 1, y: 0 });
    assert_eq!(arrow.frame.pixels, [0, 0, 0, 0, 51, 34, 17, 255]);
    for end in 0..bytes.len() {
      assert!(
        bytes
          .get(..end)
          .and_then(|part| Arrow::decode(part, 24))
          .is_none()
      );
    }
    assert_eq!(settings("gtk-cursor-theme-name=../escape"), None);
    assert_eq!(
      settings("gtk-cursor-theme-name=breeze_cursors"),
      Some(("breeze_cursors", 24))
    );
    Ok(())
  }
}
