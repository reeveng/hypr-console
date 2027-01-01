//! The wallpaper renderer's requests and client for a Wayland display.

use std::io;
use std::path::PathBuf;

mod unix;

pub use unix::{LocalWallpaper, PACKET_BYTES, WallpaperServices, address, ask, complete};

pub const NAMESPACE: &str = "console-paper";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
  Play,
  Freeze,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
  Show(PathBuf, Motion),
  Clear([u8; 3]),
  Query,
  Quit,
}

pub fn color(value: &str) -> io::Result<[u8; 3]> {
  match (
    value.as_bytes(),
    u32::from_str_radix(value, 16),
    value.bytes().all(|byte| byte.is_ascii_hexdigit()),
  ) {
    ([_, _, _, _, _, _], Ok(color), true) => {
      let [_, red, green, blue] = color.to_be_bytes();
      Ok([red, green, blue])
    }
    _ => invalid("expected a six-digit RGB color"),
  }
}

fn invalid<T>(message: &'static str) -> io::Result<T> {
  Err(io::Error::new(io::ErrorKind::InvalidInput, message))
}
