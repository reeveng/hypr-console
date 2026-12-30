//! Linux framebuffer output and foreground virtual-terminal access.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_bounded_reads::{Effect, text};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_operating_system_files_local::transactions::{
  descriptor_metadata, open_read_write_at_no_follow,
};
use rustix::fs::{CWD, FileType};
use rustix::termios::{
  LocalModes, OptionalActions, QueueSelector, Termios, tcflush, tcgetattr, tcgetpgrp, tcsetattr,
};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::path::Path;

const ACTIVE_TTY: &str = "/sys/class/tty/tty0/active";
const FRAMEBUFFER_MAJOR: u32 = 29;
const MAX_FRAMEBUFFER_BYTES: u64 = {
  let Ok(partial) = WithinLimits(64_u64).multiply(1024);
  let Ok(value) = WithinLimits(partial).multiply(1024);
  value
};

#[derive(Clone, Copy)]
pub struct OutputMode {
  pub size: Size<u32>,
  pub pitch: u32,
  pub refresh_millihertz: u32,
}

pub struct Framebuffer {
  file: File,
  mode: OutputMode,
  pixels: Vec<u8>,
  previous: Vec<u8>,
}

impl Framebuffer {
  pub fn open(path: &Path) -> io::Result<Self> {
    let file = open_read_write_at_no_follow(CWD, path)?;
    let mode = Self::open_descriptor_metadata(&file)?;
    let bytes = u64::from(mode.pitch).within_limits_multiply(u64::from(mode.size.height));
    let mut previous = framebuffer_buffer(bytes)?;
    file.read_exact_at(&mut previous, 0)?;
    let pixels = framebuffer_buffer(bytes)?;

    Ok(Self {
      file,
      mode,
      pixels,
      previous,
    })
  }

  fn open_descriptor_metadata(file: &File) -> io::Result<OutputMode> {
    let stat = descriptor_metadata(file)?;

    match (
      FileType::from_raw_mode(stat.st_mode),
      rustix::fs::major(stat.st_rdev),
    ) {
      (FileType::CharacterDevice, FRAMEBUFFER_MAJOR) => {}
      _ => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "expected a Linux framebuffer device (/dev/fbN)",
        ));
      }
    }

    let number = rustix::fs::minor(stat.st_rdev);
    let metadata = format!("/sys/class/graphics/fb{number}");
    Self::mode_from(Path::new(&metadata))
  }

  fn mode_from(directory: &Path) -> io::Result<OutputMode> {
    let (name, bits_per_pixel) = Self::mode_from_bits_per_pixel(directory)?;
    let (offset, rotation) = Self::mode_from_offset(directory)?;
    let (pitch, dimensions) = Self::mode_from_pitch(directory)?;

    match (
      cfg!(target_endian = "little"),
      name.trim().ends_with("drmfb"),
      bits_per_pixel,
      offset,
      rotation,
    ) {
      (true, true, 32, (0, 0), 0) => {}
      _ => {
        return Err(io::Error::other(
          "expected an unrotated, unpanned 32-bit DRM framebuffer",
        ));
      }
    }

    Self::mode_from_with_dimensions(directory, pitch, dimensions)
  }

  fn mode_from_with_dimensions(
    directory: &Path,
    pitch: u32,
    dimensions: (u32, u32),
  ) -> io::Result<OutputMode> {
    let (width, height) = dimensions;
    let bytes = u64::from(pitch).within_limits_multiply(u64::from(height));
    let fits = matches!(
      (
        pitch >= width.within_limits_multiply(4),
        bytes <= MAX_FRAMEBUFFER_BYTES
      ),
      (true, true)
    );

    match (width, height, fits) {
      (1..=4096, 1..=4096, true) => {}
      _ => {
        return Err(io::Error::other(
          "framebuffer dimensions or stride are outside the renderer's limits",
        ));
      }
    }

    let refresh_millihertz = Self::mode_from_refresh_millihertz(directory)?;

    Ok(OutputMode {
      size: Size { width, height },
      pitch,
      refresh_millihertz,
    })
  }

  fn mode_from_bits_per_pixel(directory: &Path) -> io::Result<(String, u32)> {
    let name = property(directory, FramebufferField::Name)?;
    let bits = property(directory, FramebufferField::BitsPerPixel)?;
    let bits_per_pixel = number(&bits)?;
    Ok((name, bits_per_pixel))
  }

  fn mode_from_offset(directory: &Path) -> io::Result<((u32, u32), u32)> {
    let pan = property(directory, FramebufferField::Pan)?;
    let offset = pair(&pan)?;
    let rotate = property(directory, FramebufferField::Rotate)?;
    let rotation = number(&rotate)?;
    Ok((offset, rotation))
  }

  fn mode_from_pitch(directory: &Path) -> io::Result<(u32, (u32, u32))> {
    let stride = property(directory, FramebufferField::Stride)?;
    let pitch = number(&stride)?;
    let size = property(directory, FramebufferField::VirtualSize)?;
    let dimensions = pair(&size)?;
    Ok((pitch, dimensions))
  }

  fn mode_from_refresh_millihertz(directory: &Path) -> io::Result<u32> {
    let mode = property(directory, FramebufferField::Mode)?;
    Ok(match mode.trim().rsplit_once('-') {
      Some((_, hz)) => {
        let refresh_hz = number(hz)?;
        refresh_hz.within_limits_multiply(1000)
      }
      None => 0,
    })
  }

  pub const fn mode(&self) -> Result<OutputMode, Never> {
    Ok(self.mode)
  }

  pub fn present(&mut self, paint: impl FnOnce(&mut [u8], OutputMode)) -> io::Result<()> {
    self.try_present(|pixels, mode| {
      paint(pixels, mode);
      Ok(())
    })
  }

  pub fn try_present(
    &mut self,
    paint: impl FnOnce(&mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<()> {
    self.try_present_with(&mut (), |(), pixels, mode| paint(pixels, mode))
  }

  pub fn try_present_with<Dependency>(
    &mut self,
    dependency: &mut Dependency,
    paint: impl FnOnce(&mut Dependency, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<()> {
    paint(dependency, &mut self.pixels, self.mode)?;
    self.file.write_all_at(&self.pixels, 0)
  }

  pub fn restore(&self) -> io::Result<()> {
    self.file.write_all_at(&self.previous, 0)
  }
}

fn framebuffer_buffer(bytes: u64) -> io::Result<Vec<u8>> {
  let Ok(length) = index(bytes.min(MAX_FRAMEBUFFER_BYTES));
  let mut buffer = Vec::new();
  buffer
    .try_reserve_exact(length.min(67_108_864))
    .map_err(io::Error::other)?;
  buffer.resize(length.min(buffer.capacity()), 0);

  Ok(buffer)
}

pub struct Terminal {
  tty: OwnedFd,
  number: u32,
  active: File,
  previous: Termios,
}

pub enum TerminalActivity {
  Active,
  Inactive,
}

impl Terminal {
  pub fn claim() -> io::Result<Self> {
    let tty = std::io::stdin().as_fd().try_clone_to_owned()?;
    let tty_number = Self::claim_tty_number(&tty)?;

    let active = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::open_read_only(Path::new(ACTIVE_TTY)),
    )?;
    let previous = tcgetattr(&tty)?;
    let terminal = Self {
      tty,
      number: tty_number,
      active,
      previous,
    };
    Self::claim_with_terminal(terminal)
  }

  fn claim_tty_number(tty: &OwnedFd) -> io::Result<u32> {
    let stat = descriptor_metadata(tty)?;
    let tty_number = rustix::fs::minor(stat.st_rdev);
    let device_type = FileType::from_raw_mode(stat.st_mode);
    let major = rustix::fs::major(stat.st_rdev);
    let wrong_terminal = || {
      io::Error::other("native compositor requires a foreground Linux virtual terminal on stdin")
    };

    match (device_type, major, tty_number) {
      (FileType::CharacterDevice, 4, 1..=63) => {}
      _ => return Err(wrong_terminal()),
    }

    let foreground = tcgetpgrp(tty)?;
    (foreground == rustix::process::getpgrp())
      .then_some(())
      .ok_or_else(wrong_terminal)?;
    Ok(tty_number)
  }

  fn claim_with_terminal(terminal: Terminal) -> io::Result<Self> {
    let activity = terminal.activity()?;

    match activity {
      TerminalActivity::Active => {}
      TerminalActivity::Inactive => {
        return Err(io::Error::other(
          "native compositor requires the active virtual terminal",
        ));
      }
    }

    let mut settings = terminal.previous.clone();
    settings.make_raw();
    settings.local_modes.insert(LocalModes::ISIG);
    tcsetattr(&terminal.tty, OptionalActions::Flush, &settings)?;

    Ok(terminal)
  }

  pub fn activity(&self) -> io::Result<TerminalActivity> {
    let mut value = [0; 16];
    let Ok(length) = self.active.read_at(&mut value, 0).map(fixed_index)?;
    let Ok(end) = index(length);
    let bytes = value
      .get(..end)
      .ok_or_else(|| io::Error::other("invalid active VT name"))?;
    let selected = Self::activity_from_utf(bytes)?;

    Ok(match selected.cmp(&self.number) {
      std::cmp::Ordering::Equal => TerminalActivity::Active,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => TerminalActivity::Inactive,
    })
  }

  fn activity_from_utf(bytes: &[u8]) -> io::Result<u32> {
    let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let tty = text
      .trim()
      .strip_prefix("tty")
      .ok_or_else(|| io::Error::other("invalid active VT name"))?;
    number(tty)
  }

  pub fn input(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.tty.as_fd())
  }

  pub fn discard_input(&self) -> io::Result<()> {
    tcflush(&self.tty, QueueSelector::IFlush).map_err(io::Error::from)
  }
}

impl AsFd for Terminal {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.active.as_fd()
  }
}

impl Drop for Terminal {
  fn drop(&mut self) {
    match tcsetattr(&self.tty, OptionalActions::Flush, &self.previous) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not restore VT input mode: {fault}"),
    }
  }
}

fn number(text: &str) -> io::Result<u32> {
  text.trim().parse::<u32>().map_err(io::Error::other)
}

enum FramebufferField {
  Name,
  BitsPerPixel,
  Pan,
  Rotate,
  Stride,
  VirtualSize,
  Mode,
}

fn property(directory: &Path, field: FramebufferField) -> io::Result<String> {
  let path = match field {
    FramebufferField::Name => directory.join("name"),
    FramebufferField::BitsPerPixel => directory.join("bits_per_pixel"),
    FramebufferField::Pan => directory.join("pan"),
    FramebufferField::Rotate => directory.join("rotate"),
    FramebufferField::Stride => directory.join("stride"),
    FramebufferField::VirtualSize => directory.join("virtual_size"),
    FramebufferField::Mode => directory.join("mode"),
  };
  let mut file = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::open_read_only(path.as_path()),
  )?;

  text(256).run(&mut file).map_err(io::Error::other)
}

fn pair(text: &str) -> io::Result<(u32, u32)> {
  let (first, second) = text
    .trim()
    .split_once(',')
    .ok_or_else(|| io::Error::other("expected a pair in Linux framebuffer metadata"))?;
  let width = number(first)?;
  let height = number(second)?;

  Ok((width, height))
}

#[cfg(test)]
mod tests {
  use super::*;
  use rustix::fs::{MemfdFlags, memfd_create};

  #[test]
  fn framebuffer_presentation_uses_the_device_pitch_and_can_restore_pixels() -> io::Result<()> {
    let descriptor = memfd_create("console-framebuffer-test", MemfdFlags::CLOEXEC)?;
    let file = File::from(descriptor);
    let mode = OutputMode {
      size: Size {
        width: 2,
        height: 2,
      },
      pitch: 12,
      refresh_millihertz: 0,
    };
    let mut surface = Framebuffer {
      file,
      mode,
      pixels: vec![0; 24],
      previous: vec![7; 24],
    };

    let mut observed = prepare_observed(&mut surface)?;
    surface.file.read_exact_at(&mut observed, 0)?;
    assert_eq!(
      observed,
      [
        10, 10, 10, 10, 10, 10, 10, 10, 0, 0, 0, 0, 20, 20, 20, 20, 20, 20, 20, 20, 0, 0, 0, 0
      ]
    );

    check_observed(&mut surface, &mut observed)
  }

  #[cfg(test)]
  fn prepare_observed(surface: &mut Framebuffer) -> io::Result<[u8; 24]> {
    surface.present(|pixels, frame_mode| {
      assert_eq!(frame_mode.pitch, 12);

      for (shade, row) in [10, 20].into_iter().zip(pixels.chunks_exact_mut(12)) {
        match row.get_mut(..8) {
          Some(visible) => visible.fill(shade),
          None => {}
        }
      }
    })?;
    let observed = [0; 24];
    Ok(observed)
  }

  #[cfg(test)]
  fn check_observed(surface: &mut Framebuffer, observed: &mut [u8; 24]) -> io::Result<()> {
    let failed = surface.try_present(|pixels, _| {
      pixels.fill(99);
      Err(io::Error::other("could not paint the rotated picture"))
    });

    match failed {
      Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::Other),
      Ok(()) => return Err(io::Error::other("the failed paint was presented")),
    }

    let mut after_failure = [0; 24];
    surface.file.read_exact_at(&mut after_failure, 0)?;
    assert_eq!(after_failure, *observed);

    surface.restore()?;
    surface.file.read_exact_at(observed, 0)?;
    assert_eq!(*observed, [7; 24]);

    Ok(())
  }
}
