//! The sky: which wallpaper is up, and why.
//!
//! One picture on the screen all day is a picture no one sees after the first
//! week. This chooses between several, by the hour and by the weather outside,
//! and hands the answer to the wallpaper daemon.
//!
//! `grade` is how someone else's picture is brought into this palette.
//!
//! One fault for the crate, because one wallpaper walks all of it: a picture is
//! fetched, decoded frame by frame through ffmpeg, graded into the palette and
//! written back out as a WebP, and a wallpaper that does not appear failed at
//! exactly one of those. `Unpainted` is which one. The sentence each step used
//! to hand back is the `Display` arm, so what reaches the journal is unchanged
//! and a caller that wants to tell a picture that would not come from a picture
//! that came and would not decode can now ask.

use std::path::PathBuf;

pub mod choose;
pub mod command;
mod config;
pub mod covered;
pub mod grade;
pub mod keeping;
pub mod loops;
mod media_pipe;

pub mod moon {
  pub use console_wallpaper_sky::moon::*;
}

pub mod palette;
pub mod place;
pub mod render;
pub mod rules;
pub mod scene;
pub mod source;

pub mod sun {
  pub use console_wallpaper_sky::sun::*;
}

pub mod units {
  pub use console_wallpaper_sky::units::*;
}

pub mod webp;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Unpainted {
    NoColor(name: String) => "the palette names no {name}",
    NoColors => "theme/report.md holds no colors; run `just theme`",
    NotTheRamp => "the ramp is not the colors it is made of",
    NothingRendered => "nothing was rendered",
    Read(at: PathBuf, inner: std::io::Error) =>
      ("{} could not be read: {inner}", at.display()),
    Holding(at: PathBuf, inner: std::io::Error) =>
      ("{} could not be made: {inner}", at.display()),
    NoCurl(inner: std::io::Error) => "curl would not run: {inner}",
    Unfetched(from: String, said: String) => "{from} would not come: {said}",
    Unplaced(at: PathBuf, inner: std::io::Error) =>
      ("{} could not be put in place: {inner}", at.display()),
    ChunkTooBig(bytes: u64) => "a chunk of {bytes} bytes is too big for a WebP",
    FrameBytes(bytes: u64) => "a renderer frame cannot hold {bytes} bytes",
    FrameMemory(inner: std::collections::TryReserveError) =>
      "the renderer cannot reserve a frame buffer: {inner}",
    NotASide(pixels: i32) => "{pixels} is not a size a WebP can hold",
    CutShort => "that WebP is cut short",
    NoPicture => "that WebP holds no picture",
    NoFfmpeg(inner: std::io::Error) => "ffmpeg would not run: {inner}",
    NoPipeOut => "ffmpeg gave no pipe",
    NoPipeIn => "ffmpeg took no pipe",
    Stopped(inner: std::io::Error) => "ffmpeg stopped talking: {inner}",
    Unfinished(inner: std::io::Error) => "ffmpeg would not finish: {inner}",
    Rejected(source: PathBuf, said: String) =>
      ("ffmpeg refused {}: {said}", source.display()),
    RefusedAFrame(said: String) => "ffmpeg refused a frame: {said}",
    DecodedToNothing(source: PathBuf) => ("{} decoded to nothing", source.display()),
    Untaken(inner: std::io::Error) => "ffmpeg would not take the picture: {inner}",
  }
}

impl std::error::Error for Unpainted {}

#[cfg_attr(
  dylint_lib = "explicit089_no_lossy_text",
  expect(
    explicit089_no_lossy_text,
    reason = "child stderr is presented as a diagnostic and cannot name an action or path"
  )
)]
pub fn diagnostic(bytes: &[u8]) -> Result<String, console_core_never::Never> {
  Ok(String::from_utf8_lossy(bytes).trim().to_owned())
}
