//! Give LocalSend a fresh picture with a neutral name. Its existing window
//! can open the path after the launcher exits, so successful copies live in
//! the user's runtime directory until the session is cleaned up.
//! Clear RGB channels in transparent pixels to discard erased content.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_portable_network_graphics_files::{Picture, encoded};
use console_core_raster_image_decoding::DecodeMode;
use console_device_locations::LocalPlaces;
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_operating_system_atomic_writes::{LocalFiles, create_private, read_bounded_bytes};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use std::io;
use std::path::Path;

const INPUT_BYTES: u32 = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 25_000_000;

pub(super) fn send(source: &Path, sharing: &mut impl super::ScreenshotSharing) -> io::Result<()> {
  let Ok(root) = LocalPlaces::run(console_device_locations::runtime_or_user());
  send_under(&root, source, sharing, super::launch_sender)
}

fn send_under<Sender, Output>(
  root: &Path,
  source: &Path,
  sender: &mut Sender,
  launch: impl FnOnce(&Path, &mut Sender) -> io::Result<Output>,
) -> io::Result<Output> {
  let bytes = LocalFiles::run(read_bounded_bytes(source, INPUT_BYTES))?;
  let clean = pixels_only(&bytes)?;
  let folder =
    LocalTemporaryDirectories::run(private_under(root, "image")).map_err(io::Error::other)?;
  let Ok(staging) = TemporaryPath::directory(folder, |_, fault| {
    console_core_logging::warn!("Failed to remove the private sharing copy: {fault}");
  });
  let path = staging.join("image.png");
  LocalFiles::run(create_private(&path, &clean)).map_err(io::Error::other)?;
  let output = launch(&path, sender)?;
  let Ok(()) = staging.moved();
  Ok(output)
}

fn still_frame(bytes: &[u8], max_pixels: u64) -> io::Result<Picture> {
  let format =
    console_core_raster_image_decoding::format(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
  let covering = console_core_raster_image_decoding::measured(format, bytes)
    .map_err(|_| io::ErrorKind::InvalidData)?;
  let area = u64::from(covering.width).within_limits_multiply(u64::from(covering.height));
  max_pixels
    .checked_sub(area)
    .ok_or(io::ErrorKind::FileTooLarge)?;

  console_core_raster_image_decoding::decoded(format, bytes, DecodeMode::Standalone { covering })
    .map_err(io::Error::other)
}

fn pixels_only(bytes: &[u8]) -> io::Result<Vec<u8>> {
  let mut picture = still_frame(bytes, MAX_PIXELS)?;

  for pixel in picture.bytes.as_chunks_mut::<4>().0 {
    match pixel {
      [_, _, _, 0] => pixel.fill(0),
      [_, _, _, 1..=255] => {}
    }
  }

  encoded(&picture).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;
  use console_core_portable_network_graphics_files::{Text, decoded, encoded_with_text};
  use console_operating_system_atomic_writes::filesystem;
  use console_operating_system_temporary_directories::private;
  use std::os::unix::fs::PermissionsExt;

  type Failure = Box<dyn std::error::Error>;

  fn tagged() -> Result<Vec<u8>, Failure> {
    let picture = Picture {
      size: Size {
        width: 2,
        height: 1,
      },
      bytes: vec![10, 20, 30, 255, 40, 50, 60, 0],
    };
    let bytes = encoded_with_text(
      &picture,
      &[Text {
        keyword: "Author",
        value: "private-name",
      }],
    )?;
    Ok(bytes)
  }

  fn verify_removed(original: &[u8], clean: &[u8], marker: &[u8]) -> Result<(), Failure> {
    original
      .windows(marker.len().max(1))
      .find_map(|window| window.strip_prefix(marker))
      .ok_or("metadata missing from the source image")?;
    let remaining = clean
      .windows(marker.len().max(1))
      .find_map(|window| window.strip_prefix(marker));
    assert_eq!(remaining, None, "metadata survived in the shared image");
    Ok(())
  }

  #[test]
  fn only_visible_pixels_reach_the_sender() -> Result<(), Failure> {
    let original = tagged()?;
    let clean = pixels_only(&original)?;
    verify_removed(&original, &clean, b"private-name")?;
    let picture = decoded(&clean)?;
    assert_eq!(picture.bytes, [10, 20, 30, 255, 0, 0, 0, 0]);
    assert_eq!(
      still_frame(&original, 1)
        .map(drop)
        .map_err(|fault| fault.kind()),
      Err(io::ErrorKind::FileTooLarge)
    );
    assert_eq!(
      pixels_only(b"bad picture").map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidData)
    );
    Ok(())
  }

  #[test]
  fn camera_orientation_survives_without_the_exif_record() -> Result<(), Failure> {
    let jpeg = include_bytes!(
      "../../console-core-joint-photographic-experts-group-files/tests/pictures/turned.jpg"
    );
    let clean = pixels_only(jpeg)?;
    verify_removed(jpeg, &clean, b"Exif")?;
    let picture = decoded(&clean)?;
    assert_eq!(
      picture.size,
      Size {
        width: 53,
        height: 75
      }
    );
    Ok(())
  }

  #[test]
  fn handoff_uses_a_private_copy_and_cleans_up_on_launch_failure() -> Result<(), Failure> {
    let path = LocalTemporaryDirectories::run(private("share-test"))?;
    let Ok(root) = TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("Could not clean up the sharing test: {fault}");
    });
    let source = root.join("personal-name.png");
    let original = tagged()?;
    let expected = pixels_only(&original)?;
    verify_handoff(&root, &source, &original, &expected)?;
    root.remove()?;
    Ok(())
  }

  fn verify_handoff(
    root: &Path,
    source: &Path,
    original: &[u8],
    expected: &[u8],
  ) -> Result<(), Failure> {
    LocalFiles::run(create_private(source, original))?;
    let result: io::Result<()> = send_under(root, source, &mut (), |copy, ()| {
      assert_eq!(copy.file_name(), Some(std::ffi::OsStr::new("image.png")));
      let metadata = LocalFiles::run(filesystem::metadata(copy))?;
      assert_eq!(metadata.permissions().mode() & 0o077, 0);
      let bytes = LocalFiles::run(filesystem::read(copy))?;
      assert_eq!(bytes, expected);
      Err(io::Error::other("sender offline"))
    });
    assert_eq!(
      result.map_err(|error| error.to_string()),
      Err("sender offline".to_string())
    );
    let unchanged = LocalFiles::run(filesystem::read(source))?;
    assert_eq!(unchanged, original);
    let entries = LocalFiles::run(filesystem::read_directory(root))?;
    assert_eq!(entries.count(), 1);
    verify_sent_copy(root, source, expected)
  }

  fn verify_sent_copy(root: &Path, source: &Path, expected: &[u8]) -> Result<(), Failure> {
    let copy = send_under(root, source, &mut (), |copy, ()| Ok(copy.to_path_buf()))?;
    let sent = LocalFiles::run(filesystem::read(copy))?;
    assert_eq!(sent, expected);
    Ok(())
  }
}
